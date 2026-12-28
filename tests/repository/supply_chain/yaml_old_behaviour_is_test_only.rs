//! The `yaml` crate keeps the behaviour of the library it replaces in `legacy/`
//! and compares against it in `differential/`. Neither may exist outside the
//! crate's own test build: only `cfg(test)` guarantees that, because no feature,
//! profile or dependent can set it for a library. A compiler cannot notice the
//! declaration being changed, so this reads it.

use std::fs;
use std::path::{Path, PathBuf};

const TEST_ONLY: [&str; 2] = ["legacy", "differential"];

/// `mod legacy` or `mod differential` not directly under `#[cfg(test)]`.
fn ungated_declarations(source: &str) -> Vec<String> {
	let lines: Vec<&str> = source.lines().map(str::trim).collect();
	let mut found = Vec::new();
	for (at, line) in lines.iter().enumerate() {
		let item = match line.strip_prefix("pub") {
			Some(rest) if rest.starts_with('(') => rest
				.split_once(')')
				.map_or(*line, |(_, after)| after.trim()),
			Some(rest) if rest.starts_with(' ') => rest.trim(),
			_ => line,
		};
		let declares = TEST_ONLY.iter().any(|name| {
			item.strip_prefix("mod ")
				.and_then(|rest| rest.strip_prefix(name))
				.is_some_and(|rest| rest.starts_with(';') || rest.starts_with(" {"))
		});
		let gated = at > 0 && lines[at - 1] == "#[cfg(test)]";
		if declares && !gated {
			found.push(format!("line {}: {line}", at + 1));
		}
	}
	found
}

/// Lines that reach the test-only folders by another route than `mod`.
fn side_doors(source: &str) -> Vec<String> {
	source
		.lines()
		.filter(|line| {
			["#[path", "include!", "cfg_attr"]
				.iter()
				.any(|door| line.contains(door))
				&& TEST_ONLY.iter().any(|name| line.contains(name))
		})
		.map(str::to_string)
		.collect()
}

fn has_features_table(manifest: &str) -> bool {
	manifest
		.lines()
		.map(str::trim)
		.any(|line| line == "[features]" || line.starts_with("[features."))
}

/// What is wrong with the `Policy` trait: it stays crate private and has at most
/// one item for each of the four behaviour changes.
fn policy_faults(source: &str) -> Vec<String> {
	let mut lines = source
		.lines()
		.map(str::trim)
		.filter(|line| !line.starts_with("//"))
		.skip_while(|line| !line.contains("trait Policy"));
	let Some(declaration) = lines.next() else {
		return vec!["no `trait Policy`".to_string()];
	};
	let mut faults = Vec::new();
	if declaration.starts_with("pub ") {
		faults.push("`Policy` is public".to_string());
	}
	let mut depth = declaration.matches('{').count();
	let mut items = 0;
	for line in lines {
		if depth == 0 {
			break;
		}
		if depth == 1
			&& ["fn ", "type ", "const "]
				.iter()
				.any(|k| line.starts_with(k))
		{
			items += 1;
		}
		depth += line.matches('{').count();
		depth = depth.saturating_sub(line.matches('}').count());
	}
	if items > 4 {
		faults.push(format!("`Policy` has {items} items"));
	}
	faults
}

fn root() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR")).join("yaml")
}

fn read(path: &Path) -> String {
	fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
	for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
		let path = entry.expect("dir entry").path();
		if path.is_dir() {
			sources(&path, out);
		} else if path.extension().is_some_and(|e| e == "rs") {
			out.push(path);
		}
	}
}

#[test]
fn the_old_behaviour_is_compiled_only_for_tests() {
	let src = root().join("src");
	// A Windows checkout may carry CR LF.
	let lib = read(&src.join("lib.rs")).replace("\r\n", "\n");
	for name in TEST_ONLY {
		assert!(
			lib.contains(&format!("#[cfg(test)]\nmod {name};")),
			"lib.rs no longer declares `{name}` under cfg(test); this test reads nothing"
		);
	}
	let mut files = Vec::new();
	sources(&src, &mut files);
	let mut found = Vec::new();
	for file in files {
		let source = read(&file);
		let mut faults = ungated_declarations(&source);
		if !TEST_ONLY
			.iter()
			.any(|name| file.starts_with(src.join(name)))
		{
			faults.extend(side_doors(&source));
		}
		found.extend(
			faults
				.into_iter()
				.map(|f| format!("{}: {f}", file.display())),
		);
	}
	assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn the_crate_has_no_features_and_a_small_private_policy() {
	assert!(!has_features_table(&read(&root().join("Cargo.toml"))));
	let faults = policy_faults(&read(&root().join("src/policy.rs")));
	assert!(faults.is_empty(), "{faults:#?}");
}

#[test]
fn each_rule_fails_on_a_wrong_text() {
	assert_eq!(ungated_declarations("mod legacy;").len(), 1);
	assert_eq!(ungated_declarations("#[cfg(test)]\n\nmod legacy;").len(), 1);
	assert_eq!(
		ungated_declarations("#[cfg(any(test, unix))]\npub(crate) mod differential;").len(),
		1
	);
	assert_eq!(ungated_declarations("pub mod legacy {\n}").len(), 1);
	assert!(ungated_declarations("#[cfg(test)]\nmod legacy;\nmod legacy_free;").is_empty());

	// Built from pieces so that no line of this file is itself one of these.
	for door in ["#[path", "include!", "cfg_attr"] {
		let line = format!("{door}(\"legacy/mod.rs\")");
		assert_eq!(side_doors(&line).len(), 1, "{line}");
	}

	assert!(has_features_table("[package]\n[features]\nold = []\n"));
	assert!(!has_features_table("[dependencies]\nserde = \"1\"\n"));

	assert_eq!(policy_faults("pub trait Policy {\n}\n").len(), 1);
	assert_eq!(
		policy_faults("trait Policy {\nfn a();\nfn b();\nfn c();\nfn d();\nfn e();\n}\n").len(),
		1
	);
	assert!(policy_faults("pub(crate) trait Policy {\nfn a();\n}\nfn outside() {}\n").is_empty());
	assert_eq!(policy_faults("struct Nothing;").len(), 1);
}

/// Names declared in one dependency table of a manifest (`dependencies` or
/// `dev-dependencies`), with a `package = "..."` rename counted as a name too.
fn table_names(manifest: &str, kind: &str) -> Vec<String> {
	let nested = format!(".{kind}.");
	let mut names = Vec::new();
	let mut in_table = false;
	for line in manifest.lines().map(str::trim) {
		if let Some(header) = line.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
			in_table = header == kind || header.ends_with(&format!(".{kind}"));
			let sub = header
				.strip_prefix(&format!("{kind}."))
				.or_else(|| header.rsplit_once(nested.as_str()).map(|(_, n)| n));
			if let Some(name) = sub {
				names.push(name.trim_matches('"').to_string());
			}
		} else if in_table && !line.starts_with('#') {
			if let Some((key, _)) = line.split_once('=') {
				let key = key.trim().trim_matches('"');
				if !key.is_empty() {
					names.push(key.to_string());
				}
			}
			if let Some((_, rest)) = line.split_once("package = \"") {
				if let Some((package, _)) = rest.split_once('"') {
					names.push(package.to_string());
				}
			}
		}
	}
	names
}

/// The crates this file keeps out of the normal build: the library it replaced
/// and its C port, under either spelling of the separator.
fn is_old_yaml(name: &str) -> bool {
	let name = name.replace('-', "_").to_ascii_lowercase();
	name.contains("yaml_serde") || name.contains("libyaml")
}

/// `pub use x::*;` in a crate root: a wholesale re-export of another crate.
fn glob_re_exports(source: &str) -> Vec<&str> {
	source
		.lines()
		.map(str::trim)
		.filter(|line| line.starts_with("pub use") && line.ends_with("*;"))
		.collect()
}

#[test]
fn the_library_it_replaced_is_a_dev_dependency_only() {
	let yaml = read(&root().join("Cargo.toml"));
	let podup = read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"));
	for (name, manifest) in [("podup-yaml", &yaml), ("podup", &podup)] {
		let found: Vec<String> = table_names(manifest, "dependencies")
			.into_iter()
			.filter(|n| is_old_yaml(n))
			.collect();
		assert!(found.is_empty(), "{name} normal dependencies: {found:#?}");
	}
	assert!(
		table_names(&yaml, "dev-dependencies").contains(&"yaml_serde".to_string()),
		"podup-yaml must keep yaml_serde as a dev-dependency (the test oracle)"
	);
}

#[test]
fn the_crate_root_names_its_re_exports() {
	let lib = read(&root().join("src/lib.rs")).replace("\r\n", "\n");
	let globs = glob_re_exports(&lib);
	assert!(globs.is_empty(), "{globs:#?}");
}

#[test]
fn each_new_rule_fails_on_a_wrong_text() {
	let manifest = "[package]\nname = \"x\"\n[dependencies]\nyaml_serde = \"0.10\"\n\
		[dev-dependencies]\nlibyaml-rs = \"1\"\n";
	assert_eq!(table_names(manifest, "dependencies"), ["yaml_serde"]);
	assert_eq!(table_names(manifest, "dev-dependencies"), ["libyaml-rs"]);
	assert_eq!(
		table_names(
			"[dependencies.libyaml-rs]\nversion = \"1\"\n",
			"dependencies"
		),
		["libyaml-rs"]
	);
	assert_eq!(
		table_names(
			"[target.'cfg(unix)'.dependencies]\nyaml_serde = \"0.10\"\n",
			"dependencies"
		),
		["yaml_serde"]
	);
	assert_eq!(
		table_names(
			"[dependencies]\nx = { package = \"yaml_serde\", version = \"0.10\" }\n",
			"dependencies"
		),
		["x", "yaml_serde"]
	);
	assert!(table_names(
		"[dev-dependencies]\nyaml_serde = \"0.10\"\n",
		"dependencies"
	)
	.is_empty());
	assert!(is_old_yaml("yaml_serde") && is_old_yaml("libyaml-rs"));
	assert!(!is_old_yaml("podup-yaml") && !is_old_yaml("serde_yaml"));
	assert_eq!(glob_re_exports("pub use yaml_serde::*;").len(), 1);
	assert!(glob_re_exports("pub use value::{Mapping, Value};").is_empty());
}
