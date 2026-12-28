//! The packs of rules podup ships: the baseline, and the framework packs that extend it, the Next.js and the PHP packs among them. A
//! pack is in force only when its rules are in the policy the program reads. Whoever writes the filter's policy
//! composes a pack with the operator's rules: podup will do so when it generates a filter, unless the service asks for
//! no pack. The program itself reads the one file it is given and adds nothing to it, so a policy written by hand holds
//! only what it says. An `except` for a rule of a pack is valid only in a policy that also carries that rule: a file that
//! excepts a rule it does not hold is refused.

/// One pack of rules: its name, its version, the baseline it extends and the rules themselves.
pub struct Pack {
	/// The name of the pack.
	pub name: &'static str,
	/// The version of the pack.
	pub version: &'static str,
	/// The version of the baseline this pack extends, when it is a framework pack.
	pub baseline: Option<&'static str>,
	/// The rules of the pack, with the header line.
	pub rules: &'static str,
}

/// The version of the baseline podup ships.
pub const DEFAULT_BASELINE: &str = "1.0.0";

/// Every pack podup ships.
pub const PACKS: &[Pack] = &[
	Pack {
		name: "baseline",
		version: DEFAULT_BASELINE,
		baseline: None,
		rules: include_str!("../packs/baseline/1.0.0/rules.policy"),
	},
	Pack {
		name: "nextjs",
		version: "1.0.0",
		baseline: Some(DEFAULT_BASELINE),
		rules: include_str!("../packs/nextjs/1.0.0/rules.policy"),
	},
	Pack {
		name: "php",
		version: "1.0.0",
		baseline: Some(DEFAULT_BASELINE),
		rules: include_str!("../packs/php/1.0.0/rules.policy"),
	},
	Pack {
		name: "php",
		version: "1.1.0",
		baseline: Some(DEFAULT_BASELINE),
		rules: include_str!("../packs/php/1.1.0/rules.policy"),
	},
];

/// The pack `name` at `version`, when podup ships it.
pub fn find(name: &str, version: &str) -> Option<&'static Pack> {
	PACKS
		.iter()
		.find(|pack| pack.name == name && pack.version == version)
}

#[cfg(test)]
#[path = "packs_tests.rs"]
mod tests;
