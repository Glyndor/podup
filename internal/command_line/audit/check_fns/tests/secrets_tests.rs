//! Tests for the `secret_in_environment` check, split from `checks_more_tests.rs`
//! to keep that file under the repository line limit. The check has two shapes
//! to verify: the verdict (flag/passthrough) and the segment split helper.

use super::super::tests::report_for;
use crate::audit::Finding;

// ---------------------------------------------------------------------------
// secret_in_environment
// ---------------------------------------------------------------------------

#[test]
fn audit_secret_in_environment_flags_literal_secret_keys() {
	// One per keyword so a regression that misses one is caught by its own
	// test rather than masked by the others passing.
	for (key, _hint) in [
		("DB_PASSWORD", "PASSWORD"),
		("AUTH_SECRET", "SECRET"),
		("API_TOKEN", "TOKEN"),
		("SIGNING_KEY", "KEY"),
	] {
		let yaml = format!(
			"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - {key}=literal\n"
		);
		let findings = report_for(&yaml);
		assert!(
			findings.iter().any(|f| f.check == "secret_in_environment"),
			"environment: {key}=literal must fire secret_in_environment; got {findings:#?}"
		);
		// The reason must name the key without echoing the value back:
		// the literal value would defeat the whole point of the audit.
		let f = findings
			.iter()
			.find(|f| f.check == "secret_in_environment")
			.expect("finding");
		assert!(
			!f.reason.contains("literal"),
			"reason must not echo the value: {f:?}"
		);
		assert!(
			f.reason.contains(key),
			"reason must name the key {key}: {f:?}"
		);
	}
}

#[test]
fn audit_secret_in_environment_passes_for_unrelated_keys() {
	let yaml = r#"
services:
  app:
    image: alpine:3.20
    environment:
      - LOG_LEVEL=info
      - HOSTNAME=host-1
      - PORT=8080
"#;
	let findings = report_for(yaml);
	assert!(
		!findings.iter().any(|f| f.check == "secret_in_environment"),
		"unrelated env keys must not fire secret_in_environment: {findings:#?}"
	);
}

// ---------------------------------------------------------------------------
// secret_in_environment: segment equality replaces the old substring match
// (issue 1709). The four keyword-segment rows below each pin one shape:
// a name where a keyword only appears as a substring, a name where the
// segment merely starts with a keyword, underscore/dot separators, and
// camelCase splits. The fifth test pins the helper itself, so a regression
// in how segments are computed is caught before it can masquerade as a
// verdict change.
// ---------------------------------------------------------------------------

/// `MONKEY_HABITAT` contains `KEY` only as a substring; its segments
/// (`MONKEY`, `HABITAT`) match no keyword. The old `contains` rule
/// flagged this name; segment equality leaves it silent.
#[test]
fn audit_secret_in_environment_silent_when_keyword_only_appears_as_substring() {
	let yaml = r#"
services:
  app:
    image: alpine:3.20
    environment:
      - MONKEY_HABITAT=bananas
"#;
	let findings = report_for(yaml);
	assert!(
		!findings.iter().any(|f| f.check == "secret_in_environment"),
		"MONKEY_HABITAT must NOT fire secret_in_environment; got {findings:#?}"
	);
}

/// `MD_Keywords` has segments `MD`, `KEYWORDS`. `KEYWORDS` starts with
/// `KEY` but does not equal it, so the check stays silent. The same is
/// true for `MD_Terminos`, which has no overlap with any keyword at
/// all; grouping them keeps the load-bearing case (KEYWORDS vs KEY)
/// next to its non-overlap sibling.
#[test]
fn audit_secret_in_environment_silent_when_segment_only_starts_with_keyword() {
	for key in ["MD_Keywords", "MD_Terminos"] {
		let yaml = format!(
			"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - {key}=value\n"
		);
		let findings = report_for(&yaml);
		assert!(
			!findings.iter().any(|f| f.check == "secret_in_environment"),
			"{key} must NOT fire secret_in_environment; got {findings:#?}"
		);
	}
}

/// `DB_PASSWORD`, `AWS_SECRET_ACCESS_KEY`, `API_X_Token`, `API_YT_Key`,
/// `my.secret.value` each split into segments that include a full
/// keyword. `_` and `.` are the two separators the helper treats like
/// `WORD` boundaries; they are pinned together here so a regression
/// that drops one separator is caught.
#[test]
fn audit_secret_in_environment_flags_keys_split_by_underscore_or_dot() {
	for key in [
		"DB_PASSWORD",
		"AWS_SECRET_ACCESS_KEY",
		"API_X_Token",
		"API_YT_Key",
		"my.secret.value",
	] {
		let yaml = format!(
			"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - {key}=value\n"
		);
		let findings = report_for(&yaml);
		assert!(
			findings.iter().any(|f| f.check == "secret_in_environment"),
			"{key} must fire secret_in_environment; got {findings:#?}"
		);
	}
}

/// `apiToken` and `API_T_ClientSecret` carry their keyword inside a
/// run-on word; the camelCase split is what surfaces it. Without it
/// the helper would have left each name as a single segment, and
/// these two cases would have become false negatives after the
/// substring match was removed.
#[test]
fn audit_secret_in_environment_flags_camel_case_keys() {
	for key in ["apiToken", "API_T_ClientSecret"] {
		let yaml = format!(
			"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - {key}=value\n"
		);
		let findings = report_for(&yaml);
		assert!(
			findings.iter().any(|f| f.check == "secret_in_environment"),
			"{key} must fire secret_in_environment; got {findings:#?}"
		);
	}
}

/// A non-ASCII lead byte counts as the lower side of a camelCase
/// boundary. Measured while reviewing #1709: without that clause the
/// segment split swallowed the key whole, so a name the old substring
/// match reported went silent, trading the false positive for a false
/// negative.
#[test]
fn audit_secret_in_environment_flags_camel_case_after_a_non_ascii_byte() {
	let yaml =
		"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - \u{d1}Key=value\n";
	let findings = report_for(yaml);
	assert!(
		findings.iter().any(|f| f.check == "secret_in_environment"),
		"a key whose Key segment follows a non-ASCII byte must fire secret_in_environment; got {findings:#?}"
	);
}

/// Helper contract: the segments the helper produces for each row of
/// the issue's truth table. A regression in the split (a missing
/// camelCase boundary, a dropped separator) flips this test red
/// before the verdict tests above can pass on accident.
#[test]
fn audit_secret_in_environment_segments_split_at_case_and_separator_boundaries() {
	let cases: &[(&str, &[&str])] = &[
		("MONKEY_HABITAT", &["MONKEY", "HABITAT"]),
		("MD_Keywords", &["MD", "KEYWORDS"]),
		("MD_Terminos", &["MD", "TERMINOS"]),
		("API_X_Token", &["API", "X", "TOKEN"]),
		("API_T_ClientSecret", &["API", "T", "CLIENT", "SECRET"]),
		("API_YT_Key", &["API", "YT", "KEY"]),
		("DB_PASSWORD", &["DB", "PASSWORD"]),
		("AWS_SECRET_ACCESS_KEY", &["AWS", "SECRET", "ACCESS", "KEY"]),
		("apiToken", &["API", "TOKEN"]),
		("my.secret.value", &["MY", "SECRET", "VALUE"]),
	];
	for (name, expected_segments) in cases {
		let got = super::super::segments(name);
		let got_refs: Vec<&str> = got.iter().map(String::as_str).collect();
		assert_eq!(got_refs, *expected_segments, "wrong segments for {name}");
	}
}

// ---------------------------------------------------------------------------
// `_FILE` suffix: the documented convention for keeping a secret out of the
// environment. The value is a path the application reads at runtime; the
// path is not the secret. The exemption is the `_FILE` suffix AND a value
// that reads as a path (starts with `/`, `./`, or `../`). Every separator
// the segment helper recognises must reach the same conclusion; every
// path-shaped prefix must reach the same conclusion too. The non-path
// rows (a literal secret, a slash in the middle, an empty value) fall
// through to the flagging rule.
// ---------------------------------------------------------------------------

/// Each row exercises a different separator that the segment helper
/// already treats as a boundary. `KeyFile` is camelCase, `KEY-FILE` uses
/// the `-` separator, `KEY.FILE` uses the `.` separator, `POSTGRES_PASSWORD_FILE`
/// is the reporter's exact key, and `MY_KEY_FILE` and `_TOKEN_FILE` cover
/// the multi-segment and leading-underscore shapes. The convention is the
/// suffix, not the prefix, so every row stays silent.
#[test]
fn audit_secret_in_environment_silent_for_keys_with_the_file_suffix() {
	for (key, value) in [
		("POSTGRES_PASSWORD_FILE", "/run/secrets/pg"),
		("MY_KEY_FILE", "/run/secrets/k"),
		("_TOKEN_FILE", "/run/secrets/t"),
		("KeyFile", "/run/secrets/camel"),
		("KEY-FILE", "/run/secrets/dash"),
		("KEY.FILE", "/run/secrets/dot"),
	] {
		let yaml = format!(
			"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - {key}={value}\n"
		);
		let findings = report_for(&yaml);
		assert!(
			!findings.iter().any(|f| f.check == "secret_in_environment"),
			"{key}={value} must NOT fire secret_in_environment; got {findings:#?}"
		);
	}
}

/// The path-shape test accepts the two relative-path prefixes the same
/// way it accepts `/`. `./secrets/pg` and `../pg` are paths an operator
/// can write under the same `_FILE` convention the absolute-path rows
/// already pin; the check stays silent on them. The exemption is the
/// shape, not the prefix the absolute rows happen to share.
#[test]
fn audit_secret_in_environment_silent_for_relative_path_shapes() {
	for (key, value) in [
		("PASSWORD_FILE", "./secrets/pg"),
		("SECRET_FILE", "../secrets/s"),
		("TOKEN_FILE", "./x"),
		("KEY_FILE", "../k"),
	] {
		let yaml = format!(
			"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - {key}={value}\n"
		);
		let findings = report_for(&yaml);
		assert!(
			!findings.iter().any(|f| f.check == "secret_in_environment"),
			"{key}={value} must NOT fire secret_in_environment; got {findings:#?}"
		);
	}
}

/// The exemption is the path-shape test, not the `/run/secrets/` prefix.
/// A `_FILE` key pointing at any other absolute path is still a path,
/// not a secret in the environment, so the check stays silent. Verifying
/// what the path points to (file permissions, mount provenance) is a
/// different audit concern and is out of scope here.
#[test]
fn audit_secret_in_environment_silent_for_file_suffix_pointing_outside_secrets_mount() {
	for (key, value) in [
		("PASSWORD_FILE", "/etc/passwd"),
		("SECRET_FILE", "/tmp/whatever"),
	] {
		let yaml = format!(
			"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - {key}={value}\n"
		);
		let findings = report_for(&yaml);
		assert!(
			!findings.iter().any(|f| f.check == "secret_in_environment"),
			"{key}={value} must NOT fire secret_in_environment; got {findings:#?}"
		);
	}
}

/// The `_FILE` suffix is the operator's signal, not an exemption. A
/// literal password written into a `_FILE` key (`POSTGRES_PASSWORD_FILE:
/// hunter2-real-password`) is still a literal password: the suffix
/// alone cannot tell a path from a value that just looks like one, so
/// the check flags the row the same way it would flag the same value
/// under a non-`_FILE` key. The reporter's exact shape
/// (`POSTGRES_PASSWORD_FILE`) is pinned alongside three sibling keywords
/// so a regression that misses one is caught by its own test rather than
/// masked by the others passing.
#[test]
fn audit_secret_in_environment_flags_literal_secret_under_file_suffix() {
	for (key, value) in [
		("POSTGRES_PASSWORD_FILE", "hunter2-real-password"),
		("API_TOKEN_FILE", "literal-token"),
		("SIGNING_KEY_FILE", "literal-key"),
		("SECRET_FILE", "literal-secret"),
	] {
		let yaml = format!(
			"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - {key}={value}\n"
		);
		let findings = report_for(&yaml);
		assert!(
			findings.iter().any(|f| f.check == "secret_in_environment"),
			"{key}={value} must fire secret_in_environment; got {findings:#?}"
		);
	}
}

/// A value that contains a slash but does not start with `/`, `./` or
/// `../` reads as plain text, not as a path. `relative/path` and `a/b`
/// fall through to the flagging rule because the slash was incidental,
/// not a path prefix. The empty-value row pins the `${VAR}` branch too:
/// an unset variable resolves to the empty string at parse time, and
/// the exemption does not extend to that shape. `a/b` is the reporter's
/// "contains a slash but does not start with one of the three prefixes"
/// example.
#[test]
fn audit_secret_in_environment_flags_when_value_contains_slash_but_does_not_start_with_path_prefix()
{
	for (key, value) in [
		("PASSWORD_FILE", "relative/path"),
		("SECRET_FILE", "a/b"),
		("TOKEN_FILE", ""),
	] {
		let yaml = format!(
			"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - {key}={value}\n"
		);
		let findings = report_for(&yaml);
		assert!(
			findings.iter().any(|f| f.check == "secret_in_environment"),
			"{key}={value} must fire secret_in_environment; got {findings:#?}"
		);
	}
}

/// `_FILE` is the operator's signal for "path", not a token in itself.
/// The check only reaches the `_FILE` branch when the key's segments
/// include one of `PASSWORD|SECRET|TOKEN|KEY`. `CONFIG_FILE` segments
/// into `CONFIG`, `FILE`; neither matches a keyword, so the iteration
/// continues before the path-shape test runs. The check stays silent on
/// `CONFIG_FILE: x` regardless of the value's shape, and the same
/// applies to `PROFILE_FILE` and any other non-secret key that happens
/// to end in `_FILE`.
#[test]
fn audit_secret_in_environment_does_not_flag_non_secret_keys_ending_in_file() {
	for (key, value) in [
		("CONFIG_FILE", "x"),
		("CONFIG_FILE", "/etc/something"),
		("PROFILE_FILE", "./local"),
	] {
		let yaml = format!(
			"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - {key}={value}\n"
		);
		let findings = report_for(&yaml);
		assert!(
			!findings.iter().any(|f| f.check == "secret_in_environment"),
			"{key}={value} must NOT fire secret_in_environment; got {findings:#?}"
		);
	}
}

/// `FILE` in the middle of the key is not the `_FILE` convention. A
/// segment other than the last being `FILE` leaves the last segment as
/// the keyword, so the check still fires. `PASSWORD_FILE_BACKUP` (last
/// segment `BACKUP`) and `FILE_PASSWORD` (last segment `PASSWORD`, and
/// the bare `FILE` first segment is not a keyword) are both covered.
#[test]
fn audit_secret_in_environment_flags_when_file_is_not_the_last_segment() {
	for key in ["PASSWORD_FILE_BACKUP", "FILE_PASSWORD"] {
		let yaml = format!(
			"services:\n  app:\n    image: alpine:3.20\n    environment:\n      - {key}=value\n"
		);
		let findings = report_for(&yaml);
		assert!(
			findings.iter().any(|f| f.check == "secret_in_environment"),
			"{key}=value must fire secret_in_environment; got {findings:#?}"
		);
	}
}

// ---------------------------------------------------------------------------
// secret_in_environment: a password inside a URL, under any variable name
// (issue 2888). The value is test data; no assertion below may find it in
// an output.
// ---------------------------------------------------------------------------

const URL_REASON: &str =
	"environment: DATABASE_URL holds a password in its URL; move it to secrets:";

/// The `secret_in_environment` findings of a compose document, parsed with
/// the process environment interpolated, as `audit` sees a real file.
fn url_findings(yaml: &str) -> Vec<Finding> {
	super::super::tests::report_for(yaml)
		.into_iter()
		.filter(|f| f.check == "secret_in_environment")
		.collect()
}

#[test]
fn audit_secret_in_environment_flags_a_password_in_a_url_mapping_value() {
	let yaml = "services:\n  web:\n    image: alpine:3.20\n    environment:\n      DATABASE_URL: postgres://u:p4ss@db/x\n";
	let findings = url_findings(yaml);
	assert_eq!(findings.len(), 1, "{findings:#?}");
	assert_eq!(findings[0].reason, URL_REASON);
	assert!(!findings[0].reason.contains("p4ss"), "{findings:#?}");
}

#[test]
fn audit_secret_in_environment_flags_a_password_in_a_url_list_entry() {
	let yaml = "services:\n  web:\n    image: alpine:3.20\n    environment:\n      - DATABASE_URL=postgres://u:p4ss@db/x\n";
	let findings = url_findings(yaml);
	assert_eq!(findings.len(), 1, "{findings:#?}");
	assert_eq!(findings[0].reason, URL_REASON);
}

#[test]
fn audit_secret_in_environment_flags_a_url_password_whatever_the_variable_is_called() {
	let yaml = "services:\n  web:\n    image: alpine:3.20\n    environment:\n      CONNECTION: postgres://u:p4ss@db/x\n";
	let findings = url_findings(yaml);
	assert_eq!(findings.len(), 1, "{findings:#?}");
	assert!(
		findings[0].reason.contains("CONNECTION"),
		"the finding names the variable: {findings:#?}"
	);
}

/// Several URLs in one value, separated by a comma or a space: each one is
/// looked at, so a password in the second one is found.
#[test]
fn audit_secret_in_environment_looks_at_each_url_in_a_comma_or_space_separated_value() {
	for value in [
		"redis://cache:6379/0,postgres://u:p4ss@db/x",
		"redis://cache:6379/0 postgres://u:p4ss@db/x",
	] {
		let yaml = format!(
			"services:\n  web:\n    image: alpine:3.20\n    environment:\n      DATABASE_URL: \"{value}\"\n"
		);
		let findings = url_findings(&yaml);
		assert_eq!(findings.len(), 1, "{value}: {findings:#?}");
	}
}

/// The shapes that carry no password: no userinfo, and userinfo with no `:`.
/// A public URL with an `@` after its authority is no userinfo either.
#[test]
fn audit_secret_in_environment_silent_for_urls_without_a_password() {
	for value in [
		"postgres://db:5432/app",
		"postgres://user@db/app",
		"https://example.com/a@b",
		"https://example.com/?next=x:y@z",
	] {
		let yaml = format!(
			"services:\n  web:\n    image: alpine:3.20\n    environment:\n      DATABASE_URL: \"{value}\"\n"
		);
		let findings = url_findings(&yaml);
		assert!(
			findings.is_empty(),
			"{value} must stay silent: {findings:#?}"
		);
	}
}

/// An unset `${VAR}` password resolves to nothing, so `u:@db` remains: the
/// verdict is the same whether the variable is set in the caller's shell or not.
#[test]
fn audit_secret_in_environment_flags_a_url_password_whose_variable_is_not_set() {
	for value in [
		"postgres://u:${PODUP_TEST_UNSET_URL_PASSWORD}@db/x",
		"postgres://u:@db/x",
	] {
		let findings = url_value_findings(value);
		assert_eq!(findings.len(), 1, "{value}: {findings:#?}");
		assert_eq!(findings[0].reason, URL_REASON);
	}
}

/// `${VAR}` as the password is a literal for this rule: the resolved value
/// ends up in the container, as it does for `POSTGRES_PASSWORD: ${VAR}`. The
/// raw document is parsed so the placeholder text reaches the check.
#[test]
fn audit_secret_in_environment_flags_a_placeholder_password_in_a_url() {
	for value in [
		"postgres://u:${PW}@db/x",
		"postgres://u:${PW:-fallback}@db/x",
	] {
		let yaml = format!(
			"services:\n  web:\n    image: alpine:3.20\n    environment:\n      DATABASE_URL: \"{value}\"\n"
		);
		let file = podup::parse_str_raw(&yaml).expect("compose parses");
		let findings: Vec<Finding> = crate::audit::audit_file(&file, &[])
			.findings
			.into_iter()
			.filter(|f| f.check == "secret_in_environment")
			.collect();
		assert_eq!(findings.len(), 1, "{value}: {findings:#?}");
	}
}

/// The password is absent from the human text, the `--json` output and the
/// table of the audit: the finding carries the variable name only.
#[test]
fn audit_secret_in_environment_url_password_never_reaches_any_output() {
	let yaml = "services:\n  web:\n    image: alpine:3.20\n    environment:\n      DATABASE_URL: postgres://u:p4ss@db/x\n";
	let file = podup::parse_str(yaml).expect("compose parses");
	let report = crate::audit::audit_file(&file, &[]);
	assert!(
		report
			.findings
			.iter()
			.any(|f| f.check == "secret_in_environment"),
		"{:#?}",
		report.findings
	);

	let mut text = String::new();
	for f in &report.findings {
		text.push_str(&format!("{} {} {}\n", f.service, f.check, f.reason));
	}
	assert!(!text.contains("p4ss"), "{text}");

	let mut json: Vec<u8> = Vec::new();
	crate::audit::render_json_to(&mut json, &report).expect("json renders");
	let json = String::from_utf8_lossy(&json);
	assert!(json.contains("secret_in_environment"), "{json}");
	assert!(!json.contains("p4ss"), "{json}");

	let mut table: Vec<u8> = Vec::new();
	crate::audit::render_table_to(
		&mut table,
		&crate::audit::audited_containers(&file),
		&report,
	)
	.expect("table renders");
	let table = String::from_utf8_lossy(&table);
	assert!(table.contains("web"), "{table}");
	assert!(!table.contains("p4ss"), "{table}");
}

/// The scheme is matched without regard to case: an upper-case scheme with a
/// password in its URL is flagged the same way.
#[test]
fn audit_secret_in_environment_flags_an_upper_case_scheme_with_a_password() {
	let yaml = "services:\n  web:\n    image: alpine:3.20\n    environment:\n      DATABASE_URL: POSTGRES://u:p4ss@db/x\n";
	let findings = url_findings(yaml);
	assert_eq!(findings.len(), 1, "{findings:#?}");
	assert_eq!(findings[0].reason, URL_REASON);
}

/// The findings of one `DATABASE_URL` value written as a plain mapping value.
fn url_value_findings(value: &str) -> Vec<Finding> {
	url_findings(&format!(
		"services:\n  web:\n    image: alpine:3.20\n    environment:\n      DATABASE_URL: {value}\n"
	))
}

#[test]
fn audit_secret_in_environment_flags_an_unencoded_hash_in_a_password() {
	let findings = url_value_findings("postgres://u:p#ss@db/x");
	assert_eq!(findings.len(), 1, "{findings:#?}");
	assert_eq!(findings[0].reason, URL_REASON);
}

#[test]
fn audit_secret_in_environment_flags_an_unencoded_question_mark_in_a_password() {
	let findings = url_value_findings("postgres://u:p?ss@db/x");
	assert_eq!(findings.len(), 1, "{findings:#?}");
	assert_eq!(findings[0].reason, URL_REASON);
}

#[test]
fn audit_secret_in_environment_flags_an_unencoded_slash_in_a_password() {
	let findings = url_value_findings("postgres://u:p/ss@db/x");
	assert_eq!(findings.len(), 1, "{findings:#?}");
	assert_eq!(findings[0].reason, URL_REASON);
}

#[test]
fn audit_secret_in_environment_flags_an_unencoded_comma_in_a_password() {
	let findings = url_value_findings("postgres://u:p,ss@db/x");
	assert_eq!(findings.len(), 1, "{findings:#?}");
	assert_eq!(findings[0].reason, URL_REASON);
}

#[test]
fn audit_secret_in_environment_flags_an_unencoded_space_in_a_password() {
	let findings = url_value_findings("postgres://u:p ss@db/x");
	assert_eq!(findings.len(), 1, "{findings:#?}");
	assert_eq!(findings[0].reason, URL_REASON);
}

#[test]
fn audit_secret_in_environment_silent_for_url_shapes_that_carry_no_password() {
	for value in [
		"http://host:8080/path@x",
		"https://example.com/@user",
		"https://example.com:443/?q=a@b",
		"https://host/a:b@c",
		"redis://h1:6379,h2:6379",
		"amqp://h:5672",
		"http://[::1]:8080/a@b",
		"http://[::1]/a@b",
		"postgres://user@db:5432/app",
		"https://host:8080#f/a@b",
		"123://u:p@h",
	] {
		let findings = url_value_findings(value);
		assert!(findings.is_empty(), "{value}: {findings:#?}");
	}
}

/// Userinfo with a password in every shape the authority can take, so a
/// password in a URL is found whatever the host looks like: a bracketed IPv6
/// host with a port, a scheme with `+`, an `@` inside the password, and a
/// no-break space inside the password.
#[test]
fn audit_secret_in_environment_flags_other_url_shapes_that_carry_a_password() {
	for value in [
		"postgres://u:p@[::1]:5432/db",
		"git+ssh://u:p@h",
		"postgres://u:p@ss@db/x",
		"postgres://u:p\u{00A0}ss@db/x",
		"redis://:p4ss@cache:6379/0",
		"postgres://u:5432@db/x",
		"postgres://u:p:ss@db/x",
	] {
		let findings = url_value_findings(value);
		assert_eq!(findings.len(), 1, "{value}: {findings:#?}");
		assert_eq!(findings[0].reason, URL_REASON);
	}
}

/// Two services, each with a password in its `DATABASE_URL`: each service
/// gets its own finding, named by the service it belongs to.
#[test]
fn audit_secret_in_environment_names_each_service_that_holds_a_url_password() {
	let findings = url_findings(
		"services:\n  web:\n    image: alpine:3.20\n    environment:\n      DATABASE_URL: postgres://u:p@h\n  api:\n    image: alpine:3.20\n    environment:\n      DATABASE_URL: postgres://u:p@h\n",
	);
	assert_eq!(findings.len(), 2, "{findings:#?}");
	assert!(findings.iter().any(|f| f.service == "web"), "{findings:#?}");
	assert!(findings.iter().any(|f| f.service == "api"), "{findings:#?}");
}

#[test]
fn audit_secret_in_environment_flags_only_the_second_comma_separated_url_with_a_password() {
	let findings = url_value_findings("redis://h1:6379,postgres://u:p@db/x");
	assert_eq!(findings.len(), 1, "{findings:#?}");
	assert_eq!(findings[0].reason, URL_REASON);
}
