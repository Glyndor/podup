use super::*;
use std::sync::{Arc, Mutex};

const FILE: &str =
	"services:\n  web:\n    image: nginx\n    volumes_from: [ghost]\n    links: [ghost:g]\n";

/// Writes `FILE` into a folder of its own and parses it from disk, while a
/// capture subscriber is installed. The folder is returned so it lives as
/// long as the parsed file is used.
fn parse_logged() -> (
	tempfile::TempDir,
	podup::compose::types::ComposeFile,
	String,
) {
	let dir = tempfile::tempdir().expect("tempdir");
	let path = dir.path().join("compose.yaml");
	std::fs::write(&path, FILE).expect("write fixture");
	let bytes = Arc::new(Mutex::new(Vec::new()));
	let subscriber = podup::ui::log::capture(bytes.clone());
	let file = tracing::subscriber::with_default(subscriber, || {
		podup::parse_files_with_env_files(std::slice::from_ref(&path), &[]).unwrap()
	});
	let text = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
	(dir, file, text)
}

/// Parses the same fixture with no subscriber installed.
fn parse_silent() -> podup::compose::types::ComposeFile {
	let dir = tempfile::tempdir().expect("tempdir");
	let path = dir.path().join("compose.yaml");
	std::fs::write(&path, FILE).expect("write fixture");
	podup::parse_files_with_env_files(std::slice::from_ref(&path), &[]).unwrap()
}

fn render_yaml(file: &podup::compose::types::ComposeFile, quiet: bool) -> Vec<u8> {
	let mut buf = Vec::new();
	render_config_to(
		&mut buf,
		file,
		&ConfigFormat::Yaml,
		&ConfigOutput {
			quiet,
			..Default::default()
		},
		"proj",
		Path::new("/proj"),
	)
	.unwrap();
	buf
}

#[test]
fn the_outside_name_warning_is_logged_and_config_stdout_is_unchanged() {
	let (_dir, file, logged) = parse_logged();
	assert!(
		logged.contains("volumes_from names 'ghost'"),
		"no warning logged: {logged:?}"
	);
	assert!(logged.contains("links names 'ghost'"), "{logged:?}");

	// The same file parsed with no subscriber installed: the rendered YAML
	// must be the same bytes, so the warning never reaches stdout.
	let silent = parse_silent();
	assert_eq!(render_yaml(&file, false), render_yaml(&silent, false));
}

#[test]
fn the_outside_name_warning_is_logged_under_quiet_too() {
	let (_dir, file, logged) = parse_logged();
	assert!(
		logged.contains("volumes_from names 'ghost'"),
		"quiet dropped the warning: {logged:?}"
	);
	assert!(render_yaml(&file, true).is_empty());
}
