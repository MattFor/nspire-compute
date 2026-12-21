//! `nspire-compute mcp`: the `calculate` tool on stdio. Each calculation runs `nspire-compute eval --json` as a
//! child process, here or as a shared-compute job on the best machine, so a runaway one can always be stopped.

use std::process::{ExitCode, Stdio};
use std::time::{Duration, Instant};

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::eval::{self, Reply};

/// Most seconds `timeout` takes: MCP clients often give up on a call after 60 s, and the mesh needs time too.
const MAX_LIMIT: u64 = 45;
/// Time a job may take beyond its limit: placement, start, the answer's way back.
const MESH_MARGIN: Duration = Duration::from_secs(10);
/// Time `eval` here may take beyond its limit before it is stopped (its own watchdog ends it sooner).
const HERE_MARGIN: Duration = Duration::from_secs(5);
/// How long `shared-compute where` may take.
const ASK: Duration = Duration::from_secs(10);
/// Most bytes read from a child's stdout or stderr: `answer` and `full` at their longest, escaped, with room.
const MAX_OUTPUT: u64 = 4 * eval::MAX_ANSWER as u64 + 4096;
/// What a machine with nspire-compute and Giac announces on the mesh.
const ENGINE_CAP: &str = "tool/nspire-compute";
/// What a machine with a TI-Nspire on USB announces on the mesh.
const HANDHELD_CAP: &str = "device/nspire";

const INSTRUCTIONS: &str = "One tool, calculate: TI-Nspire CX CAS answers in the handheld's own forms, computed by \
	Nspire Desktop's engine on the best free machine of the shared-compute mesh (or here). Use it for exact algebra, \
	calculus, equation solving, matrices, statistics and finance, and to check what a TI-Nspire would answer. With \
	where \"handheld\", a real TI-Nspire computes it and the answer is an image of its screen.";

/// The MCP server: no state of its own; each call is a fresh problem.
#[derive(Clone)]
pub struct Server;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CalculateArgs {
	/// The expression in TI-Nspire syntax, as typed on the handheld: "solve(x^2=2,x)", "factor(x^4-1)",
	/// "d(sin(x)^2,x)", "∫(x^2,x,0,1)", "nCr(52,5)". Join statements with ":" ("f(x):=x^2:f(3)"). At most 4096 bytes.
	expression: String,
	/// Angle mode: "radian" (default), "degree" or "gradian".
	angle: Option<String>,
	/// Calculation mode: "auto" (default: exact unless a decimal appears), "exact" or "approx".
	mode: Option<String>,
	/// Display digits: "float" (12 significant), "float1" to "float12" (default "float6") or "fix0" to "fix12".
	digits: Option<String>,
	/// Time limit in seconds, 1 to 45 (default 30).
	timeout: Option<u64>,
	/// Where to compute: "auto" (default: the best free machine of the shared-compute mesh, else this one), "here"
	/// (this machine) or "handheld" (the real TI-Nspire on whichever machine it is plugged into, if its owner turned
	/// that on: it types the expression into its Scratchpad, and the answer is an image of the answer rows).
	#[serde(rename = "where")]
	place: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Answer {
	/// The answer as the handheld shows it; none from the handheld itself, whose answer is the image.
	#[serde(skip_serializing_if = "Option::is_none")]
	answer: Option<String>,
	/// The answer with 14 significant digits, when that differs.
	#[serde(skip_serializing_if = "Option::is_none")]
	full: Option<String>,
	/// The answer's length in bytes when it was cut at 24000.
	#[serde(skip_serializing_if = "Option::is_none")]
	cut_from: Option<usize>,
	/// The mesh node that computed it, or "here".
	machine: String,
	/// Why "auto" computed it here, or what went wrong on the handheld after its answer had come.
	#[serde(skip_serializing_if = "Option::is_none")]
	note: Option<String>,
	/// The handheld's answer rows: a PNG in base64, sent as an image.
	#[serde(skip)]
	#[schemars(skip)]
	image: Option<String>,
}

/// One calculation: the `eval` options, the expression, the limit and where.
struct Calc {
	options: Vec<String>,
	expr: String,
	limit: u64,
	place: String,
}

impl Calc {
	/// The calculation `a` asks for, checked as `eval` checks it before anything runs.
	fn new(a: CalculateArgs) -> Result<Calc, String> {
		let limit = a.timeout.unwrap_or(eval::DEFAULT_LIMIT);
		if !(1..=MAX_LIMIT).contains(&limit) {
			return Err(format!("timeout {limit}: give whole seconds from 1 to {MAX_LIMIT}"));
		}
		let place = a.place.unwrap_or_else(|| "auto".into());
		let mut options = Vec::new();
		match place.as_str() {
			"auto" | "here" => {}
			"handheld" => options.push("--handheld".to_owned()),
			other => return Err(format!("where {other:?}: use auto, here or handheld")),
		}
		for (flag, value) in [("--angle", a.angle), ("--mode", a.mode), ("--digits", a.digits)] {
			if let Some(v) = value {
				options.extend([flag.to_owned(), v]);
			}
		}
		let calc = Calc {
			options,
			expr: a.expression,
			limit,
			place,
		};
		eval::parse_args(&calc.words(limit)[1..])?;
		Ok(calc)
	}

	/// The `eval` command line, without the program: the expression is one word after `--`, so it never becomes
	/// an option, and a mesh job gets several words, which shared-compute runs without a shell.
	fn words(&self, limit: u64) -> Vec<String> {
		let mut w: Vec<String> = ["eval", "--json", "--timeout"].map(String::from).into();
		w.push(limit.to_string());
		w.extend(self.options.iter().cloned());
		w.extend(["--".to_owned(), self.expr.clone()]);
		w
	}

	/// Evaluate with `eval` on this machine.
	async fn here(&self, limit: u64) -> Result<Reply, String> {
		let exe = std::env::current_exe().map_err(|e| format!("nspire-compute cannot find itself: {e}"))?;
		let mut cmd = Command::new(exe);
		// Giac writes relative names into its working folder: never the client's project.
		cmd.args(self.words(limit)).current_dir(std::env::temp_dir());
		let out = output(&mut cmd, Duration::from_secs(limit) + HERE_MARGIN).await?;
		reply(&out).ok_or_else(|| format!("nspire-compute eval gave no answer: {}", last_line(&out.stderr)))
	}

	/// Evaluate as a job on the best machine with `cap`: that machine's name and its reply, or why there is none.
	/// A reply is `eval`'s own, an error in it included.
	async fn on_mesh(&self, cap: &str) -> Result<(String, Reply), String> {
		let node = best_node(cap).await?;
		let mut cmd = Command::new("shared-compute");
		cmd.args(["run", "--on", &node, "--no-inputs", "--no-return", "--timeout"])
			.arg((self.limit + HERE_MARGIN.as_secs()).to_string())
			.args(["--", "nspire-compute"])
			.args(self.words(self.limit));
		let out = output(&mut cmd, Duration::from_secs(self.limit) + MESH_MARGIN).await?;
		reply(&out)
			.map(|r| (node.clone(), r))
			.ok_or_else(|| format!("the job on {node} failed: {}", last_line(&out.stderr)))
	}

	/// `auto`: the mesh, else here with the time the call has left.
	async fn auto(&self) -> Result<Answer, String> {
		let started = Instant::now();
		let why = match self.on_mesh(ENGINE_CAP).await {
			Ok((node, r)) if r.exit != eval::NO_ENGINE => return finish(r, &node, None),
			Ok((node, r)) => format!("{node}: {}", r.error.unwrap_or_default()),
			Err(why) => why,
		};
		let left = (Duration::from_secs(self.limit) + MESH_MARGIN)
			.saturating_sub(started.elapsed())
			.as_secs()
			.min(self.limit);
		if left == 0 {
			return Err(format!("the mesh took the whole time limit: {why}"));
		}
		finish(self.here(left).await?, "here", Some(format!("computed here: {why}")))
	}

	/// `handheld`: the machine that announces a calculator; without a mesh, this one.
	async fn handheld(&self) -> Result<Answer, String> {
		if !on_path("shared-compute") {
			return finish(self.here(self.limit).await?, "here", None);
		}
		let (node, r) = self
			.on_mesh(HANDHELD_CAP)
			.await
			.map_err(|why| format!("no machine with a TI-Nspire can take it: {why}"))?;
		finish(r, &node, None)
	}

	async fn run(&self) -> Result<Answer, String> {
		match self.place.as_str() {
			"here" => finish(self.here(self.limit).await?, "here", None),
			"handheld" => self.handheld().await,
			_ => self.auto().await,
		}
	}
}

/// Whether `program` is in a folder on `PATH`.
fn on_path(program: &str) -> bool {
	std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// The answer in `r`, or its error naming the machine.
fn finish(r: Reply, machine: &str, note: Option<String>) -> Result<Answer, String> {
	match r.answer {
		answer if r.exit == 0 && (answer.is_some() || r.image.is_some()) => Ok(Answer {
			answer,
			full: r.full,
			cut_from: r.cut_from,
			machine: machine.to_owned(),
			note: note.or(r.note),
			image: r.image,
		}),
		_ => {
			let error = r.error.unwrap_or_else(|| format!("exit {}", r.exit));
			let machine = if machine == "here" { "this machine" } else { machine };
			Err(match note {
				Some(n) => format!("{error} (on {machine}; {n})"),
				None => format!("{error} (on {machine})"),
			})
		}
	}
}

#[derive(Deserialize)]
struct Placement {
	node: String,
	#[serde(default)]
	score: f64,
	#[serde(default)]
	eligible: bool,
	#[serde(default)]
	notes: Vec<String>,
}

/// The best machine the mesh offers now for `cap`, or why there is none.
async fn best_node(cap: &str) -> Result<String, String> {
	let out = output(Command::new("shared-compute").args(["where", "--json", cap]), ASK).await?;
	// With no machine for `cap` it exits 1, and the list still says why.
	let list: Vec<Placement> = match serde_json::from_slice(&out.stdout) {
		Ok(list) => list,
		Err(_) if out.code != Some(0) => {
			return Err(format!("shared-compute where failed: {}", last_line(&out.stderr)));
		}
		Err(e) => return Err(format!("shared-compute where gave no list: {e}")),
	};
	if let Some(best) = list
		.iter()
		.filter(|p| p.eligible)
		.max_by(|a, b| a.score.total_cmp(&b.score))
	{
		return Ok(best.node.clone());
	}
	let lacks = format!("lacks {cap}");
	if list.iter().all(|p| p.notes.contains(&lacks)) {
		return Err(format!("no machine on the mesh has {cap}"));
	}
	let why: Vec<String> = list
		.iter()
		.map(|p| format!("{}: {}", p.node, p.notes.first().map_or("not eligible", String::as_str)))
		.collect();
	Err(format!("no machine on the mesh can take it ({})", why.join("; ")))
}

struct Output {
	code: Option<i32>,
	stdout: Vec<u8>,
	stderr: Vec<u8>,
}

/// Run `cmd` to its end, for at most `wait`, its output capped. The child dies when the call ends or is dropped.
async fn output(cmd: &mut Command, wait: Duration) -> Result<Output, String> {
	let program = cmd.as_std().get_program().to_string_lossy().into_owned();
	let mut child = cmd
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.kill_on_drop(true)
		.spawn()
		.map_err(|e| match e.kind() {
			std::io::ErrorKind::NotFound => format!("{program} is not installed"),
			_ => format!("{program} could not start: {e}"),
		})?;
	let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
		return Err(format!("{program} has no output pipes"));
	};
	let run = async {
		let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
		let (mut out, mut err) = (out.take(MAX_OUTPUT), err.take(MAX_OUTPUT));
		let _ = tokio::join!(out.read_to_end(&mut stdout), err.read_to_end(&mut stderr));
		(child.wait().await, stdout, stderr)
	};
	match tokio::time::timeout(wait, run).await {
		Ok((Ok(status), stdout, stderr)) => Ok(Output {
			code: status.code(),
			stdout,
			stderr,
		}),
		Ok((Err(e), ..)) => Err(format!("{program}: {e}")),
		Err(_) => Err(format!("{program} gave no answer within {} s", wait.as_secs())),
	}
}

/// `eval`'s reply in `out`. Only a reply whose exit code is the process's counts: any other came from the mesh.
fn reply(out: &Output) -> Option<Reply> {
	let text = String::from_utf8_lossy(&out.stdout);
	let line = text.lines().rev().find(|l| !l.trim().is_empty())?;
	let r: Reply = serde_json::from_str(line).ok()?;
	(out.code == Some(i32::from(r.exit))).then_some(r)
}

/// The last line of a child's stderr, short, for an error message.
fn last_line(stderr: &[u8]) -> String {
	let text = String::from_utf8_lossy(stderr);
	let line = text
		.lines()
		.rev()
		.find(|l| !l.trim().is_empty())
		.unwrap_or("no message");
	line.chars().take(300).collect()
}

#[tool_router]
impl Server {
	#[tool(
		description = "Evaluate a TI-Nspire CX CAS expression and get the answer as the handheld shows it: exact \
		               forms (√(2)/2, π/4), solve, factor, expand, derivatives d(), integrals ∫(), limits, \
		               matrices, statistics, finance. Syntax is TI's. Each call starts with no variables; join \
		               statements with \":\". By default it runs on the best free machine of the shared-compute \
		               mesh, and on this machine when the mesh cannot take it. With where \"handheld\" a real \
		               TI-Nspire types it into its Scratchpad as string(EXPR): that answer is an image of the \
		               handheld's answer rows, not text, and the call refuses anything that could store, loop, run a \
		               program or change a setting.",
		annotations(title = "Calculate", read_only_hint = false, open_world_hint = false),
		output_schema = rmcp::handler::server::common::schema_for_output::<Answer>()
	)]
	async fn calculate(
		&self,
		Parameters(a): Parameters<CalculateArgs>,
		ctx: RequestContext<RoleServer>,
	) -> Result<CallToolResult, String> {
		let calc = Calc::new(a)?;
		// One deadline for the whole call, so it ends before a client's 60 s timeout whatever the mesh does.
		let deadline = Duration::from_secs(calc.limit) + MESH_MARGIN;
		let answer = tokio::select! {
			r = tokio::time::timeout(deadline, calc.run()) => match r {
				Ok(r) => r?,
				Err(_) => return Err(format!("no answer within {} s", deadline.as_secs())),
			},
			() = ctx.ct.cancelled() => return Err("cancelled".into()),
		};
		let value = serde_json::to_value(&answer).map_err(|e| e.to_string())?;
		let mut result = CallToolResult::structured(value);
		if let Some(png) = answer.image {
			result.content.push(ContentBlock::image(png, "image/png"));
		}
		Ok(result)
	}
}

#[tool_handler]
impl ServerHandler for Server {
	fn get_info(&self) -> ServerConfig {
		ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
			.with_server_info(
				Implementation::new(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION")).with_title("TI-Nspire CAS"),
			)
			.with_instructions(INSTRUCTIONS)
	}
}

/// `nspire-compute mcp`.
pub fn main() -> ExitCode {
	let served = tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.map_err(|e| e.to_string())
		.and_then(|rt| {
			rt.block_on(async {
				match Server.serve(rmcp::transport::stdio()).await {
					Ok(service) => service.waiting().await.map(drop).map_err(|e| e.to_string()),
					Err(e) => Err(e.to_string()),
				}
			})
		});
	match served {
		Ok(()) => ExitCode::SUCCESS,
		Err(e) => {
			eprintln!("nspire-compute mcp: {e}");
			ExitCode::FAILURE
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn args(json: serde_json::Value) -> CalculateArgs {
		serde_json::from_value(json).expect("valid arguments")
	}

	#[test]
	fn calculations_are_checked_before_they_run() {
		let c = Calc::new(args(
			serde_json::json!({ "expression": "1+1", "angle": "degree", "timeout": 45 }),
		))
		.expect("valid");
		assert_eq!(
			c.words(45),
			["eval", "--json", "--timeout", "45", "--angle", "degree", "--", "1+1"]
		);
		for bad in [
			serde_json::json!({ "expression": "1", "timeout": 46 }),
			serde_json::json!({ "expression": "1", "timeout": 0 }),
			serde_json::json!({ "expression": "1", "digits": "float13" }),
			serde_json::json!({ "expression": "1", "mode": "fast" }),
			serde_json::json!({ "expression": "" }),
			serde_json::json!({ "expression": "1".repeat(eval::MAX_EXPR + 1) }),
		] {
			assert!(Calc::new(args(bad.clone())).is_err(), "{bad} was accepted");
		}
		let c = Calc::new(args(serde_json::json!({ "expression": "1", "where": "handheld" }))).expect("valid");
		assert_eq!(
			c.words(30),
			["eval", "--json", "--timeout", "30", "--handheld", "--", "1"]
		);
		assert!(Calc::new(args(serde_json::json!({ "expression": "1", "where": "moon" }))).is_err());
		// An expression that looks like an option stays the expression.
		let c = Calc::new(args(serde_json::json!({ "expression": "--help" }))).expect("valid");
		assert_eq!(c.words(30).last().map(String::as_str), Some("--help"));
	}

	#[test]
	fn only_evals_own_exit_code_makes_a_reply() {
		let line = br#"{"exit":1,"error":"Error: Syntax error"}"#.to_vec();
		let out = |code| Output {
			code: Some(code),
			stdout: line.clone(),
			stderr: Vec::new(),
		};
		assert_eq!(reply(&out(1)).map(|r| r.exit), Some(1));
		assert!(reply(&out(125)).is_none());
		assert!(
			reply(&Output {
				code: Some(0),
				stdout: b"not json\n".to_vec(),
				stderr: Vec::new()
			})
			.is_none()
		);
	}

	#[test]
	fn a_handheld_answer_is_an_image() {
		let r = Reply {
			image: Some("iVBORw0KGgo=".into()),
			path: Some("/run/user/1000/nspire-compute/answer-1-2.png".into()),
			..Reply::default()
		};
		let a = finish(r, "pc", None).expect("an answer");
		assert_eq!(a.image.as_deref(), Some("iVBORw0KGgo="));
		assert_eq!(
			serde_json::to_value(&a).expect("serialises"),
			serde_json::json!({ "machine": "pc" })
		);
		// Neither text nor an image: no answer.
		assert!(finish(Reply::default(), "pc", None).is_err());
	}

	#[test]
	fn errors_name_the_machine() {
		let r = Reply {
			exit: eval::EXPRESSION,
			error: Some("Error: Syntax error".into()),
			..Reply::default()
		};
		assert_eq!(
			finish(r, "pc", None).expect_err("an error"),
			"Error: Syntax error (on pc)"
		);
	}
}
