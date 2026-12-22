//! `eval --handheld`: the TI-Nspire connected to this machine evaluates the expression in its own Scratchpad.
//!
//! Off by default twice: the machine's owner turns it on with `handheld = true` in the config file ([`config_file`]),
//! and the caller asks for it. Everything that can be checked without the calculator is checked first: the switch,
//! the settings, the expression ([`plan`]) and that a calculator is on USB. Then [`run`] types the expression into
//! the Scratchpad through `nspired`, under the hardware lock, and checks a screenshot after every step.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nspire_link::{Calculator, KEY_PAUSE, Key, Screenshot, keys};
use nspire_math::edit::{Editor, Elem, Kind, Row};
use nspire_math::eval::{NoEnvironment, Value};
use nspire_math::format::{CalculationMode, DisplaySettings};
use nspire_math::{BinaryOp, MathNode, PostfixOp, PrefixOp, parse, to_linear};
use nspired::{Client, Selector};

use crate::eval::{EXPRESSION, NO_ENGINE, Reply, Request, USAGE, failed};

/// Where Linux lists USB devices.
pub const USB_DEVICES: &str = "/sys/bus/usb/devices";

/// The config file key that lets this machine's calculator take calculations.
pub const SWITCH: &str = "handheld";

/// Most keys typed for one expression, `string(…)` included: about 10 s at the driver's pace.
pub const MAX_TYPED: usize = 40;

/// Built-in functions an expression may call: each returns a value, stores nothing and ends on its own. Any other
/// name could be a program or a function of the handheld's own, which may run without end, draw or wait for a key.
const ALLOWED: &[&str] = &[
	"abs", "angle", "approx", "arccos", "arcsin", "arctan", "binomcdf", "binompdf", "ceiling", "comdenom", "conj",
	"cos", "cosh", "cot", "csc", "det", "dim", "exact", "exp", "expand", "factor", "floor", "fpart", "gcd", "getdenom",
	"getnum", "imag", "int", "intdiv", "invnorm", "ipart", "isprime", "lcm", "limit", "ln", "log", "max", "mean",
	"median", "min", "mod", "ncr", "normcdf", "normpdf", "npr", "poisscdf", "poisspdf", "propfrac", "real", "remain",
	"root", "round", "sec", "sign", "sin", "sinh", "string", "tan", "tanh", "taylor", "tcollect", "texpand", "√",
];

/// Solvers: allowed only with a lower and an upper bound on the variable (`solve(x^2=2,x)|x>0 and x<9`).
const SOLVERS: &[&str] = &["csolve", "czeros", "nsolve", "solve", "zeros"];

/// Functions whose work grows with a number in their arguments, and the largest number each takes anywhere in them.
const SIZED: &[(&str, f64)] = &[
	("binomcdf", MAX_EXPONENT),
	("binompdf", MAX_EXPONENT),
	("factor", 999_999_999_999.0),
	("isprime", 999_999_999_999.0),
	("ncr", MAX_EXPONENT),
	("npr", MAX_EXPONENT),
	("poisscdf", MAX_EXPONENT),
	("poisspdf", MAX_EXPONENT),
	("taylor", 20.0),
];

/// Most exponent over a base of numbers only, and most number before `!`.
const MAX_EXPONENT: f64 = 9999.0;

/// Most exponent over a base with a name in it (`expand((x+1)^99)`).
const MAX_SYMBOLIC_EXPONENT: f64 = 99.0;

/// Most terms the powers with a name in their base may expand to, all multiplied together.
const MAX_TERMS: f64 = 2000.0;

/// Most digits of a power of numbers only.
const MAX_POWER_DIGITS: f64 = 10_000.0;

/// Most keys pressed between two screenshots.
const KEYS_A_CALL: usize = 20;
/// Widest caret and its heights, in pixels: two screens that differ in one such upright bar differ by its blink.
const CARET: (usize, std::ops::Range<usize>) = (2, 6..40);
/// The columns and rows of the Scratchpad's page, without its tabs, frame and scroll bar.
const PAGE: std::ops::Range<usize> = 2..304;
const PAGE_ROWS: std::ops::Range<usize> = 28..239;
/// The columns of the tabs and the title over the page, left of the battery, which changes by itself.
const TITLE: std::ops::Range<usize> = 0..240;
/// How many columns beside the caret tell what it stands at: text ends or starts within three columns of it. Farther
/// off, the mouse pointer may stand.
const BESIDE_CARET: usize = 12;
/// How far the entry's own text may reach above an empty line's caret, and below a caret in an exponent, in rows.
const ENTRY_MARGIN: usize = 24;
/// How far an entry may scroll a full page, in rows.
const MAX_SCROLL: usize = 60;
/// Most pixels off the entry line that may differ from what must be there: the mouse pointer has about 60 and counts
/// twice after a scroll. A dialog of the handheld has over 2000.
const POINTER: usize = 200;
/// Least share of the screen that changes when the Scratchpad opens over the home screen.
const APP_OPENED: f64 = 0.2;
/// How long another program may hold the hardware lock before a call gives up.
const LOCK_WAIT: Duration = Duration::from_secs(5);
const LOCK_POLL: Duration = Duration::from_millis(100);
/// How long one request may wait on a calculator that says nothing.
const SILENCE: Duration = Duration::from_secs(12);
/// Time for the one Esc and screenshot of a stop, also past the deadline.
const ESC_TIME: Duration = Duration::from_secs(2);
/// One key through `nspired`, its pause included.
const KEY_TIME: Duration = KEY_PAUSE.saturating_add(Duration::from_millis(50));
/// One screenshot through `nspired`.
const SHOT_TIME: Duration = Duration::from_millis(500);

/// The config file: `$XDG_CONFIG_HOME/nspire-compute/config.toml`, else `~/.config/…`. A mesh job gets only `HOME`,
/// `LANG`, `TERM` and `PATH` from shared-compute, so an environment variable would never reach it.
pub fn config_file() -> Option<PathBuf> {
	let dir = std::env::var_os("XDG_CONFIG_HOME")
		.map(PathBuf::from)
		.filter(|d| d.is_absolute())
		.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
	Some(dir.join("nspire-compute").join("config.toml"))
}

/// Whether `file` has the line `handheld = true`.
pub fn switched_on(file: &Path) -> bool {
	std::fs::read_to_string(file).is_ok_and(|text| {
		text.lines().any(|line| {
			let line = line.split('#').next().unwrap_or_default();
			line.split_once('=')
				.is_some_and(|(k, v)| k.trim() == SWITCH && v.trim() == "true")
		})
	})
}

/// Whether a TI-Nspire is on USB under `root`, read from sysfs: nothing reaches the calculator.
pub fn present(root: &Path) -> bool {
	let Ok(dirs) = std::fs::read_dir(root) else {
		return false;
	};
	dirs.flatten().any(|d| {
		let read = |name: &str| std::fs::read_to_string(d.path().join(name)).unwrap_or_default();
		read("idVendor").trim() == "0451" && is_nspire(read("idProduct").trim())
	})
}

/// TI's product IDs `e010` to `e03f`: every TI-Nspire, as nspire-driver's udev rule matches them.
fn is_nspire(product: &str) -> bool {
	let b = product.as_bytes();
	b.len() == 4 && b.starts_with(b"e0") && (b'1'..=b'3').contains(&b[2]) && b[3].is_ascii_hexdigit()
}

/// One step of typing on the handheld: a character, or Right, which leaves the template field the caret is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stroke {
	/// The key of a character (`−` is the negative key).
	Char(char),
	/// The right arrow.
	Right,
}

/// What to type for `expr` under `settings`: `string(EXPR)`, with `exact()` or `approx()` inside for those modes.
/// Refused, with the reason, when the expression could run without end, store, run a program, draw, wait for a key
/// or need a setting changed, or when the keypad cannot type it.
pub fn plan(expr: &str, settings: &DisplaySettings) -> Result<Vec<Stroke>, String> {
	let defaults = DisplaySettings::default();
	if settings.angle != defaults.angle || settings.digits != defaults.digits {
		return Err(
			"the handheld answers in its own angle and digit settings, which nspire-compute never changes; \
		            leave out --angle and --digits"
				.into(),
		);
	}
	let node = parse(expr).map_err(|e| format!("Error: {}", e.message))?;
	allowed(&node)?;
	if terms(&node) > MAX_TERMS {
		return Err(format!(
			"its powers of names could expand to over {MAX_TERMS} terms and run for minutes"
		));
	}
	let inner = match settings.calculation {
		CalculationMode::Exact => MathNode::call("exact", vec![node]),
		CalculationMode::Approximate => MathNode::call("approx", vec![node]),
		_ => node,
	};
	let whole = MathNode::call("string", vec![inner]);
	let mut out = Vec::new();
	strokes(Editor::from_node(&whole).row(), &mut out)?;
	// The keys must give the expression back under TI's typing rules, as Nspire Desktop's editor models them.
	if replay(&out).as_ref().map(to_linear) != Some(to_linear(&whole)) {
		return Err("the handheld path cannot type this expression the way it is meant; use the engine".into());
	}
	if out.len() > MAX_TYPED {
		return Err(format!(
			"the expression takes {} keys on the handheld; the most is {MAX_TYPED}",
			out.len()
		));
	}
	Ok(out)
}

/// Why `n` must not run on the handheld, if it must not.
fn allowed(n: &MathNode) -> Result<(), String> {
	match n {
		MathNode::Number(_)
		| MathNode::Symbol(_)
		| MathNode::Constant(_)
		| MathNode::Str(_)
		| MathNode::Unit(_)
		| MathNode::Void
		| MathNode::Missing
		| MathNode::Dms { .. } => Ok(()),
		MathNode::List(items) => items.iter().try_for_each(allowed),
		MathNode::Matrix(rows) => rows.iter().flatten().try_for_each(allowed),
		MathNode::Index { base, indices } => {
			allowed(base)?;
			indices.iter().try_for_each(allowed)
		}
		MathNode::Call { name, args } => {
			let lower = name.to_lowercase();
			if SOLVERS.contains(&lower.as_str()) {
				return Err(format!(
					"{name}() could run without end; bound its variable on both sides, as in \
					 solve(x^2=2,x)|x>0 and x<9"
				));
			}
			if !ALLOWED.contains(&lower.as_str()) {
				return Err(format!(
					"{name}() is not a built-in function the handheld path allows: it could run a program, wait for \
					 a key, draw or change a setting"
				));
			}
			args.iter().try_for_each(allowed)?;
			match SIZED.iter().find(|(n, _)| *n == lower) {
				Some(&(_, most)) if args.iter().any(|a| largest(a) > most) => {
					Err(format!("{name}() of a number over {most} could run for minutes"))
				}
				_ => Ok(()),
			}
		}
		MathNode::Prefix { op, arg } => match op {
			PrefixOp::Indirection => Err("# reads a name from text, which could name a program".into()),
			_ => allowed(arg),
		},
		MathNode::Postfix { op, arg } => {
			allowed(arg)?;
			let small = !has_symbol(arg) && value(arg).is_some_and(|v| v.abs() <= MAX_EXPONENT);
			if *op == PostfixOp::Factorial && !small {
				return Err("! is allowed only after a number of at most 9999".into());
			}
			Ok(())
		}
		MathNode::Binary { op, lhs, rhs } => match op {
			BinaryOp::Store | BinaryOp::Assign => Err("the expression stores a variable".into()),
			BinaryOp::With => {
				// The bounds first: telling a bound from a substitution evaluates them.
				allowed(rhs)?;
				let (true, MathNode::Call { args, .. }) = (bounded_solver(lhs, rhs), lhs.as_ref()) else {
					return Err("| is allowed only to bound a solver's variable on both sides, as in \
					            solve(x^2=2,x)|x>0 and x<9"
						.into());
				};
				args.iter().try_for_each(allowed)
			}
			BinaryOp::Pow | BinaryOp::DotPow => {
				allowed(lhs)?;
				allowed(rhs)?;
				power(lhs, rhs)
			}
			_ => {
				allowed(lhs)?;
				allowed(rhs)
			}
		},
		MathNode::Define { .. } => Err("Define stores a function or program".into()),
		MathNode::Block { .. } => Err("the expression holds a function or program body".into()),
		MathNode::Command { name, .. } => Err(format!(
			"{name} is a command: it could store, draw, wait or change a setting"
		)),
		MathNode::Statements(_) => Err("give one expression; joined statements could store a variable".into()),
	}
}

/// Why `base ^ exponent` could run for minutes, if it could. An exponent with a name in it stays symbolic.
fn power(base: &MathNode, exponent: &MathNode) -> Result<(), String> {
	const LONG: &str = "this power could run for minutes";
	if has_power(exponent) {
		return Err(format!("{LONG}: an exponent holds a power or !"));
	}
	// A name can cancel (x-x+10^9), so with a name in the exponent every number in it counts.
	let e = if has_symbol(exponent) {
		largest(exponent)
	} else {
		value(exponent)
			.ok_or_else(|| format!("{LONG}: its exponent has no plain value"))?
			.abs()
	};
	if has_symbol(base) {
		return if e <= MAX_SYMBOLIC_EXPONENT {
			Ok(())
		} else {
			Err(format!("{LONG}: an exponent over 99 on a name"))
		};
	}
	let b = value(base).ok_or_else(|| format!("{LONG}: its base has no plain value"))?;
	// Digits of the result, in the numerator or the denominator.
	let digits = if b == 0.0 { 0.0 } else { e * b.abs().log10().abs() };
	if !b.is_finite() || e > MAX_EXPONENT || digits > MAX_POWER_DIGITS {
		return Err(format!("{LONG}: an exponent over 9999, or a result over 10000 digits"));
	}
	Ok(())
}

/// The largest size of a part of `n` with no name in it, infinite when such a part has no value here. A name can
/// cancel (`x-x+10^40`), so every such part counts, not only the whole.
fn largest(n: &MathNode) -> f64 {
	let mut most = 0.0_f64;
	visit(n, &mut |m| {
		if !has_symbol(m) {
			most = most.max(value(m).map_or(f64::INFINITY, f64::abs));
		}
	});
	most
}

/// About how many terms the powers with a name in their base expand to, multiplied together. A base of `k` parts
/// (names and numbers) to the `e` has at most C(e+k-1, k-1) terms.
fn terms(n: &MathNode) -> f64 {
	let mut product = 1.0_f64;
	visit(n, &mut |m| {
		if let MathNode::Binary {
			op: BinaryOp::Pow | BinaryOp::DotPow,
			lhs,
			rhs,
		} = m
			&& has_symbol(lhs)
		{
			let mut parts = 0_u32;
			visit(lhs, &mut |p| {
				parts += u32::from(matches!(p, MathNode::Symbol(_) | MathNode::Number(_)));
			});
			let e = largest(rhs);
			product *= (1..parts).fold(1.0, |c, i| c * (e + f64::from(i)) / f64::from(i));
		}
	});
	product
}

/// Whether `n` has a name in it: a variable of the handheld, whose value nobody here knows.
fn has_symbol(n: &MathNode) -> bool {
	let mut found = false;
	visit(n, &mut |m| found |= matches!(m, MathNode::Symbol(_)));
	found
}

/// The value of `n`, which has no name in it, from Nspire Desktop's evaluator. That evaluator caps its own work
/// (powers, `!`, `nCr`) and gives no value past its caps: the callers take that as too large. Approximate, so `π` and
/// `√(2)` have one.
fn value(n: &MathNode) -> Option<f64> {
	let approx = DisplaySettings {
		calculation: CalculationMode::Approximate,
		..DisplaySettings::default()
	};
	match nspire_math::eval::evaluate(n, &NoEnvironment, &approx) {
		Ok(Value::Number(v)) => Some(v.to_f64()).filter(|v| !v.is_nan()),
		_ => None,
	}
}

fn has_power(n: &MathNode) -> bool {
	let mut found = false;
	visit(n, &mut |m| {
		found |= matches!(
			m,
			MathNode::Binary {
				op: BinaryOp::Pow | BinaryOp::DotPow,
				..
			} | MathNode::Postfix {
				op: PostfixOp::Factorial,
				..
			}
		);
	});
	found
}

/// Whether `lhs | rhs` is exactly a solver call on a variable and `rhs` its two bounds: `var>a and var<b`, where `a`
/// and `b` are plain numbers (either order, `≥` and `≤` too, the variable on either side).
fn bounded_solver(lhs: &MathNode, rhs: &MathNode) -> bool {
	let MathNode::Call { name, args } = lhs else {
		return false;
	};
	let Some(MathNode::Symbol(var)) = args.get(1) else {
		return false;
	};
	let MathNode::Binary {
		op: BinaryOp::And,
		lhs: first,
		rhs: second,
	} = rhs
	else {
		return false;
	};
	// Some(true): a lower bound; Some(false): an upper bound.
	let side = |n: &MathNode| {
		let MathNode::Binary { op, lhs, rhs } = n else {
			return None;
		};
		let is_var = |n: &MathNode| matches!(n, MathNode::Symbol(s) if s == var);
		let plain = |n: &MathNode| !has_symbol(n) && value(n).is_some_and(f64::is_finite);
		let low = match op {
			BinaryOp::Gt | BinaryOp::Ge => true,
			BinaryOp::Lt | BinaryOp::Le => false,
			_ => return None,
		};
		if is_var(lhs) && plain(rhs) {
			Some(low)
		} else if is_var(rhs) && plain(lhs) {
			Some(!low)
		} else {
			None
		}
	};
	SOLVERS.contains(&name.to_lowercase().as_str())
		&& matches!((side(first), side(second)), (Some(a), Some(b)) if a != b)
}

/// Call `f` on `n` and every node below it.
fn visit(n: &MathNode, f: &mut dyn FnMut(&MathNode)) {
	f(n);
	match n {
		MathNode::List(items) | MathNode::Statements(items) => items.iter().for_each(|m| visit(m, f)),
		MathNode::Matrix(rows) => rows.iter().flatten().for_each(|m| visit(m, f)),
		MathNode::Call { args, .. } | MathNode::Command { args, .. } => args.iter().for_each(|m| visit(m, f)),
		MathNode::Index { base, indices } => {
			visit(base, f);
			indices.iter().for_each(|m| visit(m, f));
		}
		MathNode::Prefix { arg, .. } | MathNode::Postfix { arg, .. } => visit(arg, f),
		MathNode::Binary { lhs, rhs, .. } => {
			visit(lhs, f);
			visit(rhs, f);
		}
		MathNode::Define { target, body, .. } => {
			visit(target, f);
			visit(body, f);
		}
		_ => {}
	}
}

/// The strokes that type `row`. `^` opens an exponent, which Right leaves. `/` stays on the line, so a fraction beside
/// other elements goes in brackets, and so does each part of it that is not one character.
fn strokes(row: &Row, out: &mut Vec<Stroke>) -> Result<(), String> {
	let chars = |s: &str, out: &mut Vec<Stroke>| out.extend(s.chars().map(Stroke::Char));
	let bracketed = |row: &Row, out: &mut Vec<Stroke>| {
		out.push(Stroke::Char('('));
		strokes(row, out)?;
		out.push(Stroke::Char(')'));
		Ok::<(), String>(())
	};
	for e in row {
		let Elem::Tpl(t) = e else {
			if let Elem::Char(c) = e {
				out.push(Stroke::Char(*c));
			}
			continue;
		};
		match (&t.kind, t.slots.as_slice()) {
			(Kind::Paren { .. }, [inner]) => bracketed(inner, out)?,
			(Kind::Power, [exponent]) => {
				out.push(Stroke::Char('^'));
				strokes(exponent, out)?;
				out.push(Stroke::Right);
			}
			(Kind::Fraction, [_, _]) if row.len() > 1 => bracketed(&vec![e.clone()], out)?,
			(Kind::Fraction, [num, den]) => {
				for (i, part) in [num, den].into_iter().enumerate() {
					if i > 0 {
						out.push(Stroke::Char('/'));
					}
					if matches!(part.as_slice(), [Elem::Char(_)]) {
						strokes(part, out)?;
					} else {
						bracketed(part, out)?;
					}
				}
			}
			(Kind::Call(name), args) => {
				chars(name, out);
				out.push(Stroke::Char('('));
				for (i, a) in args.iter().enumerate() {
					if i > 0 {
						out.push(Stroke::Char(','));
					}
					strokes(a, out)?;
				}
				out.push(Stroke::Char(')'));
			}
			_ => {
				return Err("the expression holds a matrix, angle or subscript template the keypad cannot type".into());
			}
		}
	}
	Ok(())
}

/// What `strokes` give in Nspire Desktop's model of TI's entry line, with `/` flat as on the handheld.
fn replay(strokes: &[Stroke]) -> Option<MathNode> {
	let mut ed = Editor::new();
	for s in strokes {
		match s {
			Stroke::Char('/') => ed.insert(vec![Elem::Char('/')]),
			Stroke::Char(c) => ed.type_char(*c),
			Stroke::Right => {
				ed.right(false);
			}
		}
	}
	ed.node().ok().flatten()
}

/// Evaluate `req` on the calculator connected here (`root` lists the USB devices): the answer as an image of the
/// handheld's answer row, or why there is none.
pub fn evaluate(req: &Request, root: &Path) -> Reply {
	let config = config_file();
	if !config.as_deref().is_some_and(switched_on) {
		let at = config.map_or_else(
			|| "~/.config/nspire-compute/config.toml".into(),
			|p| p.display().to_string(),
		);
		return failed(
			NO_ENGINE,
			format!("the handheld path is off on this machine; its owner turns it on with `{SWITCH} = true` in {at}"),
		);
	}
	evaluate_on(req, root, attach)
}

/// [`evaluate`] once the switch is on: `open` reaches the calculator by a deadline, after every check that needs no
/// calculator has passed.
fn evaluate_on(req: &Request, root: &Path, open: impl FnOnce(Instant) -> Result<Box<dyn Handheld>, String>) -> Reply {
	let typed = match plan(&req.expr, &req.settings).and_then(|s| keys_for(&s)) {
		Ok(k) => k,
		Err(why) => return failed(EXPRESSION, why),
	};
	let need = needed(typed.len());
	if need > req.limit {
		return failed(
			USAGE,
			format!(
				"the handheld needs up to {} s for this expression; give a time limit of at least that",
				need.as_secs()
			),
		);
	}
	if !present(root) {
		return failed(NO_ENGINE, "no TI-Nspire is connected to this machine".into());
	}
	let deadline = Instant::now() + req.limit;
	let mut handheld = match open(deadline) {
		Ok(h) => h,
		Err(why) => return failed(NO_ENGINE, why),
	};
	let mut opened = None;
	let outcome = run(handheld.as_mut(), &typed, &PACE, deadline, &mut opened);
	drop(handheld);
	// Every run keeps the Scratchpad as A opened it, as step 2 judged it.
	if let Some(png) = opened.and_then(|s| s.to_png().ok()) {
		keep("scratchpad", &png);
	}
	match outcome {
		Ok(done) => {
			let (image, path) = keep("answer", &done.png);
			Reply {
				image,
				note: done.late.map(|s| stopped(&s).1),
				path,
				..Reply::default()
			}
		}
		Err(stop) => {
			let (image, why) = stopped(&stop);
			Reply {
				image,
				..failed(NO_ENGINE, why)
			}
		}
	}
}

/// How long the whole sequence may take for `typed` keys at the driver's pace: every key, the screenshots between
/// them and the wait for the answer.
fn needed(typed: usize) -> Duration {
	let keys = typed + 3;
	let shots = 2 * typed.div_ceil(KEYS_A_CALL) + 9;
	KEY_TIME * keys as u32 + SHOT_TIME * shots as u32 + PACE.answer
}

/// The keys for `strokes`.
fn keys_for(strokes: &[Stroke]) -> Result<Vec<Key>, String> {
	strokes
		.iter()
		.map(|s| match s {
			Stroke::Right => Ok(keys::RIGHT),
			Stroke::Char('−') => Ok(keys::NEG),
			Stroke::Char(c) => keys::for_char(*c).ok_or_else(|| format!("the keypad has no key for {c:?}")),
		})
		.collect()
}

/// The hardware lock every tool of the driver takes: `$NSPIRE_HW_LOCK`, else `nspire-hw.lock` in the runtime folder.
fn lock_path() -> PathBuf {
	std::env::var_os("NSPIRE_HW_LOCK").map_or_else(
		|| {
			nspired::runtime_dir()
				.unwrap_or_else(std::env::temp_dir)
				.join("nspire-hw.lock")
		},
		PathBuf::from,
	)
}

/// The lock at `path`, as `flock` takes it, waiting at most `wait`. Released when the file closes.
fn take_lock(path: &Path, wait: Duration) -> Result<File, String> {
	let file = File::options()
		.create(true)
		.truncate(false)
		.write(true)
		.open(path)
		.map_err(|e| e.to_string())?;
	let end = Instant::now() + wait;
	loop {
		match file.try_lock() {
			Ok(()) => return Ok(file),
			Err(TryLockError::WouldBlock) if Instant::now() < end => std::thread::sleep(LOCK_POLL),
			Err(TryLockError::WouldBlock) => return Err(format!("still held after {} s", wait.as_secs())),
			Err(TryLockError::Error(e)) => return Err(e.to_string()),
		}
	}
}

/// The calculator under the hardware lock, through `nspired` only: never USB directly, where another program could
/// hold it. Requests stop at `deadline` (with time for one Esc) or after [`SILENCE`].
fn attach(deadline: Instant) -> Result<Box<dyn Handheld>, String> {
	let path = lock_path();
	let lock = take_lock(&path, LOCK_WAIT)
		.map_err(|e| format!("another program is using the calculator ({}: {e})", path.display()))?;
	let socket = nspired::socket_path().ok_or("nspired is not running here; the handheld path uses only nspired")?;
	let client = Client::open(&socket, &Selector::Any).map_err(|e| format!("nspired: {e}"))?;
	Ok(Box::new(Bounded::new(client, deadline, Some(lock))))
}

/// A calculator whose requests stop at a deadline or after [`SILENCE`], holding the hardware lock (if any) until it
/// is dropped. [`Handheld::grace`] opens a short window past the deadline, for the Esc of a stop.
struct Bounded<C> {
	calc: C,
	end: Arc<Mutex<Instant>>,
	_lock: Option<File>,
}

impl<C: Calculator> Bounded<C> {
	fn new(mut calc: C, deadline: Instant, lock: Option<File>) -> Bounded<C> {
		let end = Arc::new(Mutex::new(deadline));
		let at = Arc::clone(&end);
		calc.set_cancel(Some(Arc::new(move |quiet| {
			quiet >= SILENCE || Instant::now() >= *at.lock().unwrap_or_else(PoisonError::into_inner)
		})));
		Bounded { calc, end, _lock: lock }
	}
}

/// `png` as base64 for `--json`, and where it was saved on this machine.
fn keep(what: &str, png: &[u8]) -> (Option<String>, Option<String>) {
	let dir = nspired::runtime_dir()
		.unwrap_or_else(std::env::temp_dir)
		.join("nspire-compute");
	let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
	let path = dir.join(format!("{what}-{secs}-{}.png", std::process::id()));
	let saved = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, png));
	(Some(base64(png)), saved.ok().map(|()| path.display().to_string()))
}

/// The screenshot of `stop` as base64, and its reason naming where the screenshot was saved.
fn stopped(stop: &Stop) -> (Option<String>, String) {
	match &stop.png {
		Some(png) => {
			let (image, path) = keep("stop", png);
			let at = path.map_or_else(String::new, |p| format!(" (screenshot: {p})"));
			(image, format!("the handheld stopped at {}{at}", stop.why))
		}
		None => (None, format!("the handheld stopped at {}", stop.why)),
	}
}

/// Standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
	const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
	let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
	for chunk in bytes.chunks(3) {
		let byte = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
		let n = (byte(0) << 16) | (byte(1) << 8) | byte(2);
		for i in 0..4 {
			out.push(if i <= chunk.len() {
				char::from(TABLE[(n >> (18 - 6 * i)) as usize & 63])
			} else {
				'='
			});
		}
	}
	out
}

/// What the sequence uses of a calculator: its keys and its screen.
pub trait Handheld {
	/// Press one key, at the driver's pace.
	fn key(&mut self, key: Key) -> Result<(), String>;
	/// Capture the screen.
	fn shot(&mut self) -> Result<Screenshot, String>;
	/// Let the next requests through for a short time, also past the deadline: the Esc and screenshot of a stop.
	fn grace(&mut self) {}
}

impl<C: Calculator> Handheld for Bounded<C> {
	fn key(&mut self, key: Key) -> Result<(), String> {
		self.calc.send_key(key).map_err(|e| e.to_string())
	}

	fn shot(&mut self) -> Result<Screenshot, String> {
		self.calc.screenshot().map_err(|e| e.to_string())
	}

	fn grace(&mut self) {
		*self.end.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now() + ESC_TIME;
	}
}

/// How the sequence waits for the screen.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
	/// Time between two looks at a screen that is still changing.
	pub poll: Duration,
	/// Most time a key's effect may take to show and hold still.
	pub settle: Duration,
	/// Most time the answer may take after Enter.
	pub answer: Duration,
}

/// The pace on a real handheld.
pub const PACE: Pace = Pace {
	poll: Duration::from_millis(250),
	settle: Duration::from_secs(3),
	answer: Duration::from_secs(10),
};

/// A finished sequence: the answer rows as a PNG, and what was wrong once the answer had come, if anything.
pub struct Done {
	/// The rows that changed when Enter was pressed: the entry and its answer.
	pub png: Vec<u8>,
	/// The stop after the answer: Home did not show the home screen.
	pub late: Option<Stop>,
}

/// Why the sequence stopped: the step and the reason, and the screen after its one Esc.
pub struct Stop {
	/// The step and what was wrong.
	pub why: String,
	/// The last screenshot, as PNG.
	pub png: Option<Vec<u8>>,
}

/// Type `typed` into the Scratchpad and press Enter, checking a screenshot after every step. Step 1 must find the
/// home screen; any later surprise ends the sequence with one Esc and one screenshot ([`halt`]). The keys are A
/// (Scratchpad Calculate), `typed` at most [`KEYS_A_CALL`] between two screenshots, Enter, then Home. `opened` gets
/// the Scratchpad as A opened it.
pub fn run(
	h: &mut dyn Handheld,
	typed: &[Key],
	pace: &Pace,
	deadline: Instant,
	opened: &mut Option<Screenshot>,
) -> Result<Done, Stop> {
	let start = h.shot().map_err(|e| Stop {
		why: format!("step 1, the first screenshot: {e}"),
		png: None,
	})?;
	if !is_home(&start) {
		// Nothing of ours is open: no key, not even Esc, which could act on the owner's own dialog.
		return Err(Stop {
			why: "step 1: the handheld does not show the home screen with no dialog; no key was pressed".into(),
			png: start.to_png().ok(),
		});
	}
	let app = press(h, &[keys::A], &start, pace, pace.settle, "step 2, A")?;
	*opened = Some(app.clone());
	if is_home(&app) || share_changed(&start, &app) < APP_OPENED {
		return Err(halt(h, "step 2: A did not open the Scratchpad"));
	}
	let entry = match entry_empty(h, &app, pace) {
		Ok(caret) => caret,
		Err(why) => return Err(halt(h, &format!("step 2: {why}; nothing was typed"))),
	};
	let mut last = app.clone();
	let mut rest = typed;
	while !rest.is_empty() {
		// An empty exponent box shows no caret, so `^` goes with the key after it.
		let most = rest.len().min(KEYS_A_CALL);
		let (chunk, later) = rest.split_at(most - usize::from(most > 1 && rest[most - 1] == keys::POWER));
		rest = later;
		let now = press(h, chunk, &last, pace, pace.settle, "step 3, typing")?;
		if let Err(why) = find_caret(h, &now, pace).and_then(|caret| still_typing(&app, &entry, &now, &caret)) {
			return Err(halt(h, &format!("step 3: {why}")));
		}
		last = now;
	}
	if Instant::now() + pace.answer > deadline {
		return Err(halt(
			h,
			"step 4: too little of the time limit is left to wait for the answer; nothing was entered",
		));
	}
	let shown = press(h, &[keys::ENTER], &last, pace, pace.answer, "step 4, the answer")?;
	let Some((top, bottom)) = rows_changed(&last, &shown) else {
		return Err(halt(h, "step 4: Enter changed nothing"));
	};
	// The answer stays a picture: reading it as text needs a glyph table made from real shots of every glyph, worth it
	// once agents call the handheld often enough that reading images holds them up.
	let Ok(png) = crop(&shown, top, bottom).to_png() else {
		return Err(halt(h, "step 4: the answer rows could not be encoded"));
	};
	let late = match press(h, &[keys::HOME], &shown, pace, pace.settle, "step 5, Home") {
		// Not compared with the start: after the Scratchpad the handheld selects Calculate.
		Ok(end) if is_home(&end) => None,
		Ok(_) => Some(halt(h, "step 5: Home did not show the home screen")),
		Err(stop) => Some(stop),
	};
	Ok(Done { png, late })
}

/// Press `keys`, then wait at most `within` for the screen to differ from `before` and hold still.
fn press(
	h: &mut dyn Handheld,
	keys: &[Key],
	before: &Screenshot,
	pace: &Pace,
	within: Duration,
	step: &str,
) -> Result<Screenshot, Stop> {
	for &k in keys {
		if let Err(e) = h.key(k) {
			return Err(halt(h, &format!("{step}: {e}")));
		}
	}
	match settle(h, before, pace, within) {
		Ok(Some(now)) => Ok(now),
		Ok(None) => Err(halt(
			h,
			&format!(
				"{step}: the screen did not change and hold still within {} s",
				within.as_secs()
			),
		)),
		Err(e) => Err(halt(h, &format!("{step}: {e}"))),
	}
}

/// Where the caret of `shown` stands, found by its blink. With a history row selected, or a dialog in front, the entry
/// line has none.
fn find_caret(h: &mut dyn Handheld, shown: &Screenshot, pace: &Pace) -> Result<Area, String> {
	let end = Instant::now() + pace.settle;
	loop {
		if let Some(c) = caret(shown, &h.shot()?) {
			return Ok(c);
		}
		if Instant::now() >= end {
			return Err(format!(
				"no caret blinked on the entry line within {} s",
				pace.settle.as_secs()
			));
		}
		std::thread::sleep(pace.poll);
	}
}

/// Whether the columns `beside` hold text in the rows of `caret`.
fn text_beside(s: &Screenshot, caret: &Area, mut beside: std::ops::Range<usize>) -> bool {
	beside.any(|x| (caret.top..=caret.bottom).any(|y| !near(pixel(s, x, y), WHITE)))
}

/// The caret on the entry line of the Scratchpad `app`, when that line is empty: no text before it or behind it.
fn entry_empty(h: &mut dyn Handheld, app: &Screenshot, pace: &Pace) -> Result<Area, String> {
	let caret = find_caret(h, app, pace)?;
	if text_beside(app, &caret, PAGE.start..caret.left)
		|| text_beside(app, &caret, caret.right + 1..caret.right + BESIDE_CARET)
	{
		return Err("the entry line is not empty: clear it on the handheld".into());
	}
	Ok(caret)
}

/// What must hold before the next key: the Scratchpad is in front, with no dialog, and `caret` stands behind the typed
/// text. The entry line is the last line of the page. So `now` shows what `app` showed above its empty line (`entry`),
/// moved up as far as the entry pushed it, and nothing below the entry. The mouse pointer may stand anywhere.
fn still_typing(app: &Screenshot, entry: &Area, now: &Screenshot, caret: &Area) -> Result<(), String> {
	if !text_beside(now, caret, caret.left.saturating_sub(BESIDE_CARET)..caret.left) {
		return Err("the caret does not stand behind the typed text".into());
	}
	let below = caret.bottom + ENTRY_MARGIN;
	let differ = |columns: std::ops::Range<usize>, rows: std::ops::Range<usize>, want: &dyn Fn(usize, usize) -> Rgb| {
		rows.flat_map(|y| columns.clone().map(move |x| (x, y)))
			.filter(|&(x, y)| !near(pixel(now, x, y), want(x, y)))
			.count()
	};
	let fixed =
		differ(TITLE, 0..PAGE_ROWS.start, &|x, y| pixel(app, x, y)) + differ(PAGE, below..PAGE_ROWS.end, &|_, _| WHITE);
	// Only an entry at the end of the page pushes it.
	let most = if below + ENTRY_MARGIN < PAGE_ROWS.end {
		0
	} else {
		MAX_SCROLL
	};
	let history = entry.top.saturating_sub(ENTRY_MARGIN);
	let moved = |up| {
		differ(PAGE, PAGE_ROWS.start..history.saturating_sub(up), &|x, y| {
			pixel(app, x, y + up)
		})
	};
	if fixed <= POINTER && (0..=most).any(|up| fixed + moved(up) <= POINTER) {
		Ok(())
	} else {
		Err("the screen shows more than the Scratchpad and the typed text".into())
	}
}

/// The standing rule after a surprise: one Esc, one screenshot, no further key.
fn halt(h: &mut dyn Handheld, why: &str) -> Stop {
	h.grace();
	let esc = h.key(keys::ESC);
	let png = h.shot().ok().and_then(|s| s.to_png().ok());
	let why = match esc {
		Ok(()) => format!("{why}; Esc was pressed once"),
		Err(e) => format!("{why}; Esc failed: {e}"),
	};
	Stop { why, png }
}

/// The screen once it differs from `before` and two looks in a row agree, or `None` after `within`. A blink of the
/// caret is no difference.
fn settle(
	h: &mut dyn Handheld,
	before: &Screenshot,
	pace: &Pace,
	within: Duration,
) -> Result<Option<Screenshot>, String> {
	let end = Instant::now() + within;
	let mut last: Option<Screenshot> = None;
	loop {
		let now = h.shot()?;
		if !same(&now, before) && last.as_ref().is_some_and(|l| same(l, &now)) {
			return Ok(Some(now));
		}
		if Instant::now() >= end {
			return Ok(None);
		}
		last = Some(now);
		std::thread::sleep(pace.poll);
	}
}

type Rgb = (u8, u8, u8);

const WHITE: Rgb = (255, 255, 255);

/// The seven app tiles of a CX II home screen on OS 6.4, as a capture of the real handheld shows them: 34 px squares
/// at x = 23 + 40 i, y = 171, in these colours.
const TILES: [Rgb; 7] = [
	(132, 134, 156),
	(99, 178, 231),
	(41, 97, 181),
	(0, 166, 156),
	(198, 77, 156),
	(255, 170, 66),
	(148, 203, 33),
];

/// Whether `s` is the home screen with no dialog: every app tile in place, and the gap between the two menu columns
/// (x = 160; the selection bars end at 152 and start at 167) dark from top to bottom, where a dialog would cover it.
pub fn is_home(s: &Screenshot) -> bool {
	(s.width, s.height) == (320, 240)
		&& TILES.iter().enumerate().all(|(i, &c)| {
			let x = 23 + 40 * i;
			[(4, 4), (29, 4), (4, 29), (29, 29)]
				.iter()
				.all(|&(dx, dy)| near(pixel(s, x + dx, 171 + dy), c))
		})
		&& [60, 100, 140].iter().all(|&y| near(pixel(s, 160, y), (0, 0, 0)))
}

fn pixel(s: &Screenshot, x: usize, y: usize) -> Rgb {
	let i = 3 * (y * usize::from(s.width) + x);
	match s.rgb.get(i..i + 3) {
		Some(&[r, g, b]) => (r, g, b),
		_ => (0, 0, 0),
	}
}

fn near(a: Rgb, b: Rgb) -> bool {
	a.0.abs_diff(b.0) <= 24 && a.1.abs_diff(b.1) <= 24 && a.2.abs_diff(b.2) <= 24
}

/// A rectangle of the screen, its last column and row inside it.
struct Area {
	left: usize,
	right: usize,
	top: usize,
	bottom: usize,
}

/// The smallest rectangle that holds every difference between `a` and `b`; the whole screen when their sizes differ.
fn changed(a: &Screenshot, b: &Screenshot) -> Option<Area> {
	let width = usize::from(b.width);
	if (a.width, a.height) != (b.width, b.height) {
		return Some(Area {
			left: 0,
			right: width.saturating_sub(1),
			top: 0,
			bottom: usize::from(b.height).saturating_sub(1),
		});
	}
	let differ = a.rgb.chunks(3).zip(b.rgb.chunks(3)).enumerate();
	differ
		.filter(|(_, (x, y))| x != y)
		.map(|(i, _)| (i % width, i / width))
		.fold(None, |area: Option<Area>, (x, y)| {
			Some(area.map_or(
				Area {
					left: x,
					right: x,
					top: y,
					bottom: y,
				},
				|a| Area {
					left: a.left.min(x),
					right: a.right.max(x),
					top: a.top,
					bottom: y,
				},
			))
		})
}

/// The first and last row that differ between `a` and `b`; every row when their sizes differ.
fn rows_changed(a: &Screenshot, b: &Screenshot) -> Option<(usize, usize)> {
	changed(a, b).map(|c| (c.top, c.bottom))
}

/// The caret, when its blink is all that differs between `a` and `b`.
fn caret(a: &Screenshot, b: &Screenshot) -> Option<Area> {
	changed(a, b).filter(|c| c.right - c.left < CARET.0 && CARET.1.contains(&(c.bottom - c.top + 1)))
}

/// Whether `a` and `b` show the same, but for a blink of the caret.
fn same(a: &Screenshot, b: &Screenshot) -> bool {
	a == b || caret(a, b).is_some()
}

/// The share of pixels that differ between `a` and `b` (1 when their sizes differ).
fn share_changed(a: &Screenshot, b: &Screenshot) -> f64 {
	if a.rgb.len() != b.rgb.len() || a.rgb.is_empty() {
		return 1.0;
	}
	let differ = a.rgb.chunks(3).zip(b.rgb.chunks(3)).filter(|(x, y)| x != y).count();
	differ as f64 / (a.rgb.len() / 3) as f64
}

/// Rows `top` to `bottom` of `s`, with two rows of margin.
fn crop(s: &Screenshot, top: usize, bottom: usize) -> Screenshot {
	let top = top.saturating_sub(2);
	let bottom = (bottom + 2).min(usize::from(s.height).saturating_sub(1));
	let row = 3 * usize::from(s.width);
	Screenshot {
		width: s.width,
		height: u16::try_from(bottom + 1 - top).unwrap_or(s.height),
		rgb: s.rgb.get(top * row..(bottom + 1) * row).unwrap_or_default().to_vec(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn device(root: &Path, name: &str, vendor: &str, product: &str) {
		let d = root.join(name);
		std::fs::create_dir_all(&d).expect("folder");
		std::fs::write(d.join("idVendor"), format!("{vendor}\n")).expect("written");
		std::fs::write(d.join("idProduct"), format!("{product}\n")).expect("written");
	}

	#[test]
	fn finds_a_calculator_by_its_usb_ids() {
		let root = std::env::temp_dir().join(format!("nspire-compute-usb-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(root.join("usb1")).expect("folder");
		assert!(!present(&root));
		device(&root, "1-1", "046d", "e012");
		device(&root, "1-2", "0451", "e008");
		device(&root, "1-3", "0451", "e040");
		assert!(!present(&root));
		device(&root, "1-9.1", "0451", "e012");
		assert!(present(&root));
		assert!(!present(&root.join("missing")));
		let _ = std::fs::remove_dir_all(&root);
		for (id, nspire) in [
			("e010", true),
			("e03f", true),
			("e022", true),
			("e00f", false),
			("e040", false),
		] {
			assert_eq!(is_nspire(id), nspire, "{id}");
		}
	}

	#[test]
	fn the_switch_is_one_config_line() {
		let dir = std::env::temp_dir().join(format!("nspire-compute-switch-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("folder");
		let file = dir.join("config.toml");
		assert!(!switched_on(&file));
		for (text, on) in [
			("handheld = true\n", true),
			("# notes\n  handheld=true  # mine\n", true),
			("handheld = false\n", false),
			("# handheld = true\n", false),
			("handhelds = true\n", false),
			("handheld = \"true\"\n", false),
		] {
			std::fs::write(&file, text).expect("written");
			assert_eq!(switched_on(&file), on, "{text:?}");
		}
		let _ = std::fs::remove_dir_all(&dir);
	}

	fn typed(strokes: &[Stroke]) -> String {
		strokes
			.iter()
			.map(|s| match s {
				Stroke::Char(c) => c.to_string(),
				Stroke::Right => "→".into(),
			})
			.collect()
	}

	fn planned(expr: &str) -> Result<String, String> {
		plan(expr, &DisplaySettings::default()).map(|s| typed(&s))
	}

	#[test]
	fn templates_are_left_with_right() {
		assert_eq!(planned("1+1").as_deref(), Ok("string(1+1)"));
		// Typed as plain text, the exponent would take the rest of the line.
		let plain: Vec<Stroke> = "string(x^2+1)".chars().map(Stroke::Char).collect();
		assert_ne!(replay(&plain).as_ref().map(to_linear).as_deref(), Some("string(x^2+1)"));
		assert_eq!(planned("x^2+1").as_deref(), Ok("string(x^2→+1)"));
		// `/` stays on the line, so brackets keep each part together and Right would leave string().
		assert_eq!(planned("1/2+3").as_deref(), Ok("string((1/2)+3)"));
		assert_eq!(planned("(x+1)/(x-1)").as_deref(), Ok("string((x+1)/(x-1))"));
		assert_eq!(planned("12/5").as_deref(), Ok("string((12)/5)"));
		assert_eq!(planned("a/(b/c)").as_deref(), Ok("string(a/(b/c))"));
		assert_eq!(planned("2*(1/2)").as_deref(), Ok("string(2*(1/2))"));
		assert_eq!(planned("2^(1/2)*3").as_deref(), Ok("string(2^1/2→*3)"));
		assert_eq!(planned("-1/2").as_deref(), Ok("string((−1)/2)"));
		assert_eq!(planned("-3*2").as_deref(), Ok("string(−3*2)"));
		assert_eq!(planned("expand((x+1)^2)").as_deref(), Ok("string(expand((x+1)^2→))"));
		let exact = DisplaySettings {
			calculation: CalculationMode::Exact,
			..DisplaySettings::default()
		};
		assert_eq!(
			plan("1/3", &exact).map(|s| typed(&s)).as_deref(),
			Ok("string(exact(1/3))")
		);
	}

	#[test]
	fn what_could_harm_the_handheld_is_refused() {
		for (expr, why) in [
			("5→a", "stores"),
			("a:=5", "stores"),
			("Define f(x)=x^2", "Define"),
			("DelVar a", "command"),
			("Disp 1", "command"),
			("1:2", "joined"),
			("prog1()", "program"),
			("getKey()", "program"),
			("seq(n,n,1,9)", "program"),
			("expr(\"1+1\")", "program"),
			("setMode(1,2)", "program"),
			("#\"a\"", "#"),
			("solve(x^2=2,x)", "bound"),
			("zeros(x^2-2,x)|x>0", "bound"),
			("factor(1234567890123)", "over 999999999999"),
			("factor(10^40+1)", "factor"),
			("isPrime(0h7FFFFFFFFFFFFFFF)", "isPrime"),
			("factor(n)|n=10^30+1", "|"),
			("2^n|n=10^9", "|"),
			("solve(x^2=2,x)|x>0 or x<9", "|"),
			("solve(x^2=2,x)|x>0 and y<9", "|"),
			("2^99999", "exponent"),
			("2^(9999*9999)", "exponent"),
			("2^0hFFFFFFF", "exponent"),
			("(9^999)^999", "minutes"),
			("expand((x+1)^9999)", "name"),
			("factor(x-x+2^128+1)", "factor"),
			("2^(x-x+10^9)", "exponent"),
			("expand(((x+1)^99)^99)", "terms"),
			("expand((a+b+c+d)^99)", "terms"),
			("expand((x+1)^99*(y+1)^99)", "terms"),
			("nCr(10^9,5*10^8)", "nCr"),
			("factor(nCr(10^9,5*10^8))", "nCr"),
			("binomPdf(10^9,0.5)", "binomPdf"),
			("taylor(tan(x),x,99)", "taylor"),
			("solve(x^2=2,x)|x>nCr(10^9,9) and x<9", "nCr"),
			("9^9^9", "exponent"),
			("2^(3!)", "exponent"),
			("100000!", "!"),
			("(10^5)!", "!"),
			("n!", "!"),
			("[[1,2][3,4]]", "matrix"),
			("1+", "Error"),
		] {
			let r = planned(expr);
			assert!(r.as_ref().is_err_and(|e| e.contains(why)), "{expr}: {r:?}");
		}
		assert!(planned("solve(x^2=2,x)|x>0 and x<9").is_ok());
		assert!(planned("factor(x^2-1)").is_ok());
		for ok in [
			"factor(123456789012)",
			"5!",
			"2^100",
			"(1/2)^20",
			"0^5",
			"x^2",
			"2^x",
			"expand((x+1)^5)",
			"solve(x^2=2,x)|9>x and x≥0",
			"cos(1)^2",
			"√(2)^3",
			"x^(1/2)",
			"2^(x/2)",
			"(x+1)^99",
			"expand((a+b+c+d)^20)",
			"nCr(52,5)",
			"taylor(sin(x),x,7)",
			"factor(x^2-1)",
		] {
			assert!(planned(ok).is_ok(), "{ok}: {:?}", planned(ok));
		}
		let degree = DisplaySettings {
			angle: nspire_math::format::AngleMode::Degree,
			..DisplaySettings::default()
		};
		assert!(plan("sin(30)", &degree).is_err_and(|e| e.contains("--angle")));
		assert!(planned(&format!("{}1", "1+".repeat(30))).is_err_and(|e| e.contains("keys")));
	}

	// The sequence against nspire-driver's simulated CX II-T CAS: keys and screenshots go over its link protocol.
	// The simulator has no Scratchpad, so each key sets the next screen from a script; the screens are drawn here
	// from the facts in `TILES`, never copied from TI.

	use nspire_link::{Device, Options};
	use nspire_sim::{Model, Screen, SimCalculator};

	/// The home screen with "Settings..." selected.
	fn home() -> Screen {
		home_with_bar(167, 133)
	}

	/// The home screen with the selection bar at `x`, `y`.
	fn home_with_bar(x: usize, y: usize) -> Screen {
		let mut s = Screen::new(320, 240, 16);
		s.fill_rect(0, 0, 320, 26, (49, 52, 49));
		s.fill_rect(x, y, 143, 20, (33, 121, 206));
		for (i, &c) in TILES.iter().enumerate() {
			s.fill_rect(23 + 40 * i, 171, 34, 34, c);
		}
		s
	}

	/// A Scratchpad: a block on the entry line per typed key, and after Enter an answer below it and an empty entry
	/// line. `caret`: whether the caret's blink shows it now.
	fn scratchpad(typed: usize, entered: bool, caret: bool) -> Screen {
		let mut s = Screen::new(320, 240, 16);
		s.fill_rect(0, 0, 320, 26, (49, 52, 49));
		s.fill_rect(0, 26, 320, 214, (255, 255, 255));
		for i in 0..typed {
			s.fill_rect(4 + 7 * i, 32, 6, 10, (0, 0, 0));
		}
		if entered {
			s.fill_rect(270, 46, 30, 10, (0, 0, 0));
		}
		if caret {
			let (x, y) = if entered { (4, 60) } else { (4 + 7 * typed, 31) };
			s.fill_rect(x, y, 1, 12, (0, 0, 0));
		}
		s
	}

	/// The handheld as a CX II-T CAS on OS 6.4 behaves: A opens the Scratchpad, typed keys show, Enter answers, Home
	/// goes home and selects Calculate.
	fn expected(keys: &[Key], caret: bool) -> Screen {
		match keys.last() {
			None => home(),
			Some(&k) if k == keys::HOME => home_with_bar(10, 53),
			Some(_) => {
				let entered = keys.contains(&keys::ENTER);
				scratchpad(keys.len() - 1 - usize::from(entered), entered, caret)
			}
		}
	}

	/// The simulated handheld as the real one is used: bounded by a deadline, as `attach` bounds the daemon's client.
	fn bounded(sim: &SimCalculator, deadline: Instant) -> Bounded<Device<SimCalculator>> {
		let dev = Device::connect_with(sim.open().expect("opens"), Options::default()).expect("connects");
		Bounded::new(dev, deadline, None)
	}

	/// The screen after some keys, with the caret's blink on or off.
	type Script = Box<dyn Fn(&[Key], bool) -> Screen>;

	struct Scripted {
		dev: Bounded<Device<SimCalculator>>,
		sim: SimCalculator,
		screen: Script,
		caret: bool,
	}

	impl Handheld for Scripted {
		fn key(&mut self, key: Key) -> Result<(), String> {
			self.dev.key(key)
		}

		/// The caret blinks from one look to the next.
		fn shot(&mut self) -> Result<Screenshot, String> {
			self.caret = !self.caret;
			self.sim.set_screen((self.screen)(&self.sim.keys(), self.caret));
			self.dev.shot()
		}

		fn grace(&mut self) {
			self.dev.grace();
		}
	}

	fn scripted(screen: impl Fn(&[Key], bool) -> Screen + 'static) -> Scripted {
		let sim = SimCalculator::new(Model::NspireCx2TCas.profile());
		Scripted {
			dev: bounded(&sim, later()),
			sim,
			screen: Box::new(screen),
			caret: false,
		}
	}

	#[test]
	fn the_esc_of_a_stop_gets_through_after_the_deadline() {
		let sim = SimCalculator::new(Model::NspireCx2TCas.profile());
		sim.set_screen(home());
		let mut h = bounded(&sim, Instant::now());
		assert!(h.key(keys::ONE).is_err(), "a key past the deadline is stopped");
		assert!(sim.keys().is_empty());
		let stop = halt(&mut h, "step 3: the time limit ran out");
		assert_eq!(sim.keys(), [keys::ESC]);
		assert!(
			stop.why.ends_with("Esc was pressed once") && stop.png.is_some(),
			"{}",
			stop.why
		);
	}

	const FAST: Pace = Pace {
		poll: Duration::from_millis(1),
		settle: Duration::from_secs(2),
		answer: Duration::from_secs(2),
	};

	fn typed_keys(expr: &str) -> Vec<Key> {
		keys_for(&plan(expr, &DisplaySettings::default()).expect("allowed")).expect("typeable")
	}

	fn later() -> Instant {
		Instant::now() + Duration::from_secs(60)
	}

	#[test]
	fn one_plus_one_is_these_keys_and_an_answer_image() {
		let mut h = scripted(expected);
		let mut opened = None;
		let done = run(&mut h, &typed_keys("1+1"), &FAST, later(), &mut opened)
			.map_err(|s| s.why)
			.expect("answered");
		assert!(done.late.is_none());
		let k = keys::LEFT_PAREN;
		assert_eq!(
			h.sim.keys(),
			[
				keys::A,
				keys::S,
				keys::T,
				keys::R,
				keys::I,
				keys::N,
				keys::G,
				k,
				keys::ONE,
				keys::PLUS,
				keys::ONE,
				keys::RIGHT_PAREN,
				keys::ENTER,
				keys::HOME
			]
		);
		assert_eq!(h.sim.key_bursts(), 0, "keys went faster than the driver's pace");
		assert!(done.png.starts_with(b"\x89PNG"));
		assert!(
			opened.is_some_and(|s| !is_home(&s)),
			"the Scratchpad as A opened it is kept"
		);
		// The rows that changed: the answer block (10 rows), the entry line above it and the new one below it as far
		// as the caret showed there, and two rows of margin on each side.
		assert_eq!(&done.png[16..23], &[0, 0, 1, 64, 0, 0, 0]);
		assert!((14..=45).contains(&done.png[23]), "{} rows", done.png[23]);
		// Exponents are left with Right.
		assert_eq!(
			typed_keys("x^2")[7..],
			[keys::X, keys::POWER, keys::TWO, keys::RIGHT, keys::RIGHT_PAREN]
		);
		assert_eq!(typed_keys("-2")[7], keys::NEG);

		// An empty exponent box shows no caret, so `^`, here the 20th key, goes with the key after it.
		let mut h = scripted(|keys, caret| expected(keys, caret && keys.last() != Some(&keys::POWER)));
		let done = run(&mut h, &typed_keys("1+1+1+1+1+12^2"), &FAST, later(), &mut None);
		assert!(done.map_err(|s| s.why).expect("answered").late.is_none());
		assert_eq!(h.sim.keys()[20], keys::POWER);

		// The mouse pointer in the rows of the entry line is not text on it.
		let mut h = scripted(|keys, caret| {
			let mut s = expected(keys, caret);
			if !keys.is_empty() && !keys.contains(&keys::HOME) {
				s.fill_rect(126, 33, 9, 14, (0, 0, 0));
			}
			s
		});
		let done = run(&mut h, &typed_keys("1+1"), &FAST, later(), &mut None)
			.map_err(|s| s.why)
			.expect("answered");
		assert!(done.late.is_none());
	}

	/// A Scratchpad with `rows` history rows and `typed` characters behind them. The ninth is `tall` rows taller than
	/// the others and pushes a full page up; with `raised`, the last one and the caret stand in an exponent.
	#[derive(Clone, Copy, Debug)]
	struct Page {
		rows: usize,
		tall: usize,
		raised: bool,
		pointer: (usize, usize),
		dialog: bool,
	}

	impl Page {
		fn draw(self, typed: usize, caret: bool) -> Screen {
			let mut s = Screen::new(320, 240, 16);
			s.fill_rect(0, 0, 320, 240, (255, 255, 255));
			let tall = if typed > 8 { self.tall } else { 0 };
			let line = (36 + 20 * self.rows).min(226 - tall);
			let up = 36 + 20 * self.rows - line;
			for i in 0..self.rows {
				s.fill_rect(4, 36 + 20 * i - up, 90 + 10 * i, 10, (0, 0, 0));
			}
			s.fill_rect(0, 0, 320, 26, (49, 52, 49));
			let raise = if self.raised && typed > 0 { 6 } else { 0 };
			for i in 0..typed {
				let y = if i + 1 == typed { line - raise } else { line };
				s.fill_rect(4 + 7 * i, y, 6, if i == 8 { 10 + tall } else { 10 }, (0, 0, 0));
			}
			s.fill_rect(self.pointer.0, self.pointer.1, 9, 7, (0, 0, 0));
			if self.dialog {
				s.fill_rect(40, 60, 240, 120, (200, 200, 200));
				s.fill_rect(42, 62, 236, 116, (255, 255, 255));
				s.fill_rect(50, 70, 120, 8, (0, 0, 0));
				s.fill_rect(135, 145, 50, 24, (33, 121, 206));
			}
			if caret {
				s.fill_rect(4 + 7 * typed, line - raise - 1, 1, 12, (0, 0, 0));
			}
			s
		}
	}

	#[test]
	fn the_page_may_move_while_typing_but_a_dialog_stops_it() {
		let shot = |s: Screen| Screenshot {
			width: s.width,
			height: s.height,
			rgb: s.to_rgb(),
		};
		let pointers = [(126, 100), (75, 218), (200, 30), (290, 230), (100, 190)];
		for (rows, tall, raised) in [0, 4, 9]
			.into_iter()
			.flat_map(|r| [0, 12, 30].map(|t| (r, t)))
			.flat_map(|(r, t)| [false, true].map(|p| (r, t, p)))
		{
			for pointer in pointers {
				let page = Page {
					rows,
					tall,
					raised,
					pointer,
					dialog: false,
				};
				let (app, off) = (shot(page.draw(0, true)), shot(page.draw(0, false)));
				let entry = caret(&app, &off).expect("the empty line's caret");
				for typed in [1, 9, 20] {
					let (now, off) = (shot(page.draw(typed, true)), shot(page.draw(typed, false)));
					let at = caret(&now, &off).expect("the caret behind the text");
					assert_eq!(still_typing(&app, &entry, &now, &at), Ok(()), "{page:?}, {typed} typed");
					// Also when the caret still blinks behind the dialog.
					let covered = Page { dialog: true, ..page };
					let (now, off) = (shot(covered.draw(typed, true)), shot(covered.draw(typed, false)));
					let stop = caret(&now, &off).map(|at| still_typing(&app, &entry, &now, &at));
					assert!(!matches!(stop, Some(Ok(()))), "{covered:?}, {typed} typed");
				}
			}
		}

		// The whole sequence on a full page.
		let full = Page {
			rows: 9,
			tall: 12,
			raised: false,
			pointer: (126, 100),
			dialog: false,
		};
		let screen = move |page: Page| {
			move |keys: &[Key], caret: bool| match keys.len() {
				0 => home(),
				_ if keys.contains(&keys::ENTER) => expected(keys, caret),
				n => Page {
					dialog: page.dialog && n > 3,
					..page
				}
				.draw(n - 1, caret),
			}
		};
		let done = run(
			&mut scripted(screen(full)),
			&typed_keys("1+1"),
			&FAST,
			later(),
			&mut None,
		);
		assert!(done.map_err(|s| s.why).expect("answered").late.is_none());
		let mut h = scripted(screen(Page { dialog: true, ..full }));
		let stop = run(&mut h, &typed_keys("1+1"), &FAST, later(), &mut None)
			.err()
			.expect("stopped");
		assert!(stop.why.starts_with("step 3: the screen shows more"), "{}", stop.why);
		assert_eq!(h.sim.keys().last(), Some(&keys::ESC));
		assert!(!h.sim.keys().contains(&keys::ENTER));
	}

	#[test]
	fn a_surprise_stops_the_sequence_after_one_esc() {
		// A opens nothing.
		let mut h = scripted(|_, _| home());
		let stop = run(&mut h, &typed_keys("1+1"), &FAST, later(), &mut None)
			.err()
			.expect("stopped");
		assert_eq!(h.sim.keys(), [keys::A, keys::ESC]);
		assert!(
			stop.why.starts_with("step 2") && stop.why.contains("Esc was pressed once"),
			"{}",
			stop.why
		);
		assert!(stop.png.is_some());

		// Text left on the entry line, or a caret in an empty box there; a history row selected, so no caret.
		let left: fn(&[Key], bool) -> Screen = |keys, caret| match keys {
			[] => home(),
			_ => scratchpad(3, false, caret),
		};
		let boxed: fn(&[Key], bool) -> Screen = |keys, caret| {
			let mut s = expected(keys, caret);
			if !keys.is_empty() {
				s.fill_rect(9, 31, 1, 12, (0, 0, 0));
			}
			s
		};
		for (screen, why) in [
			(left, "not empty"),
			(boxed, "not empty"),
			(|keys, _| expected(keys, false), "no caret"),
		] {
			let mut h = scripted(screen);
			let stop = run(&mut h, &typed_keys("1+1"), &FAST, later(), &mut None)
				.err()
				.expect("stopped");
			assert_eq!(h.sim.keys(), [keys::A, keys::ESC], "{}", stop.why);
			assert!(stop.why.starts_with("step 2") && stop.why.contains(why), "{}", stop.why);
		}

		// A dialog covers the screen while typing.
		let mut h = scripted(|keys, caret| {
			let mut s = expected(keys, caret);
			if keys.len() > 3 {
				s.fill_rect(40, 60, 240, 120, (200, 200, 200));
			}
			s
		});
		let typed = typed_keys("1+1");
		let stop = run(&mut h, &typed, &FAST, later(), &mut None).err().expect("stopped");
		let mut want = vec![keys::A];
		want.extend(&typed);
		want.push(keys::ESC);
		assert_eq!(h.sim.keys(), want);
		assert!(stop.why.starts_with("step 3"), "{}", stop.why);

		// Not the home screen at the start: no key at all, not even Esc.
		let mut h = scripted(|keys, caret| scratchpad(keys.len(), false, caret));
		let stop = run(&mut h, &typed, &FAST, later(), &mut None).err().expect("stopped");
		assert!(h.sim.keys().is_empty());
		assert!(stop.why.starts_with("step 1"), "{}", stop.why);

		// No answer within the wait, and the caret's blink is none: one Esc after Enter.
		let mut h = scripted(|keys, caret| {
			let typed = keys.iter().filter(|&&k| k != keys::ENTER && k != keys::A).count();
			if keys.is_empty() {
				home()
			} else {
				scratchpad(typed, false, caret)
			}
		});
		let stop = run(&mut h, &typed, &FAST, later(), &mut None).err().expect("stopped");
		assert_eq!(h.sim.keys().last(), Some(&keys::ESC));
		assert_eq!(h.sim.keys()[h.sim.keys().len() - 2], keys::ENTER);
		assert!(stop.why.starts_with("step 4"), "{}", stop.why);

		// Too little time left for the answer: no Enter.
		let mut h = scripted(expected);
		let stop = run(
			&mut h,
			&typed,
			&FAST,
			Instant::now() + Duration::from_millis(500),
			&mut None,
		)
		.err()
		.expect("stopped");
		assert!(!h.sim.keys().contains(&keys::ENTER));
		assert!(stop.why.starts_with("step 4"), "{}", stop.why);
	}

	#[test]
	fn refusals_send_no_key() {
		let root = std::env::temp_dir().join(format!("nspire-compute-refusals-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		device(&root, "1-9.1", "0451", "e012");
		let request = |expr: &str, limit: u64| Request {
			expr: expr.into(),
			settings: DisplaySettings::default(),
			limit: Duration::from_secs(limit),
			json: true,
			handheld: true,
		};
		for (expr, limit, exit) in [("5→a", 30, EXPRESSION), ("prog1()", 30, EXPRESSION), ("1+1", 1, USAGE)] {
			let h = scripted(expected);
			let sim = h.sim.clone();
			let reply = evaluate_on(&request(expr, limit), &root, move |_| Ok(Box::new(h)));
			assert_eq!(reply.exit, exit, "{expr}: {reply:?}");
			assert!(sim.keys().is_empty(), "{expr}");
		}
		// No calculator on USB: nothing is opened.
		let _ = std::fs::remove_dir_all(&root);
		let reply = evaluate_on(&request("1+1", 30), &root, |_| Err("opened".into()));
		assert!(reply.error.is_some_and(|e| e.starts_with("no TI-Nspire")));
	}

	#[test]
	fn base64_is_the_standard_one() {
		for (bytes, text) in [
			(&b""[..], ""),
			(b"M", "TQ=="),
			(b"Ma", "TWE="),
			(b"Man", "TWFu"),
			(b"\xff\xfe", "//4="),
		] {
			assert_eq!(base64(bytes), text);
		}
	}

	#[test]
	fn the_hardware_lock_is_shared_with_flock() {
		let dir = std::env::temp_dir().join(format!("nspire-compute-lock-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("folder");
		let path = dir.join("nspire-hw.lock");
		let held = take_lock(&path, Duration::ZERO).expect("free");
		assert!(take_lock(&path, Duration::from_millis(200)).is_err_and(|e| e.contains("still held")));
		drop(held);
		assert!(take_lock(&path, Duration::ZERO).is_ok());
		let _ = std::fs::remove_dir_all(&dir);
	}
}
