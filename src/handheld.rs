//! `eval --handheld`: the TI-Nspire connected to this machine evaluates the expression in its own Scratchpad.
//!
//! Off by default twice: the machine's owner turns it on with `handheld = true` in the config file ([`config_file`]),
//! and the caller asks for it. Everything that can be checked without the calculator is checked first: the switch,
//! the settings, the expression ([`plan`]) and that a calculator is on USB.

use std::path::{Path, PathBuf};

use nspire_math::edit::{Editor, Elem, Kind, Row};
use nspire_math::format::{CalculationMode, DisplaySettings};
use nspire_math::{BinaryOp, MathNode, Number, PostfixOp, PrefixOp, parse, to_linear};

use crate::eval::{EXPRESSION, NO_ENGINE, Reply, Request, failed};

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

/// Functions whose time grows with the size of an integer argument.
const NUMBER_HEAVY: &[&str] = &["factor", "isprime"];

/// Most digits of an integer inside [`NUMBER_HEAVY`] functions.
const MAX_HEAVY_DIGITS: usize = 12;

/// Most digits of an integer in an exponent or before `!`.
const MAX_SMALL_DIGITS: usize = 4;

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
			if NUMBER_HEAVY.contains(&lower.as_str()) && args.iter().any(|a| digits(a) > MAX_HEAVY_DIGITS) {
				return Err(format!(
					"{name}() of an integer over {MAX_HEAVY_DIGITS} digits could run for minutes"
				));
			}
			args.iter().try_for_each(allowed)
		}
		MathNode::Prefix { op, arg } => match op {
			PrefixOp::Indirection => Err("# reads a name from text, which could name a program".into()),
			_ => allowed(arg),
		},
		MathNode::Postfix { op, arg } => {
			if *op == PostfixOp::Factorial && (digits(arg) > MAX_SMALL_DIGITS || !is_number(arg)) {
				return Err(format!(
					"! is allowed only after an integer of at most {MAX_SMALL_DIGITS} digits"
				));
			}
			allowed(arg)
		}
		MathNode::Binary { op, lhs, rhs } => match op {
			BinaryOp::Store | BinaryOp::Assign => Err("the expression stores a variable".into()),
			BinaryOp::Pow | BinaryOp::DotPow if digits(rhs) > MAX_SMALL_DIGITS || has_power(rhs) => Err(format!(
				"a power with an exponent over {MAX_SMALL_DIGITS} digits, or a power in an exponent, could run for \
				 minutes"
			)),
			BinaryOp::With if bounded_solver(lhs, rhs) => {
				let MathNode::Call { args, .. } = lhs.as_ref() else {
					return allowed(lhs);
				};
				args.iter().try_for_each(allowed)?;
				allowed(rhs)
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

/// Most digits of an integer literal in `n`.
fn digits(n: &MathNode) -> usize {
	let mut most = 0;
	visit(n, &mut |m| {
		if let MathNode::Number(Number::Integer(i)) = m {
			most = most.max(i.to_string().len());
		}
	});
	most
}

fn is_number(n: &MathNode) -> bool {
	matches!(n, MathNode::Number(_))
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

/// Whether `lhs | rhs` is a solver call on a variable that `rhs` bounds from below and from above.
fn bounded_solver(lhs: &MathNode, rhs: &MathNode) -> bool {
	let MathNode::Call { name, args } = lhs else {
		return false;
	};
	let Some(MathNode::Symbol(var)) = args.get(1) else {
		return false;
	};
	if !SOLVERS.contains(&name.to_lowercase().as_str()) {
		return false;
	}
	let (mut low, mut high) = (false, false);
	visit(rhs, &mut |m| {
		let MathNode::Binary { op, lhs, rhs } = m else {
			return;
		};
		let is_var = |n: &MathNode| matches!(n, MathNode::Symbol(s) if s == var);
		let (var_left, var_right) = (is_var(lhs), is_var(rhs));
		match op {
			BinaryOp::Gt | BinaryOp::Ge if var_left => low = true,
			BinaryOp::Gt | BinaryOp::Ge if var_right => high = true,
			BinaryOp::Lt | BinaryOp::Le if var_left => high = true,
			BinaryOp::Lt | BinaryOp::Le if var_right => low = true,
			_ => {}
		}
	});
	low && high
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

/// The strokes that type `row`. `^` opens an exponent and `/` makes a fraction of the operand before the caret, so
/// Right leaves each one; a numerator of more than one element goes in brackets, so `/` takes all of it.
fn strokes(row: &Row, out: &mut Vec<Stroke>) -> Result<(), String> {
	let chars = |s: &str, out: &mut Vec<Stroke>| out.extend(s.chars().map(Stroke::Char));
	for e in row {
		let Elem::Tpl(t) = e else {
			if let Elem::Char(c) = e {
				out.push(Stroke::Char(*c));
			}
			continue;
		};
		match (&t.kind, t.slots.as_slice()) {
			(Kind::Paren { .. }, [inner]) => {
				out.push(Stroke::Char('('));
				strokes(inner, out)?;
				out.push(Stroke::Char(')'));
			}
			(Kind::Power, [exponent]) => {
				out.push(Stroke::Char('^'));
				strokes(exponent, out)?;
				out.push(Stroke::Right);
			}
			(Kind::Fraction, [num, den]) => {
				let wrap = num.len() > 1;
				if wrap {
					out.push(Stroke::Char('('));
				}
				strokes(num, out)?;
				if wrap {
					out.push(Stroke::Char(')'));
				}
				out.push(Stroke::Char('/'));
				strokes(den, out)?;
				out.push(Stroke::Right);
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

/// What `strokes` give in Nspire Desktop's model of TI's entry line.
fn replay(strokes: &[Stroke]) -> Option<MathNode> {
	let mut ed = Editor::new();
	for s in strokes {
		match s {
			Stroke::Char(c) => ed.type_char(*c),
			Stroke::Right => {
				ed.right(false);
			}
		}
	}
	ed.node().ok().flatten()
}

/// Evaluate `req` on the calculator connected here (`root` lists the USB devices): the answer, or why there is none.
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
	if let Err(why) = plan(&req.expr, &req.settings) {
		return failed(EXPRESSION, why);
	}
	if !present(root) {
		return failed(NO_ENGINE, "no TI-Nspire is connected to this machine".into());
	}
	failed(
		NO_ENGINE,
		"evaluating on the handheld is not available yet; leave out the handheld option to use the engine".into(),
	)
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
		assert_eq!(planned("1/2+3").as_deref(), Ok("string(1/2→+3)"));
		assert_eq!(planned("(x+1)/(x-1)").as_deref(), Ok("string((x+1)/x-1→)"));
		assert_eq!(planned("12/5").as_deref(), Ok("string((12)/5→)"));
		assert_eq!(planned("-3*2").as_deref(), Ok("string(−3*2)"));
		assert_eq!(planned("expand((x+1)^2)").as_deref(), Ok("string(expand((x+1)^2→))"));
		let exact = DisplaySettings {
			calculation: CalculationMode::Exact,
			..DisplaySettings::default()
		};
		assert_eq!(
			plan("1/3", &exact).map(|s| typed(&s)).as_deref(),
			Ok("string(exact(1/3→))")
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
			("factor(1234567890123)", "digits"),
			("2^99999", "exponent"),
			("9^9^9", "exponent"),
			("2^(3!)", "exponent"),
			("100000!", "!"),
			("n!", "!"),
			("[[1,2][3,4]]", "matrix"),
			("1+", "Error"),
		] {
			let r = planned(expr);
			assert!(r.as_ref().is_err_and(|e| e.contains(why)), "{expr}: {r:?}");
		}
		assert!(planned("solve(x^2=2,x)|x>0 and x<9").is_ok());
		assert!(planned("factor(x^2-1)").is_ok());
		assert!(planned("factor(123456789012)").is_ok());
		assert!(planned("5!").is_ok());
		let degree = DisplaySettings {
			angle: nspire_math::format::AngleMode::Degree,
			..DisplaySettings::default()
		};
		assert!(plan("sin(30)", &degree).is_err_and(|e| e.contains("--angle")));
		assert!(planned(&format!("{}1", "1+".repeat(30))).is_err_and(|e| e.contains("keys")));
	}
}
