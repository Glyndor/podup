//! An error about a compose file that repeats a name or a path from it prints
//! that text with its control characters written out, so a crafted name cannot
//! add a line to the terminal.

use std::path::Path;

use crate::compose::resolve::validate::validate_config;
use crate::parse_file_with_env_files;

/// One compose text that must fail, the optional extra file it names, and the
/// escaped form its error must hold.
struct Case {
	group: &'static str,
	compose: &'static str,
	extra_file: Option<(&'static str, &'static str)>,
	expected: &'static str,
}

const CASES: &[Case] = &[
	Case {
		group: "extends of a file that does not exist",
		compose: r#"services:
  web:
    image: nginx
    extends:
      file: "ba\nse\e.yml"
      service: web
"#,
		extra_file: None,
		expected: r"ba\nse\u{1b}.yml",
	},
	Case {
		group: "include that is not found",
		compose: r#"include:
  - "ba\nse\e.yml"
services:
  web:
    image: nginx
"#,
		extra_file: None,
		expected: r"ba\nse\u{1b}.yml",
	},
	Case {
		group: "env file that cannot be read",
		compose: r#"services:
  web:
    image: nginx
    env_file: "ba\nse\e.env"
"#,
		extra_file: None,
		expected: r"ba\nse\u{1b}.env",
	},
	Case {
		group: "dependency that is not defined",
		compose: r#"services:
  web:
    image: nginx
    depends_on:
      - "ba\nse\e"
"#,
		extra_file: None,
		expected: r"ba\nse\u{1b}",
	},
	Case {
		group: "network mode that names a service that is not defined",
		compose: r#"services:
  web:
    image: nginx
    network_mode: "service:ba\nse\e"
"#,
		extra_file: None,
		expected: r"ba\nse\u{1b}",
	},
	// Windows refuses a file name with a line break, so this row runs on Unix only.
	#[cfg(unix)]
	Case {
		group: "extends cycle through a file whose name has a line break",
		compose: r#"services:
  web:
    image: nginx
    extends:
      file: "cy\ncle.yml"
      service: web
"#,
		extra_file: Some((
			"cy\ncle.yml",
			"services:\n  web:\n    image: nginx\n    extends:\n      file: compose.yaml\n      service: web\n",
		)),
		expected: r"cy\ncle.yml",
	},
	Case {
		group: "wrong memory value",
		compose: r#"services:
  web:
    image: nginx
    deploy:
      resources:
        limits:
          memory: "1\nse\e"
"#,
		extra_file: None,
		expected: r#""1\nse\u{1b}""#,
	},
	Case {
		group: "dotenv line with an unterminated quoted value",
		compose: r#"services:
  web:
    image: nginx
    env_file: web.env
"#,
		extra_file: Some(("web.env", "K\u{1b}=\"abc\n")),
		expected: r"K\u{1b}",
	},
];

/// The text of the error that `case` produces when parsed and validated from
/// a compose file in `dir`, or an empty string when it parses.
fn error_text(dir: &Path, case: &Case) -> String {
	let path = dir.join("compose.yaml");
	std::fs::write(&path, case.compose).unwrap();
	if let Some((name, content)) = case.extra_file {
		std::fs::write(dir.join(name), content).unwrap();
	}
	let result = parse_file_with_env_files(&path, &[]).and_then(|mut file| {
		crate::compose::normalize_default_network(&mut file);
		crate::compose::resolve::validate::validate(&file)?;
		validate_config(&file)?;
		crate::env_file::materialize_env_files(&mut file, dir, &[])
	});
	match result {
		Ok(()) => String::new(),
		Err(error) => error.to_string(),
	}
}

#[test]
fn an_error_about_a_compose_file_prints_its_names_on_one_line() {
	for case in CASES {
		let dir = tempfile::tempdir().unwrap();
		let msg = error_text(dir.path(), case);
		assert!(!msg.is_empty(), "{}: no error", case.group);
		assert!(
			!msg.chars().any(char::is_control),
			"{}: raw control character in {msg:?}",
			case.group
		);
		assert!(
			msg.contains(case.expected),
			"{}: {:?} not in {msg:?}",
			case.group,
			case.expected
		);
	}
}
