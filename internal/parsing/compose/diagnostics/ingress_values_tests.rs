//! The named refusals of `x-podup-ingress:` values, through the parse path.

use std::collections::HashMap;

use crate::compose::merging::merge::deserialize_with_merge_interp;
use crate::compose::parse_str;

/// One `web` service whose `x-podup-ingress:` carries `fields`.
fn web_with(fields: &str) -> String {
	format!("services:\n  web:\n    image: nginx\n    x-podup-ingress:\n{fields}")
}

/// The refusal message for a document that does not parse.
fn refusal(yaml: &str) -> String {
	parse_str(yaml)
		.expect_err("the value must be refused")
		.to_string()
}

#[test]
fn a_port_out_of_range_or_not_a_number_names_the_service_and_key() {
	for port in ["65536", "-1", "3000.5", "\"abc\""] {
		let error = refusal(&web_with(&format!("      port: {port}\n")));
		assert!(
			error.contains(
				"service 'web' x-podup-ingress: port must be a number from 1 to 65535, for example port: 3000"
			),
			"port {port}: {error}"
		);
	}
}

#[test]
fn a_hex_port_is_not_named_as_wrong_when_the_block_fails_for_another_key() {
	// No `publish:`, so the typed parse refuses the block, but `0x10` is a valid
	// port and must not be the one named.
	let error = refusal(&web_with("      port: \"0x10\"\n"));
	assert!(!error.contains("port must be"), "{error}");
}

#[test]
fn a_port_that_is_text_is_refused_without_echoing_it() {
	let error = refusal(&web_with("      port: s3cr3t-value\n"));
	assert!(
		error.contains("port must be a number from 1 to 65535"),
		"{error}"
	);
	assert!(!error.contains("s3cr3t-value"), "{error}");
}

#[test]
fn the_second_service_is_named_when_only_it_is_wrong() {
	let error = refusal(
		"services:\n  api:\n    image: nginx\n  web:\n    image: nginx\n    x-podup-ingress:\n      port: 70000\n",
	);
	assert!(
		error.contains("service 'web' x-podup-ingress: port must be"),
		"{error}"
	);
	assert!(!error.contains("'api'"), "{error}");
}

#[test]
fn a_pack_version_that_is_a_boolean_or_a_number_asks_for_quotes() {
	for version in ["true", "2"] {
		let error = refusal(&web_with(&format!(
			"      port: 3000\n      pack:\n        name: baseline\n        version: {version}\n"
		)));
		assert!(
			error.contains("pack version must be a quoted string"),
			"{version}: {error}"
		);
	}
}

#[test]
fn an_unquoted_pack_version_names_the_service_and_asks_for_quotes() {
	let yaml =
		web_with("      port: 3000\n      pack:\n        name: baseline\n        version: 1.0\n");
	let error = refusal(&yaml);
	assert!(
		error.contains(
			"service 'web' x-podup-ingress: pack version must be a quoted string, for example version: \"1.0\""
		),
		"{error}"
	);
}

const PORT_REFUSAL: &str = "port must be a number from 1 to 65535";

/// A project with one `app` service on an internal network whose
/// `x-podup-ingress:` carries `port`, the shape of the accepted filter.
fn app_with_port(port: &str) -> String {
	format!(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-ingress:
      policy: ./ingress.policy
      port: {port}
      publish: \"127.0.0.1:8080\"
networks:
  inside:
    internal: true
"
	)
}

#[test]
fn a_port_of_zero_x_10000_is_refused_naming_the_service() {
	let error = refusal(&web_with("      port: 0x10000\n"));
	assert!(error.contains("service 'web'"), "{error}");
	assert!(error.contains(PORT_REFUSAL), "{error}");
}

#[test]
fn a_boolean_or_a_list_port_is_refused_with_the_port_message() {
	for port in ["true", "[3000]"] {
		let error = refusal(&web_with(&format!("      port: {port}\n")));
		assert!(error.contains(PORT_REFUSAL), "{port}: {error}");
	}
}

#[test]
fn a_service_name_with_a_bidi_character_is_escaped_in_the_port_refusal() {
	let yaml =
		"services:\n  \"we\\u202eb\":\n    image: nginx\n    x-podup-ingress:\n      port: 70000\n";
	let error = refusal(yaml);
	assert!(!error.contains('\u{202e}'), "{error:?}");
	assert!(error.contains("we\\u{202e}b"), "{error}");
}

#[test]
fn a_port_placeholder_is_checked_once_it_is_filled_in() {
	let yaml = app_with_port("\"${WEB_PORT}\"");
	let refused_vars = HashMap::from([("WEB_PORT".to_string(), "70000".to_string())]);
	let error = deserialize_with_merge_interp(&yaml, Some(&refused_vars))
		.expect_err("70000 is not a port")
		.to_string();
	assert!(error.contains("service 'app'"), "{error}");
	assert!(error.contains(PORT_REFUSAL), "{error}");

	let accepted_vars = HashMap::from([("WEB_PORT".to_string(), "3000".to_string())]);
	assert!(deserialize_with_merge_interp(&yaml, Some(&accepted_vars)).is_ok());
}

#[test]
fn the_top_port_as_a_number_and_as_text_is_accepted() {
	for port in ["65535", "\"65535\""] {
		assert!(parse_str(&app_with_port(port)).is_ok(), "{port}");
	}
}

#[test]
fn a_port_from_1_to_65535_is_accepted_and_65536_or_null_is_refused() {
	for port in ["1", "65535"] {
		assert!(parse_str(&app_with_port(port)).is_ok(), "{port}");
	}
	for port in ["65536", "~"] {
		let error = refusal(&app_with_port(port));
		assert!(error.contains(PORT_REFUSAL), "{port}: {error}");
	}
}

#[test]
fn a_port_of_zero_passes_this_check_and_the_validator_refuses_it() {
	// Zero is refused by the validator of `ingress/validate`, with its own
	// message, once the whole load runs; this pass lets it through.
	for port in ["0", "\"0\""] {
		assert!(parse_str(&app_with_port(port)).is_ok(), "{port}");
	}
}

#[test]
fn a_job_with_a_port_out_of_range_is_refused_naming_the_job() {
	let yaml = "services:\n  app:\n    image: x\njobs:\n  nightly:\n    image: x\n    triggers: {manual: true}\n    x-podup-ingress:\n      port: 70000\n";
	let error = refusal(yaml);
	assert!(error.contains("nightly"), "{error}");
}

#[test]
fn a_hex_port_in_capitals_gets_the_same_verdict_as_the_typed_model() {
	let error = refusal(&app_with_port("\"0X10\""));
	assert!(error.contains("service 'app'"), "{error}");
	assert!(error.contains(PORT_REFUSAL), "{error}");
}
