use crate::compose::ComposeFile;
use crate::parse_str;

fn check(yaml: &str) -> crate::error::Result<()> {
	let mut file: ComposeFile = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	super::validate(&file)
}

#[test]
fn an_empty_short_volume_target_names_the_service_and_the_mount() {
	let err = check("services:\n  s:\n    image: x\n    volumes:\n      - \"./host:\"\n")
		.expect_err("empty target");
	let text = err.to_string();
	assert!(text.contains("service 's'"), "{text}");
	assert!(text.contains("volumes[0]"), "{text}");
	assert!(text.contains("./host:"), "{text}");
}

#[test]
fn an_unset_variable_in_the_target_is_refused_before_anything_runs() {
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - ./host:${PODUP_TARGET_NOT_SET_ANYWHERE}\n";
	let err = temp_env::with_var_unset("PODUP_TARGET_NOT_SET_ANYWHERE", || check(yaml))
		.expect_err("empty target");
	assert!(err.to_string().contains("empty target"), "{err}");
}

#[test]
fn well_formed_short_volumes_still_pass() {
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - ./a:/a\n      - /b\n      - named:/c:ro\nvolumes:\n  named: {}\n";
	check(yaml).unwrap();
}

#[test]
fn an_empty_short_volume_source_is_refused_with_the_entry_text() {
	// `${DATA_DIR}:/var/lib/app` with DATA_DIR unset reads as `:/var/lib/app`;
	// it must not become an anonymous volume.
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - \":/var/lib/app\"\n";
	let err = check(yaml).expect_err("empty source");
	let text = err.to_string();
	assert!(text.contains("service 's'"), "{text}");
	assert!(text.contains("volumes[0]"), "{text}");
	assert!(text.contains(":/var/lib/app"), "{text}");
}

#[test]
fn a_single_token_short_volume_is_still_an_anonymous_volume() {
	// No separator at all is the anonymous-volume form, which stays valid.
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - \"/var/lib/app\"\n";
	check(yaml).unwrap();
}

#[test]
fn an_unset_variable_that_empties_a_volume_source_names_the_variable() {
	// `${DATA_DIR}:/var/lib/app` with DATA_DIR unset would otherwise become an
	// anonymous volume.
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - \"${PODUP_SOURCE_NOT_SET_ANYWHERE}:/var/lib/app\"\n";
	let err = temp_env::with_var_unset("PODUP_SOURCE_NOT_SET_ANYWHERE", || parse_str(yaml))
		.expect_err("the source is empty");
	let text = err.to_string();
	assert!(text.contains("PODUP_SOURCE_NOT_SET_ANYWHERE"), "{text}");
	assert!(text.contains(":/var/lib/app"), "{text}");
}

#[test]
fn a_variable_that_sets_a_volume_source_is_accepted() {
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - \"${PODUP_SOURCE_SET_HERE}:/var/lib/app\"\n";
	temp_env::with_var("PODUP_SOURCE_SET_HERE", Some("/srv/app"), || check(yaml)).unwrap();
}

#[test]
fn an_empty_long_form_volume_source_is_refused_with_the_target() {
	// A volume with an empty source has no name, so it would become an anonymous volume.
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - type: volume\n        source: \"\"\n        target: /var/lib/app\n";
	let err = check(yaml).expect_err("empty source");
	let text = err.to_string();
	assert!(text.contains("service 's'"), "{text}");
	assert!(text.contains("volumes[0]"), "{text}");
	assert!(text.contains("target: /var/lib/app"), "{text}");
}

#[test]
fn a_long_form_volume_without_a_source_is_still_anonymous() {
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - type: volume\n        target: /var/lib/app\n";
	check(yaml).unwrap();
}

#[test]
fn an_unset_variable_that_empties_a_long_form_source_names_the_variable() {
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - type: volume\n        source: \"${PODUP_LONG_SOURCE_NOT_SET_ANYWHERE}\"\n        target: /var/lib/app\n";
	let err = temp_env::with_var_unset("PODUP_LONG_SOURCE_NOT_SET_ANYWHERE", || parse_str(yaml))
		.expect_err("the source is empty");
	let text = err.to_string();
	assert!(
		text.contains("PODUP_LONG_SOURCE_NOT_SET_ANYWHERE"),
		"{text}"
	);
	assert!(text.contains("volumes.[].source"), "{text}");
}

/// A variable set to the empty string leaves the source as empty as an unset one.
#[test]
fn a_variable_set_to_empty_that_empties_a_volume_source_names_the_variable() {
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - \"${PODUP_SOURCE_EMPTY_HERE}:/var/lib/app\"\n";
	let err = temp_env::with_var("PODUP_SOURCE_EMPTY_HERE", Some(""), || parse_str(yaml))
		.expect_err("the source is empty");
	assert!(err.to_string().contains("PODUP_SOURCE_EMPTY_HERE"), "{err}");
}

/// The `$VAR` form without braces is read as a variable of the source too.
#[test]
fn an_unset_bare_variable_that_empties_a_volume_source_names_the_variable() {
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - \"$PODUP_BARE_SOURCE_NOT_SET:/var/lib/app\"\n";
	let err = temp_env::with_var_unset("PODUP_BARE_SOURCE_NOT_SET", || parse_str(yaml))
		.expect_err("the source is empty");
	assert!(
		err.to_string().contains("PODUP_BARE_SOURCE_NOT_SET"),
		"{err}"
	);
}

#[test]
fn an_empty_long_form_bind_source_is_refused_with_the_target() {
	// An empty bind source is not an anonymous volume: the refusal names the service and the target.
	let yaml = "services:\n  s:\n    image: x\n    volumes:\n      - type: bind\n        source: \"\"\n        target: /app\n";
	let err = check(yaml).expect_err("empty bind source");
	let text = err.to_string();
	assert!(text.contains("service 's'"), "{text}");
	assert!(text.contains("volumes[0]"), "{text}");
	assert!(text.contains("target: /app"), "{text}");
}
