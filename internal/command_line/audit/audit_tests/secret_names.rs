use super::*;
use crate::command_line::audit::checks::PRIVATE_VALUE_PREFIXES;

// ---------------------------------------------------------------------------
// secret_in_environment: a key whose name and value show it holds no secret
// is silent (duration, identifier, public value, name of an own secret);
// every other key with a secret-bearing segment is still reported.
// ---------------------------------------------------------------------------

/// The variable names `secret_in_environment` flags on the service `app`,
/// sorted. The name is read from the finding text; the value is never in it.
pub(super) fn flagged_names(yaml: &str) -> Vec<String> {
	let file = parse_str(yaml).expect("parses");
	let report = audit::audit_file(&file, &[]);
	let mut names: Vec<String> = report
		.findings
		.iter()
		.filter(|f| f.service == "app" && f.check == "secret_in_environment")
		.filter_map(|f| {
			f.reason
				.strip_prefix("environment: ")
				.and_then(|rest| rest.split(' ').next())
		})
		.map(str::to_owned)
		.collect();
	names.sort();
	names
}

/// A compose file with one service `app` whose `environment:` is `env`, given
/// as YAML lines indented to six spaces.
pub(super) fn app_with_env(env: &str) -> String {
	format!("services:\n  app:\n    image: alpine:3.20\n    environment:\n{env}")
}

#[test]
fn duration_identifier_and_public_names_stay_silent() {
	let yaml = app_with_env(
		r#"      ACCESS_TOKEN_TTL: "900"
      REFRESH_TOKEN_TTL: 7d
      SESSION_KEY_LIFETIME: "1.5h"
      TOKEN_EXPIRY: ""
      accessTokenTtl: 15m
      ACCESS_KEY_ID: k1
      AWS_ACCESS_KEY_ID: AKIAEXAMPLE
      TURNSTILE_SITE_KEY: x
      NEXT_PUBLIC_API_KEY: x
      STRIPE_PUBLISHABLE_KEY: x
      NEXT_PUBLIC_GOOGLE_MAPS_API_KEY: AIzaEXAMPLE
"#,
	);
	assert_eq!(flagged_names(&yaml), Vec::<String>::new());
}

#[test]
fn secret_named_by_own_secrets_list_stays_silent() {
	// Short form: the value is the source of an entry of this service.
	let short = r#"services:
  app:
    image: alpine:3.20
    environment:
      APP_KEY_SECRET: app_key
    secrets:
      - app_key
secrets:
  app_key:
    file: ./app_key.txt
"#;
	assert_eq!(flagged_names(short), Vec::<String>::new());

	// Long form: the values are the source and the target of entries.
	let long = r#"services:
  app:
    image: alpine:3.20
    environment:
      SOURCE_SECRET: a
      TARGET_SECRET: b
    secrets:
      - source: a
        target: b
secrets:
  a:
    file: ./a.txt
  b:
    file: ./b.txt
"#;
	assert_eq!(flagged_names(long), Vec::<String>::new());
}

#[test]
fn duration_names_with_a_non_duration_value_are_reported() {
	let cases = [
		("ACCESS_TOKEN_TTL: hunter2", "ACCESS_TOKEN_TTL"),
		(r#"ACCESS_TOKEN_TTL: "9.0.0""#, "ACCESS_TOKEN_TTL"),
		(r#"ACCESS_TOKEN_TTL: ".""#, "ACCESS_TOKEN_TTL"),
		("ACCESS_TOKEN_TTL: 15years", "ACCESS_TOKEN_TTL"),
		(r#"TTL_TOKEN: "900""#, "TTL_TOKEN"),
	];
	for (line, name) in cases {
		let yaml = app_with_env(&format!("      {line}\n"));
		assert_eq!(flagged_names(&yaml), vec![name.to_string()], "line: {line}");
	}
}

#[test]
fn identifier_names_that_hold_a_credential_are_reported() {
	let yaml = app_with_env(
		r#"      VAULT_SECRET_ID: x
      TOKEN_ID: x
      SECRET_KEY_ID: x
      ACCESS_KEY: x
"#,
	);
	assert_eq!(
		flagged_names(&yaml),
		vec!["ACCESS_KEY", "SECRET_KEY_ID", "TOKEN_ID", "VAULT_SECRET_ID"]
	);
}

#[test]
fn public_names_that_hold_a_password_or_secret_are_reported() {
	let yaml = app_with_env(
		r#"      NEXT_PUBLIC_SECRET: x
      PUBLIC_DB_PASSWORD: x
      SITE_KEY_BACKUP: x
"#,
	);
	assert_eq!(
		flagged_names(&yaml),
		vec![
			"NEXT_PUBLIC_SECRET",
			"PUBLIC_DB_PASSWORD",
			"SITE_KEY_BACKUP"
		]
	);
}

#[test]
fn secret_name_at_top_level_or_mounted_elsewhere_is_reported() {
	// Declared at the top level only: this service does not mount it.
	let top_level_only = r#"services:
  app:
    image: alpine:3.20
    environment:
      APP_KEY_SECRET: app_key
secrets:
  app_key:
    file: ./app_key.txt
"#;
	assert_eq!(flagged_names(top_level_only), vec!["APP_KEY_SECRET"]);

	// Mounted by another service only: still not this service's own list.
	let mounted_elsewhere = r#"services:
  app:
    image: alpine:3.20
    environment:
      APP_KEY_SECRET: app_key
  other:
    image: alpine:3.20
    secrets:
      - app_key
secrets:
  app_key:
    file: ./app_key.txt
"#;
	assert_eq!(flagged_names(mounted_elsewhere), vec!["APP_KEY_SECRET"]);

	// The value differs only in case from the secret's name.
	let case_differs = r#"services:
  app:
    image: alpine:3.20
    environment:
      APP_KEY_SECRET: App_Key
    secrets:
      - app_key
secrets:
  app_key:
    file: ./app_key.txt
"#;
	assert_eq!(flagged_names(case_differs), vec!["APP_KEY_SECRET"]);
}

#[test]
fn password_key_holding_a_mounted_secret_name_is_reported() {
	// Short form: the application reads the text `postgres` as the password.
	let short = r#"services:
  app:
    image: alpine:3.20
    environment:
      POSTGRES_PASSWORD: postgres
    secrets:
      - postgres
secrets:
  postgres:
    file: ./postgres.txt
"#;
	assert_eq!(flagged_names(short), vec!["POSTGRES_PASSWORD"]);

	// Long form: the value is the target of the entry.
	let long = r#"services:
  app:
    image: alpine:3.20
    environment:
      DB_PASSWORD: db_password
    secrets:
      - source: db_secret
        target: db_password
secrets:
  db_secret:
    file: ./db.txt
"#;
	assert_eq!(flagged_names(long), vec!["DB_PASSWORD"]);
}

#[test]
fn public_name_holding_a_private_value_is_reported() {
	let yaml = app_with_env(
		r#"      NEXT_PUBLIC_STRIPE_KEY: sk_live_EXAMPLE
      PUBLIC_KEY: "-----BEGIN PRIVATE KEY-----"
"#,
	);
	assert_eq!(
		flagged_names(&yaml),
		vec!["NEXT_PUBLIC_STRIPE_KEY", "PUBLIC_KEY"]
	);
	let pgp = app_with_env("      PUBLIC_KEY: \"-----BEGIN PGP PRIVATE KEY BLOCK-----\"\n");
	assert_eq!(flagged_names(&pgp), vec!["PUBLIC_KEY"]);
}

#[test]
fn every_private_value_prefix_is_reported_under_a_public_name() {
	for prefix in PRIVATE_VALUE_PREFIXES {
		let yaml = app_with_env(&format!("      NEXT_PUBLIC_API_KEY: \"{prefix}x1\"\n"));
		assert_eq!(
			flagged_names(&yaml),
			vec!["NEXT_PUBLIC_API_KEY"],
			"prefix: {prefix}"
		);
	}
}

/// The loop above reads the list itself; this one notices an entry that is gone.
#[test]
fn one_prefix_of_each_service_is_on_the_list() {
	for prefix in [
		"sk_",
		"rk_",
		"whsec_",
		"ghp_",
		"github_pat_",
		"glpat-",
		"glptt-",
		"glrt-",
		"xoxb-",
		"xoxe.",
		"xapp-",
		"shpat_",
		"shpss_",
		"dop_v1_",
		"doo_v1_",
		"SG.",
		"pypi-",
		"hf_",
		"npm_",
		"ya29.",
	] {
		assert!(PRIVATE_VALUE_PREFIXES.contains(&prefix), "prefix: {prefix}");
	}
}

#[test]
fn a_private_prefix_in_another_case_is_no_credential() {
	let yaml = app_with_env("      NEXT_PUBLIC_API_KEY: SK_live_x1\n");
	assert_eq!(flagged_names(&yaml), Vec::<String>::new());
}

#[test]
fn aws_key_id_and_jwt_under_public_or_identifier_names_stay_silent() {
	let yaml = app_with_env(
		"      AWS_ACCESS_KEY_ID: AKIAEXAMPLE\n      NEXT_PUBLIC_ANON_KEY: eyJhbGciOi\n",
	);
	assert_eq!(flagged_names(&yaml), Vec::<String>::new());
}

#[test]
fn public_names_with_a_token_are_reported() {
	let yaml = app_with_env(
		r#"      PUBLIC_TOKEN: x
      NEXT_PUBLIC_AUTH_TOKEN: x
      NEXT_PUBLIC_TOKEN: x
"#,
	);
	assert_eq!(
		flagged_names(&yaml),
		vec![
			"NEXT_PUBLIC_AUTH_TOKEN",
			"NEXT_PUBLIC_TOKEN",
			"PUBLIC_TOKEN"
		]
	);
}

#[test]
fn public_names_with_public_values_stay_silent() {
	let yaml = app_with_env(
		r#"      NEXT_PUBLIC_STRIPE_KEY: pk_live_EXAMPLE
      PUBLIC_KEY: "-----BEGIN PUBLIC KEY-----"
      SITE_KEY: skeleton
"#,
	);
	assert_eq!(flagged_names(&yaml), Vec::<String>::new());
}

#[test]
fn private_value_under_an_identifier_or_secret_name_is_reported() {
	// A private-shaped value is never exempt, whatever the name says.
	let private_under_id = app_with_env("      ACCESS_KEY_ID: sk_live_EXAMPLE\n");
	assert_eq!(flagged_names(&private_under_id), vec!["ACCESS_KEY_ID"]);

	let private_under_own_secret = r#"services:
  app:
    image: alpine:3.20
    environment:
      APP_KEY_SECRET: ghp_name
    secrets:
      - ghp_name
secrets:
  ghp_name:
    file: ./ghp_name.txt
"#;
	assert_eq!(
		flagged_names(private_under_own_secret),
		vec!["APP_KEY_SECRET"]
	);

	// An identifier that is not a private shape stays silent.
	let identifier = app_with_env("      ACCESS_KEY_ID: AKIAEXAMPLE\n");
	assert_eq!(flagged_names(&identifier), Vec::<String>::new());
}

#[test]
fn url_with_password_under_public_name_is_reported_once_without_the_value() {
	let yaml = app_with_env("      NEXT_PUBLIC_API_KEY: postgres://u:pw@db/x\n");
	let file = parse_str(&yaml).expect("parses");
	let report = audit::audit_file(&file, &[]);
	assert_eq!(flagged_names(&yaml), vec!["NEXT_PUBLIC_API_KEY"]);
	let reasons: Vec<&str> = report
		.findings
		.iter()
		.filter(|f| f.check == "secret_in_environment")
		.map(|f| f.reason.as_str())
		.collect();
	assert_eq!(
		reasons,
		vec!["environment: NEXT_PUBLIC_API_KEY holds a password in its URL; move it to secrets:"]
	);
	let mut out = Vec::new();
	render_json_to(&mut out, &report).expect("renders");
	assert!(
		!String::from_utf8_lossy(&out).contains("pw@"),
		"rendered output must not carry the password"
	);
}

#[test]
fn duration_name_with_a_secret_word_stays_silent_and_a_private_value_is_reported() {
	let silent = app_with_env("      DB_PASSWORD_TTL: \"900\"\n      API_TOKEN_TTL: \"900\"\n");
	assert_eq!(flagged_names(&silent), Vec::<String>::new());
	let private = app_with_env("      ACCESS_TOKEN_TTL: sk_live_EXAMPLE\n");
	assert_eq!(flagged_names(&private), vec!["ACCESS_TOKEN_TTL"]);
}

#[test]
fn token_name_equal_to_own_secret_stays_silent() {
	let yaml = "services:\n  app:\n    image: alpine:3.20\n    environment:\n      API_TOKEN: db\n    secrets:\n      - db\n";
	assert_eq!(flagged_names(yaml), Vec::<String>::new());
}

#[test]
fn password_key_holding_a_url_gives_exactly_one_finding() {
	let yaml = app_with_env("      DB_PASSWORD: postgres://u:pw@db/x\n");
	assert_eq!(flagged_names(&yaml), vec!["DB_PASSWORD"]);
	let file = parse_str(&yaml).expect("parses");
	let report = audit::audit_file(&file, &[]);
	let count = report
		.findings
		.iter()
		.filter(|f| f.service == "app" && f.check == "secret_in_environment")
		.count();
	assert_eq!(count, 1);
}

#[test]
fn identifier_key_holding_a_url_gives_one_finding_that_names_the_url() {
	let yaml = app_with_env("      ACCESS_KEY_ID: postgres://u:pw@db/x\n");
	let file = parse_str(&yaml).expect("parses");
	let report = audit::audit_file(&file, &[]);
	let reasons: Vec<&str> = report
		.findings
		.iter()
		.filter(|f| f.check == "secret_in_environment")
		.map(|f| f.reason.as_str())
		.collect();
	assert_eq!(reasons.len(), 1, "reasons: {reasons:?}");
	assert!(
		reasons[0].contains("ACCESS_KEY_ID"),
		"reason: {}",
		reasons[0]
	);
	assert!(reasons[0].contains("URL"), "reason: {}", reasons[0]);
	let mut out = Vec::new();
	render_json_to(&mut out, &report).expect("renders");
	assert!(!String::from_utf8_lossy(&out).contains("pw@"));
}

#[test]
fn duration_units_under_a_token_ttl_name_stay_silent() {
	for value in ["500ms", "30s", "2w"] {
		let yaml = app_with_env(&format!("      ACCESS_TOKEN_TTL: {value}\n"));
		assert_eq!(flagged_names(&yaml), Vec::<String>::new(), "value {value}");
	}
}

#[test]
fn empty_or_other_value_under_own_secret_name_is_reported() {
	let empty = "services:\n  app:\n    image: alpine:3.20\n    environment:\n      APP_KEY_SECRET: \"\"\n    secrets:\n      - app_key\n";
	assert_eq!(flagged_names(empty), vec!["APP_KEY_SECRET"]);
	let other = "services:\n  app:\n    image: alpine:3.20\n    environment:\n      APP_KEY_SECRET: app_key_extra\n    secrets:\n      - app_key\n";
	assert_eq!(flagged_names(other), vec!["APP_KEY_SECRET"]);
}

#[test]
fn key_id_with_a_password_segment_is_reported() {
	let yaml = app_with_env("      DB_PASSWORD_KEY_ID: hunter2\n");
	assert_eq!(flagged_names(&yaml), vec!["DB_PASSWORD_KEY_ID"]);
}

#[test]
fn public_name_that_contradicts_itself_is_reported() {
	for name in [
		"NEXT_PUBLIC_WALLET_PRIVATE_KEY",
		"NEXT_PUBLIC_SUPABASE_SERVICE_ROLE_KEY",
		"NEXT_PUBLIC_ADMIN_KEY",
		"NEXT_PUBLIC_MASTER_KEY",
		"NON_PUBLIC_API_KEY",
		"PUBLIC_ROOT_KEY",
		"notPublicApiKey",
		"NEXT_PUBLIC_ROLE_KEY",
		"ADMIN_SITE_KEY",
	] {
		let yaml = app_with_env(&format!("      {name}: k1\n"));
		assert_eq!(flagged_names(&yaml), vec![name], "name {name}");
	}
}

#[test]
fn public_or_identifier_names_with_a_plain_value_stay_silent() {
	let yaml = app_with_env(
		"      NEXT_PUBLIC_API_KEY: k1\n      TURNSTILE_SITE_KEY: k1\n      STRIPE_PUBLISHABLE_KEY: k1\n      PRIVATE_KEY_ID: k1\n",
	);
	assert_eq!(flagged_names(&yaml), Vec::<String>::new());
}

#[test]
fn ttl_with_a_bare_dot_number_is_reported() {
	for value in [".5", "1."] {
		let yaml = app_with_env(&format!("      ACCESS_TOKEN_TTL: \"{value}\"\n"));
		assert_eq!(
			flagged_names(&yaml),
			vec!["ACCESS_TOKEN_TTL"],
			"value {value}"
		);
	}
}
