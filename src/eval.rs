//! `nspire-compute eval`: one expression through Nspire Desktop's CAS layer, answered in TI's form.

use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Duration;

use nspire_cas::{Cas, CasError, GiacCas, locate_giac};
use nspire_math::chars::to_unicode;
use nspire_math::format::{AngleMode, CalculationMode, DisplayDigits, DisplaySettings};
use nspire_math::{parse, to_linear};
use serde::{Deserialize, Serialize};

/// Longest expression, in bytes.
pub const MAX_EXPR: usize = 4096;
/// Longest answer given, in bytes: a longer one is cut and says how long it was.
pub const MAX_ANSWER: usize = 24_000;
/// Time limit without `--timeout`, in seconds.
pub const DEFAULT_LIMIT: u64 = 30;
/// Most `--timeout` takes, in seconds.
pub const MAX_LIMIT: u64 = 600;
/// How long past the limit the evaluation may take to stop by itself before the process ends it.
const GRACE: Duration = Duration::from_secs(1);

// Exit codes. All stay below 124: shared-compute reports its own failures as 125 and signals as 128 and up.
/// The expression has an error (TI's `Error: …`).
pub const EXPRESSION: u8 = 1;
/// The command line is wrong.
pub const USAGE: u8 = 2;
/// No engine here: Giac is missing or failed, or (`--handheld`) no calculator can evaluate.
pub const NO_ENGINE: u8 = 3;
/// The time limit ran out.
pub const TIME: u8 = 4;

pub const HELP: &str = "nspire-compute eval [OPTIONS] [--] EXPR...: evaluate a TI-Nspire CAS expression here.
The words of EXPR are joined with spaces; put -- before an expression that starts with -.
  --angle radian|degree|gradian      angle mode (radian)
  --mode auto|exact|approx           calculation mode (auto)
  --digits float|floatN|fixN         display digits, floatN 1-12, fixN 0-12 (float6)
  --timeout SECS                     time limit, 1-600 (30)
  --json                             print one JSON object instead of text
  --handheld                         evaluate on the TI-Nspire connected here, in its Scratchpad (see the docs)
Exit codes: 0 answer, 1 error in the expression, 2 usage, 3 no engine (giac or calculator missing), 4 time limit.";

/// One evaluation as the command line asks for it.
#[derive(Debug, PartialEq)]
pub struct Request {
	/// The expression in TI's linear syntax.
	pub expr: String,
	/// Angle, calculation mode and digits; the rest as TI's defaults.
	pub settings: DisplaySettings,
	/// Time limit.
	pub limit: Duration,
	/// Answer in JSON.
	pub json: bool,
	/// Evaluate on the calculator connected to this machine.
	pub handheld: bool,
}

/// What `eval --json` prints, and what the MCP server reads back from a job.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reply {
	/// The exit code.
	pub exit: u8,
	/// The answer as TI shows it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub answer: Option<String>,
	/// The answer with 14 significant digits, when it differs.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub full: Option<String>,
	/// Length in bytes of an answer cut at [`MAX_ANSWER`].
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cut_from: Option<usize>,
	/// Why there is no answer.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
	/// `--handheld`: the handheld's answer rows or, after a stop, its last screen: a PNG in base64.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub image: Option<String>,
	/// `--handheld`: where that PNG was saved on the machine with the handheld.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub path: Option<String>,
	/// `--handheld`: what went wrong after the answer had come.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub note: Option<String>,
}

/// Read the command line after `eval`.
pub fn parse_args(args: &[String]) -> Result<Request, String> {
	let mut settings = DisplaySettings::default();
	let mut limit = DEFAULT_LIMIT;
	let (mut json, mut handheld) = (false, false);
	let mut i = 0;
	while i < args.len() {
		let arg = args[i].as_str();
		let value = || {
			args.get(i + 1)
				.map(String::as_str)
				.ok_or_else(|| format!("{arg} needs a value"))
		};
		match arg {
			"--" => {
				i += 1;
				break;
			}
			"--json" => json = true,
			"--handheld" => handheld = true,
			"--angle" => settings.angle = angle(value()?)?,
			"--mode" => settings.calculation = mode(value()?)?,
			"--digits" => settings.digits = digits(value()?)?,
			"--timeout" => limit = timeout(value()?, MAX_LIMIT)?,
			_ if arg.starts_with('-') && arg.len() > 1 => {
				return Err(format!(
					"unknown option {arg}; put -- before an expression that starts with -"
				));
			}
			_ => break,
		}
		i += if matches!(arg, "--json" | "--handheld") { 1 } else { 2 };
	}
	let expr = args[i.min(args.len())..].join(" ");
	if expr.trim().is_empty() {
		return Err("no expression given".into());
	}
	if expr.len() > MAX_EXPR {
		return Err(format!(
			"the expression has {} bytes; the most is {MAX_EXPR}",
			expr.len()
		));
	}
	Ok(Request {
		expr,
		settings,
		limit: Duration::from_secs(limit),
		json,
		handheld,
	})
}

fn angle(v: &str) -> Result<AngleMode, String> {
	match v.to_ascii_lowercase().as_str() {
		"radian" => Ok(AngleMode::Radian),
		"degree" => Ok(AngleMode::Degree),
		"gradian" => Ok(AngleMode::Gradian),
		_ => Err(format!("angle {v:?}: use radian, degree or gradian")),
	}
}

fn mode(v: &str) -> Result<CalculationMode, String> {
	match v.to_ascii_lowercase().as_str() {
		"auto" => Ok(CalculationMode::Auto),
		"exact" => Ok(CalculationMode::Exact),
		"approx" => Ok(CalculationMode::Approximate),
		_ => Err(format!("mode {v:?}: use auto, exact or approx")),
	}
}

fn digits(v: &str) -> Result<DisplayDigits, String> {
	let v = v.to_ascii_lowercase();
	let n = |rest: &str, low: u8| rest.parse::<u8>().ok().filter(|n| (low..=12).contains(n));
	let d = if v == "float" {
		Some(DisplayDigits::Float)
	} else if let Some(rest) = v.strip_prefix("float") {
		n(rest, 1).map(DisplayDigits::FloatN)
	} else if let Some(rest) = v.strip_prefix("fix") {
		n(rest, 0).map(DisplayDigits::Fix)
	} else {
		None
	};
	d.ok_or_else(|| format!("digits {v:?}: use float, float1 to float12 or fix0 to fix12"))
}

/// A time limit in whole seconds, 1 to `max`.
pub fn timeout(v: &str, max: u64) -> Result<u64, String> {
	v.parse::<u64>()
		.ok()
		.filter(|s| (1..=max).contains(s))
		.ok_or_else(|| format!("timeout {v:?}: give whole seconds from 1 to {max}"))
}

/// What Nspire Desktop gives its engine: a sum of thousands of terms overflows the 2 MB of an ordinary thread.
const STACK: usize = 64 << 20;

/// Evaluate `req` with a fresh problem; the answer, or why there is none.
pub fn evaluate(req: &Request) -> Reply {
	if req.handheld {
		return crate::handheld::evaluate(req, Path::new(crate::handheld::USB_DEVICES));
	}
	let mut cas = GiacCas::new();
	cas.set_timeout(req.limit);
	let brk = cas.break_handle();
	let (tx, rx) = mpsc::channel();
	let (expr, settings, limit) = (req.expr.clone(), req.settings, req.limit);
	// The engine's own limit covers Giac; the fast path and TI's own commands run in this process, so a watchdog
	// covers them.
	let started = std::thread::Builder::new().stack_size(STACK).spawn(move || {
		let _ = tx.send(run(&mut cas, &expr, &settings, limit));
	});
	if let Err(e) = started {
		return failed(NO_ENGINE, format!("cannot start the calculation: {e}"));
	}
	match rx.recv_timeout(req.limit + GRACE) {
		Ok(reply) => reply,
		Err(_) => {
			brk.trigger();
			// Let the engine stop Giac before the process ends.
			let _ = rx.recv_timeout(GRACE);
			failed(TIME, time_limit(req.limit))
		}
	}
}

fn run(cas: &mut GiacCas, expr: &str, settings: &DisplaySettings, limit: Duration) -> Reply {
	let node = match parse(expr) {
		Ok(n) => n,
		Err(e) => return failed(EXPRESSION, format!("Error: {}", e.message)),
	};
	match cas.evaluate(&node, settings) {
		Ok(out) => {
			let (answer, cut_from) = cut(to_unicode(&to_linear(&out.display)));
			let (full, _) = cut(to_unicode(&to_linear(&out.full)));
			Reply {
				full: (full != answer).then_some(full),
				answer: Some(answer),
				cut_from,
				..Reply::default()
			}
		}
		Err(CasError::Timeout) => failed(TIME, time_limit(limit)),
		Err(CasError::Engine(_)) if locate_giac().is_none() => failed(
			NO_ENGINE,
			"giac is not installed on this machine; install giac or set NSPIRE_GIAC".into(),
		),
		Err(CasError::Engine(m)) => failed(NO_ENGINE, format!("the CAS engine failed: {m}")),
		Err(e) => failed(EXPRESSION, e.display()),
	}
}

fn time_limit(limit: Duration) -> String {
	format!("the time limit of {} s ran out", limit.as_secs())
}

pub(crate) fn failed(exit: u8, error: String) -> Reply {
	Reply {
		exit,
		error: Some(error),
		..Reply::default()
	}
}

/// `text` cut at [`MAX_ANSWER`] bytes on a character boundary, and its length when it was cut.
fn cut(mut text: String) -> (String, Option<usize>) {
	if text.len() <= MAX_ANSWER {
		return (text, None);
	}
	let len = text.len();
	let mut end = MAX_ANSWER;
	while !text.is_char_boundary(end) {
		end -= 1;
	}
	text.truncate(end);
	(text, Some(len))
}

/// `nspire-compute eval ARGS`.
pub fn main(args: &[String]) -> ExitCode {
	let req = match parse_args(args) {
		Ok(r) => r,
		Err(e) => {
			eprintln!("nspire-compute eval: {e}\n{HELP}");
			return ExitCode::from(USAGE);
		}
	};
	let reply = evaluate(&req);
	if req.json {
		match serde_json::to_string(&reply) {
			Ok(line) => println!("{line}"),
			Err(e) => eprintln!("nspire-compute eval: {e}"),
		}
	} else if let Some(answer) = &reply.answer {
		println!("{answer}");
		if let Some(len) = reply.cut_from {
			eprintln!("nspire-compute eval: answer cut at {MAX_ANSWER} of {len} bytes");
		}
	} else if reply.exit == 0
		&& let Some(path) = &reply.path
	{
		// A handheld answer is a picture of its answer rows.
		println!("{path}");
		if let Some(note) = &reply.note {
			eprintln!("nspire-compute eval: {note}");
		}
	} else if let Some(error) = &reply.error {
		eprintln!("{error}");
	}
	ExitCode::from(reply.exit)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn args(words: &[&str]) -> Vec<String> {
		words.iter().map(|w| (*w).to_owned()).collect()
	}

	fn request(words: &[&str]) -> Result<Request, String> {
		parse_args(&args(words))
	}

	#[test]
	fn defaults_are_ti_defaults() {
		let r = request(&["solve(x^2=2,x)"]).expect("parses");
		assert_eq!(r.expr, "solve(x^2=2,x)");
		assert_eq!(r.settings, DisplaySettings::default());
		assert_eq!(r.limit, Duration::from_secs(DEFAULT_LIMIT));
		assert!(!r.json && !r.handheld);
		assert!(request(&["--handheld", "1"]).expect("parses").handheld);
	}

	#[test]
	fn options_change_the_settings() {
		let r = request(&[
			"--angle",
			"degree",
			"--mode",
			"approx",
			"--digits",
			"fix2",
			"--timeout",
			"5",
			"--json",
			"sin(30)",
		])
		.expect("parses");
		assert_eq!(r.settings.angle, AngleMode::Degree);
		assert_eq!(r.settings.calculation, CalculationMode::Approximate);
		assert_eq!(r.settings.digits, DisplayDigits::Fix(2));
		assert_eq!(r.limit, Duration::from_secs(5));
		assert!(r.json);
		let r = request(&["--digits", "Float", "--mode", "EXACT", "--angle", "gradian", "1"]).expect("parses");
		assert_eq!(r.settings.digits, DisplayDigits::Float);
		assert_eq!(r.settings.calculation, CalculationMode::Exact);
		assert_eq!(r.settings.angle, AngleMode::Gradian);
		assert_eq!(
			request(&["--digits", "float12", "1"]).expect("parses").settings.digits,
			DisplayDigits::FloatN(12)
		);
		assert_eq!(
			request(&["--digits", "fix0", "1"]).expect("parses").settings.digits,
			DisplayDigits::Fix(0)
		);
	}

	#[test]
	fn bad_values_are_refused() {
		for words in [
			&["--angle", "turns", "1"][..],
			&["--mode", "fast", "1"],
			&["--digits", "float0", "1"],
			&["--digits", "float13", "1"],
			&["--digits", "fix13", "1"],
			&["--digits", "fix", "1"],
			&["--timeout", "0", "1"],
			&["--timeout", "601", "1"],
			&["--timeout", "1.5", "1"],
			&["--angle"],
			&["--json"],
			&[],
			&["  "],
			&["--bogus", "1"],
		] {
			assert!(request(words).is_err(), "{words:?} was accepted");
		}
	}

	#[test]
	fn the_expression_is_every_word_after_the_options() {
		assert_eq!(request(&["2", "+", "3"]).expect("parses").expr, "2 + 3");
		// After the first word of the expression, nothing is an option.
		assert_eq!(request(&["x", "--json"]).expect("parses").expr, "x --json");
		assert_eq!(request(&["--", "-x^2"]).expect("parses").expr, "-x^2");
		assert_eq!(request(&["--", "--json"]).expect("parses").expr, "--json");
		assert!(request(&["-x^2"]).is_err());
		// A lone - is an expression word (TI reads it as a syntax error).
		assert_eq!(request(&["-"]).expect("parses").expr, "-");
	}

	#[test]
	fn long_expressions_are_refused() {
		let max = "1".repeat(MAX_EXPR);
		assert!(request(&[&max]).is_ok());
		assert!(request(&[&format!("{max}1")]).is_err());
	}

	#[test]
	fn long_answers_are_cut_on_a_character() {
		let short = "√".repeat(10);
		assert_eq!(cut(short.clone()), (short, None));
		// √ is 3 bytes: the cut falls inside one and moves back to its start.
		let long = "√".repeat(MAX_ANSWER);
		let (text, len) = cut(long);
		assert_eq!(len, Some(MAX_ANSWER * 3));
		assert!(text.len() <= MAX_ANSWER && text.len() > MAX_ANSWER - 3);
		assert!(text.chars().all(|c| c == '√'));
	}

	#[test]
	fn numeric_entries_need_no_engine() {
		// The fast path answers these without Giac, so they hold wherever the tests run.
		let r = evaluate(&request(&["2+3"]).expect("parses"));
		assert_eq!((r.exit, r.answer.as_deref()), (0, Some("5")));
		let r = evaluate(&request(&["--mode", "approx", "--digits", "fix2", "1/3"]).expect("parses"));
		assert_eq!(r.answer.as_deref(), Some("0.33"));
		let r = evaluate(&request(&["--mode", "approx", "2/3"]).expect("parses"));
		assert_eq!(r.answer.as_deref(), Some("0.666667"));
		assert_eq!(r.full.as_deref(), Some("0.66666666666667"));
		let r = evaluate(&request(&["--angle", "degree", "sin(30.)"]).expect("parses"));
		assert_eq!(r.answer.as_deref(), Some("0.5"));
	}

	#[test]
	fn errors_are_ti_errors() {
		let r = evaluate(&request(&["2+"]).expect("parses"));
		assert_eq!(r.exit, EXPRESSION);
		assert!(r.error.as_deref().is_some_and(|e| e.starts_with("Error: ")), "{r:?}");
		let r = evaluate(&request(&["{1,2}+{1,2,3}"]).expect("parses"));
		assert_eq!(r.exit, EXPRESSION, "{r:?}");
	}

	#[test]
	fn replies_read_back() {
		let r = Reply {
			exit: 0,
			answer: Some("x=−√(2) or x=√(2)".into()),
			..Reply::default()
		};
		let line = serde_json::to_string(&r).expect("serialises");
		assert_eq!(line, r#"{"exit":0,"answer":"x=−√(2) or x=√(2)"}"#);
		assert_eq!(serde_json::from_str::<Reply>(&line).expect("parses"), r);
	}
}
