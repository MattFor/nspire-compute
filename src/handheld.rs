//! `eval --handheld`: the calculator connected to this machine.

use std::path::Path;

/// Where Linux lists USB devices.
pub const USB_DEVICES: &str = "/sys/bus/usb/devices";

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

/// Why the handheld cannot evaluate `_expr` here.
pub fn evaluate(_expr: &str, root: &Path) -> String {
	if present(root) {
		"evaluating on the handheld is not available yet; leave out the handheld option to use the engine".into()
	} else {
		"no TI-Nspire is connected to this machine".into()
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
		assert!(evaluate("1+1", &root).starts_with("no TI-Nspire"));
		device(&root, "1-9.1", "0451", "e012");
		assert!(present(&root));
		assert!(evaluate("1+1", &root).contains("not available yet"));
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
}
