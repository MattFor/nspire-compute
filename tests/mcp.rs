//! `nspire-compute mcp` over stdio, as an MCP client starts it, against a stand-in mesh. No test reaches a real
//! shared-compute: `PATH` holds only the stand-in (or nothing) and system folders.

mod common;

use std::path::Path;

use common::{BIN, fake_mesh, recorded, scratch, seal};
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::{RoleClient, RunningService};
use rmcp::transport::TokioChildProcess;
use serde_json::{Value, json};

type Client = RunningService<RoleClient, ()>;

/// The server with `path` as its whole `PATH`; jobs of the stand-in mesh keep their words in `mesh`.
async fn spawn(path: &str, mesh: &Path) -> Client {
	let mut cmd = tokio::process::Command::new(BIN);
	seal(cmd.as_std_mut(), mesh);
	cmd.arg("mcp")
		.env("PATH", path)
		.env("FAKE_DIR", mesh)
		.env_remove("NSPIRE_GIAC")
		.current_dir(mesh);
	let child = TokioChildProcess::new(cmd).expect("nspire-compute mcp starts");
	().serve(child).await.expect("initialises")
}

/// The server with the stand-in mesh first on `PATH`.
async fn with_mesh(mesh: &Path) -> Client {
	spawn(&format!("{}:/usr/bin:/bin", mesh.display()), mesh).await
}

async fn call(client: &Client, args: Value) -> CallToolResult {
	let Value::Object(m) = args else {
		panic!("arguments are an object")
	};
	let params = CallToolRequestParams::new("calculate").with_arguments(m);
	client.call_tool(params).await.expect("the call reaches the server")
}

fn text(r: &CallToolResult) -> String {
	r.content
		.iter()
		.filter_map(|c| c.as_text().map(|t| t.text.clone()))
		.collect::<Vec<_>>()
		.join("\n")
}

async fn answer(client: &Client, args: Value) -> Value {
	let r = call(client, args.clone()).await;
	assert_ne!(r.is_error, Some(true), "{args} failed: {}", text(&r));
	r.structured_content.unwrap_or(Value::Null)
}

/// The `run` words before the expression, for a calculation with `options` and the default limit.
fn run_words(node: &str, options: &[&str]) -> Vec<String> {
	let mut w = vec![
		"run",
		"--on",
		node,
		"--no-inputs",
		"--no-return",
		"--timeout",
		"35",
		"--",
		"nspire-compute",
		"eval",
		"--json",
		"--timeout",
		"30",
	];
	w.extend(options);
	w.push("--");
	w.into_iter().map(str::to_owned).collect()
}

#[tokio::test]
async fn serves_calculate_here() {
	let dir = scratch("here");
	let client = spawn(&dir.display().to_string(), &dir).await;
	let info = client.peer_info().expect("initialised");
	assert_eq!(
		info.server_info.as_ref().map(|s| s.name.as_str()),
		Some("nspire-compute")
	);
	let tools = client.list_all_tools().await.expect("tools/list");
	assert_eq!(tools.iter().map(|t| t.name.as_ref()).collect::<Vec<_>>(), ["calculate"]);
	let a = answer(&client, json!({ "expression": "2+3", "where": "here" })).await;
	assert_eq!(a, json!({ "answer": "5", "machine": "here" }));
	let a = answer(
		&client,
		json!({ "expression": "1/3", "mode": "approx", "digits": "fix2", "where": "here" }),
	)
	.await;
	assert_eq!(a["answer"], "0.33");
	assert_eq!(a["full"], "0.33333333333333");
	let r = call(&client, json!({ "expression": "1", "timeout": 46 })).await;
	assert_eq!(r.is_error, Some(true));
	let r = call(&client, json!({ "expression": "1", "where": "moon" })).await;
	assert_eq!(r.is_error, Some(true));
	// Without a mesh the handheld is the one on this machine, off until its owner turns it on.
	let r = call(&client, json!({ "expression": "1+1", "where": "handheld" })).await;
	assert_eq!(r.is_error, Some(true));
	assert!(text(&r).contains("handheld = true"), "{}", text(&r));
	assert!(text(&r).ends_with("(on this machine)"), "{}", text(&r));
	// Turned on, it still finds no nspired socket in the scratch folder (or, without a calculator, stops sooner).
	std::fs::create_dir_all(dir.join("nspire-compute")).expect("folder");
	std::fs::write(dir.join("nspire-compute/config.toml"), "handheld = true\n").expect("written");
	let r = call(&client, json!({ "expression": "1+1", "where": "handheld" })).await;
	assert_eq!(r.is_error, Some(true));
	assert!(
		text(&r).contains("nspired") || text(&r).contains("no TI-Nspire"),
		"{}",
		text(&r)
	);
	client.cancel().await.expect("closes");
}

#[tokio::test]
async fn handheld_goes_to_the_machine_that_announces_one() {
	let mesh = fake_mesh();
	let client = with_mesh(&mesh).await;
	let r = call(&client, json!({ "expression": "1+1", "where": "handheld" })).await;
	assert_eq!(r.is_error, Some(true));
	assert!(text(&r).ends_with("(on fast)"), "{}", text(&r));
	assert_eq!(
		recorded(&mesh, "where"),
		Some(vec!["where".into(), "--json".into(), "device/nspire".into()])
	);
	let mut words = run_words("fast", &["--handheld"]);
	words.push("1+1".into());
	assert_eq!(recorded(&mesh, "run"), Some(words));

	// No machine has one: a refusal that says so, never the engine instead.
	std::fs::remove_file(mesh.join("run.args")).expect("removed");
	std::fs::write(
		mesh.join("where.json"),
		r#"[{"node": "fast", "score": 3.0, "notes": ["lacks device/nspire"], "eligible": false}]"#,
	)
	.expect("written");
	let r = call(&client, json!({ "expression": "1+1", "where": "handheld" })).await;
	assert_eq!(r.is_error, Some(true));
	assert!(
		text(&r).contains("no machine with a TI-Nspire") && text(&r).contains("on the mesh has device/nspire"),
		"{}",
		text(&r)
	);
	assert_eq!(recorded(&mesh, "run"), None);
	client.cancel().await.expect("closes");
}

#[tokio::test]
async fn auto_runs_on_the_best_free_machine() {
	let mesh = fake_mesh();
	let client = with_mesh(&mesh).await;
	let a = answer(&client, json!({ "expression": "2+3", "angle": "degree" })).await;
	assert_eq!(a, json!({ "answer": "5", "machine": "fast" }));
	assert_eq!(
		recorded(&mesh, "where"),
		Some(vec!["where".into(), "--json".into(), "tool/nspire-compute".into()])
	);
	let mut words = run_words("fast", &["--angle", "degree"]);
	words.push("2+3".into());
	assert_eq!(recorded(&mesh, "run"), Some(words));
	// An error in the expression is the answer: it is not computed again here.
	let r = call(&client, json!({ "expression": "2+" })).await;
	assert_eq!(r.is_error, Some(true));
	assert!(text(&r).ends_with("(on fast)"), "{}", text(&r));
	client.cancel().await.expect("closes");
}

#[tokio::test]
async fn expressions_reach_the_job_as_text() {
	let mesh = fake_mesh();
	let client = with_mesh(&mesh).await;
	let marker = mesh.join("ran");
	let m = marker.display();
	for expr in [
		format!("1+1; touch {m}"),
		format!("1+1 && touch {m}"),
		format!("$(touch {m})"),
		format!("`touch {m}`"),
		format!("1+1\ntouch {m}"),
		format!("\"x\" 'y' ; touch {m} #"),
		"-x^2".into(),
		"--handheld".into(),
		"--help".into(),
		"--timeout 600".into(),
	] {
		let r = call(&client, json!({ "expression": expr })).await;
		let words = recorded(&mesh, "run").expect("the job ran");
		let mut want = run_words("fast", &[]);
		want.push(expr.clone());
		assert_eq!(words, want, "{expr:?}");
		assert!(!marker.exists(), "{expr:?} ran a command");
		// Every one is TI text: an answer or a TI error, never a usage error.
		assert!(!text(&r).contains("unknown option"), "{expr:?}: {}", text(&r));
	}
	client.cancel().await.expect("closes");
}

#[tokio::test]
async fn falls_back_here_when_the_mesh_cannot_take_it() {
	// No shared-compute at all.
	let dir = scratch("nomesh");
	let client = spawn(&dir.display().to_string(), &dir).await;
	let a = answer(&client, json!({ "expression": "2+3" })).await;
	assert_eq!(a["machine"], "here");
	assert!(
		a["note"]
			.as_str()
			.is_some_and(|n| n.contains("shared-compute is not installed")),
		"{a}"
	);
	client.cancel().await.expect("closes");

	// No machine takes jobs now.
	let mesh = fake_mesh();
	std::fs::write(
		mesh.join("where.json"),
		r#"[{"node": "busy", "score": 6.0, "notes": ["full now"], "eligible": false}]"#,
	)
	.expect("written");
	let client = with_mesh(&mesh).await;
	let a = answer(&client, json!({ "expression": "2+3" })).await;
	assert_eq!(a["machine"], "here");
	assert!(a["note"].as_str().is_some_and(|n| n.contains("busy: full now")), "{a}");
	assert_eq!(recorded(&mesh, "run"), None);

	// No machine has it.
	std::fs::write(
		mesh.join("where.json"),
		r#"[{"node": "pi", "score": 0.0, "notes": ["lacks tool/nspire-compute"], "eligible": false}]"#,
	)
	.expect("written");
	let a = answer(&client, json!({ "expression": "2+3" })).await;
	assert_eq!(a["machine"], "here");
	assert!(
		a["note"]
			.as_str()
			.is_some_and(|n| n.contains("no machine on the mesh has tool/nspire-compute")),
		"{a}"
	);

	// The job fails on the way.
	std::fs::write(mesh.join("where.json"), common::WHERE).expect("written");
	std::fs::write(mesh.join("run.fail"), "").expect("written");
	let a = answer(&client, json!({ "expression": "2+3" })).await;
	assert_eq!(a["machine"], "here");
	assert!(a["note"].as_str().is_some_and(|n| n.contains("lost link")), "{a}");
	client.cancel().await.expect("closes");
}

#[tokio::test]
async fn a_silent_job_ends_in_an_error_and_is_stopped() {
	let mesh = fake_mesh();
	std::fs::write(mesh.join("run.hang"), "").expect("written");
	let client = with_mesh(&mesh).await;
	let started = std::time::Instant::now();
	let r = call(&client, json!({ "expression": "2+3", "timeout": 1 })).await;
	let took = started.elapsed();
	assert_eq!(r.is_error, Some(true), "{}", text(&r));
	assert!(text(&r).contains("11 s"), "{}", text(&r));
	assert!(took < std::time::Duration::from_secs(14), "{took:?}");
	let pid = std::fs::read_to_string(mesh.join("run.pid")).expect("the job started");
	let stat = std::path::PathBuf::from(format!("/proc/{}/stat", pid.trim()));
	// Killed at once; the runtime reaps it soon after.
	let gone = (0..100).any(|_| {
		let alive = std::fs::read_to_string(&stat).is_ok_and(|s| !s.contains(") Z "));
		if alive {
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
		!alive
	});
	assert!(gone, "the job's process is still running");
	client.cancel().await.expect("closes");
}
