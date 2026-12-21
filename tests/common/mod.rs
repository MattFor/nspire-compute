//! What the command-line and MCP tests share: the binary, scratch folders and a stand-in for shared-compute.

#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub const BIN: &str = env!("CARGO_BIN_EXE_nspire-compute");

/// A new, empty folder for one test.
pub fn scratch(name: &str) -> PathBuf {
	static N: AtomicUsize = AtomicUsize::new(0);
	let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
		"{name}-{}-{}",
		std::process::id(),
		N.fetch_add(1, Ordering::Relaxed)
	));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).expect("scratch folder");
	dir
}

/// Write an executable script.
pub fn script(path: &Path, text: &str) {
	std::fs::write(path, text).expect("script written");
	std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("made executable");
}

/// Keep `cmd` away from this machine's calculator: the handheld switch, the `nspired` socket and the hardware lock
/// are looked up in `dir`, where none of them is.
pub fn seal<'a>(cmd: &'a mut std::process::Command, dir: &Path) -> &'a mut std::process::Command {
	cmd.env("XDG_RUNTIME_DIR", dir)
		.env("XDG_CONFIG_HOME", dir)
		.env("HOME", dir)
		.env_remove("NSPIRE_HW_LOCK")
}

/// Whether the tests can reach Giac, as nspire-cas looks for it.
pub fn have_giac() -> bool {
	std::env::var_os("PATH")
		.into_iter()
		.flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
		.chain(std::iter::once(PathBuf::from("/usr/bin")))
		.any(|d| d.join("giac").is_file())
}

/// A stand-in for `shared-compute`: it keeps the words of each call NUL-separated in `DIR/where.args` or
/// `DIR/run.args`, answers `where` with `DIR/where.json` (exit 1 when no machine there is eligible), and runs a
/// job's words here, as the real one runs several words: directly, without a shell. `DIR/run.fail` makes `run` fail
/// as the mesh does (exit 125);
/// `DIR/run.hang` makes it never answer, with its process ID in `DIR/run.pid`.
pub const FAKE_MESH: &str = r#"#!/bin/sh
printf '%s\0' "$@" > "$FAKE_DIR/$1.args"
case $1 in
where) cat "$FAKE_DIR/where.json"; grep -q '"eligible": true' "$FAKE_DIR/where.json" ;;
run)
	if [ -e "$FAKE_DIR/run.fail" ]; then
		echo 'shared-compute: job failed: lost link' >&2
		exit 125
	fi
	if [ -e "$FAKE_DIR/run.hang" ]; then
		echo $$ > "$FAKE_DIR/run.pid"
		exec sleep 60
	fi
	while [ "$1" != -- ]; do shift; done
	shift
	echo 'running on fast (score 3.0)' >&2
	exec "$@"
	;;
*) exit 2 ;;
esac
"#;

/// A mesh where `fast` takes jobs and `busy` does not, as `shared-compute where --json` lists them.
pub const WHERE: &str = r#"[
  {"node": "busy", "score": 6.0, "runner": null, "notes": ["full now"], "eligible": false},
  {"node": "fast", "score": 3.0, "runner": null, "notes": ["8.0 free cpus x 1"], "eligible": true},
  {"node": "slow", "score": 1.0, "runner": null, "notes": ["2.0 free cpus x 1"], "eligible": true}
]"#;

/// A folder holding the stand-in mesh and `nspire-compute` for its jobs; put it first on `PATH`.
pub fn fake_mesh() -> PathBuf {
	let dir = scratch("mesh");
	script(&dir.join("shared-compute"), FAKE_MESH);
	std::os::unix::fs::symlink(BIN, dir.join("nspire-compute")).expect("linked");
	std::fs::write(dir.join("where.json"), WHERE).expect("written");
	dir
}

/// The words of the stand-in's last call of `command`.
pub fn recorded(dir: &Path, command: &str) -> Option<Vec<String>> {
	let bytes = std::fs::read(dir.join(format!("{command}.args"))).ok()?;
	let text = String::from_utf8(bytes).expect("UTF-8 words");
	let mut words: Vec<String> = text.split('\0').map(str::to_owned).collect();
	words.pop();
	Some(words)
}
