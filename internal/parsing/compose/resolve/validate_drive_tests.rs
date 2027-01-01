use super::{validate, validate_config};
use crate::compose::types::ComposeFile;
use crate::parse_str;

fn validate_str(yaml: &str) -> crate::error::Result<()> {
	let mut file: ComposeFile = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	validate(&file)
}

/// As [`validate_str`], through `validate_config`, which is where an undeclared
/// volume is reported (`validate` leaves it to the command that loads the file).
fn validate_config_str(yaml: &str) -> crate::error::Result<()> {
	let mut file: ComposeFile = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	validate_config(&file)
}

#[test]
fn one_letter_volume_name_is_checked_as_a_volume() {
	// `v:/data` reads as volume `v` on every platform, so it needs a declaration.
	let ok = "services:\n  app:\n    image: redis\n    volumes: [\"v:/data\"]\nvolumes: {v: {}}\n";
	assert!(validate_config_str(ok).is_ok());
	let missing = "services:\n  app:\n    image: redis\n    volumes: [\"v:/data\"]\n";
	let err = validate_config_str(missing).unwrap_err();
	assert!(format!("{err}").contains("undefined volume 'v'"), "{err}");
}

#[test]
fn drive_entry_without_destination_is_refused_while_loading() {
	let yaml = "services:\n  app:\n    image: redis\n    volumes: ['C:\\work']\n";
	let err = validate_str(yaml).unwrap_err();
	assert!(format!("{err}").contains("has no destination"), "{err}");
}

#[test]
fn drive_entry_with_destination_is_a_bind_and_not_checked_as_a_volume() {
	let yaml = "services:\n  app:\n    image: redis\n    volumes: ['C:\\work:/data']\n";
	assert!(validate_str(yaml).is_ok());
}

#[test]
fn a_volume_with_a_bidi_mark_is_logged_as_one_line() {
	// The service name cannot carry a line break here: its own check refuses it
	// before the volumes are read. The volume spec can, so it is the one tested.
	let yaml = "services:\n  app:\n    image: redis\n    volumes: ['C:\\work:/da\u{202e}ta']\nvolumes: {C: {}}\n";
	let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let sub = crate::ui::log::capture(bytes.clone());
	tracing::subscriber::with_default(sub, || {
		let _ = validate_config_str(yaml);
	});
	let out = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
	assert!(out.contains("\\u{202e}"), "no warning logged: {out:?}");
	assert!(!out.contains('\u{202e}'), "raw bidi mark in {out:?}");
	assert_eq!(out.matches('\n').count(), 1, "more than one line: {out:?}");
}
