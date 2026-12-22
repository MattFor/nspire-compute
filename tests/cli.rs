//! `nspire-compute eval` as scripts and mesh jobs run it: answers, exit codes, limits.

mod common;

use std::process::{Command, Output};
use std::time::{Duration, Instant};

use common::{BIN, have_giac, scratch, script, seal};

fn eval(args: &[&str]) -> Output {
	seal(&mut Command::new(BIN), &scratch("eval"))
		.arg("eval")
		.args(args)
		.env_remove("NSPIRE_GIAC")
		.output()
		.expect("runs")
}

fn stdout(o: &Output) -> String {
	String::from_utf8_lossy(&o.stdout).trim_end().to_owned()
}

#[test]
fn command_line() {
	let o = Command::new(BIN).arg("--version").output().expect("runs");
	assert_eq!(stdout(&o), format!("nspire-compute {}", env!("CARGO_PKG_VERSION")));
	let o = Command::new(BIN).arg("--help").output().expect("runs");
	assert!(o.status.success() && stdout(&o).contains("claude mcp add"));
	let o = Command::new(BIN).args(["eval", "--help"]).output().expect("runs");
	assert!(o.status.success() && stdout(&o).contains("Exit codes"));
	for bad in [&[][..], &["bogus"], &["mcp", "extra"]] {
		let o = Command::new(BIN).args(bad).output().expect("runs");
		assert_eq!(o.status.code(), Some(2), "{bad:?}");
	}
}

#[test]
fn answers_and_exit_codes() {
	let o = eval(&["2+3"]);
	assert_eq!((o.status.code(), stdout(&o)), (Some(0), "5".into()));
	let o = eval(&["--json", "--mode", "approx", "2/3"]);
	assert_eq!(
		stdout(&o),
		r#"{"exit":0,"answer":"0.666667","full":"0.66666666666667"}"#
	);
	let o = eval(&["2+"]);
	assert_eq!(o.status.code(), Some(1));
	assert!(String::from_utf8_lossy(&o.stderr).starts_with("Error: "));
	let o = eval(&["--json", "{1,2}+{1,2,3}"]);
	assert_eq!(
		(o.status.code(), stdout(&o)),
		(Some(1), r#"{"exit":1,"error":"Error: Dimension mismatch"}"#.into())
	);
	assert_eq!(eval(&["--angle", "turns", "1"]).status.code(), Some(2));
}

#[test]
fn a_missing_engine_is_its_own_exit_code() {
	let o = Command::new(BIN)
		.args(["eval", "--json", "factor(x^2-1)"])
		.env("NSPIRE_GIAC", "/nonexistent/giac")
		.output()
		.expect("runs");
	assert_eq!(o.status.code(), Some(3), "{}", stdout(&o));
	assert!(stdout(&o).contains("giac is not installed"));
}

#[test]
fn the_time_limit_holds_when_the_engine_never_answers() {
	let dir = scratch("silent");
	// Reads forever and never answers; ends when its input closes, so it outlives nothing.
	script(&dir.join("giac"), "#!/bin/sh\nexec cat >/dev/null\n");
	let started = Instant::now();
	let o = Command::new(BIN)
		.args(["eval", "--json", "--timeout", "1", "factor(x^2-1)"])
		.env("NSPIRE_GIAC", dir.join("giac"))
		.output()
		.expect("runs");
	assert_eq!(o.status.code(), Some(4), "{}", stdout(&o));
	assert!(stdout(&o).contains("time limit of 1 s"));
	assert!(started.elapsed() < Duration::from_secs(6), "{:?}", started.elapsed());
}

#[test]
fn symbolic_answers_in_ti_form() {
	if !have_giac() {
		eprintln!("skipped: giac is not installed");
		return;
	}
	let o = eval(&["solve(x^2=2,x)"]);
	assert_eq!(stdout(&o), "x=−√(2) or x=√(2)");
	let o = eval(&["--angle", "degree", "sin(30)"]);
	assert_eq!(stdout(&o), "1/2");
	let o = eval(&["ln(-1)"]);
	assert_eq!(o.status.code(), Some(1));
}

#[test]
fn a_sum_of_thousands_of_terms_does_not_end_the_program() {
	if !have_giac() {
		return;
	}
	let o = eval(&["Σ(sin(k),k,1,3900)"]);
	assert!(o.status.code().is_some(), "{o:?}");
}

#[test]
fn the_handheld_path_is_off_until_its_owner_turns_it_on() {
	let dir = scratch("handheld");
	let run = |args: &[&str]| {
		seal(&mut Command::new(BIN), &dir)
			.args(["eval", "--json", "--handheld"])
			.args(args)
			.output()
			.expect("runs")
	};
	let o = run(&["1+1"]);
	assert_eq!(o.status.code(), Some(3), "{}", stdout(&o));
	assert!(stdout(&o).contains("`handheld = true` in"), "{}", stdout(&o));
	std::fs::create_dir_all(dir.join("nspire-compute")).expect("folder");
	std::fs::write(dir.join("nspire-compute/config.toml"), "handheld = true\n").expect("written");
	// Refused before anything looks for a calculator.
	let o = run(&["5→a"]);
	assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
	assert!(stdout(&o).contains("stores a variable"), "{}", stdout(&o));
	let o = run(&["--angle", "degree", "sin(30)"]);
	assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
}
