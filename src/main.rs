//! `nspire-compute`: TI-Nspire CX CAS answers from Nspire Desktop's engine, on this machine or on the best machine
//! of a shared-compute mesh, for scripts (`eval`) and AI agents (`mcp`).

mod eval;
mod handheld;
mod mcp;

use std::process::ExitCode;

const USAGE: &str = "nspire-compute: TI-Nspire CX CAS answers, here or on the best machine of a shared-compute mesh.
  nspire-compute eval [OPTIONS] [--] EXPR...   evaluate here and print the answer (eval --help)
  nspire-compute mcp                           MCP server on stdin/stdout with the tool calculate
Add it to an MCP client (for Claude Code: claude mcp add nspire-compute -- nspire-compute mcp).";

fn main() -> ExitCode {
	let Ok(args) = std::env::args_os()
		.skip(1)
		.map(|a| a.into_string())
		.collect::<Result<Vec<String>, _>>()
	else {
		eprintln!("nspire-compute: arguments must be UTF-8");
		return ExitCode::from(eval::USAGE);
	};
	match args.first().map(String::as_str) {
		Some("eval") if matches!(args.get(1).map(String::as_str), Some("--help" | "-h")) => {
			println!("{}", eval::HELP);
			ExitCode::SUCCESS
		}
		Some("eval") => eval::main(&args[1..]),
		Some("mcp") if args.len() == 1 => mcp::main(),
		Some("--version" | "-V") => {
			println!("nspire-compute {}", env!("CARGO_PKG_VERSION"));
			ExitCode::SUCCESS
		}
		Some("--help" | "-h") => {
			println!("{USAGE}");
			ExitCode::SUCCESS
		}
		_ => {
			eprintln!("{USAGE}");
			ExitCode::from(eval::USAGE)
		}
	}
}
