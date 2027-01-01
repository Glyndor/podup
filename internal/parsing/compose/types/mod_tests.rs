use super::{ComposeFile, REDACTED_PLACEHOLDER};
use crate::parse_str;

#[test]
fn redacts_inline_secret_and_config_content() {
	let yaml = r#"
secrets:
  inline_secret:
    content: super-secret-value
  file_secret:
    file: ./token.txt
configs:
  inline_config:
    content: embedded-config-body
  env_config:
    environment: CONFIG_FROM_ENV
"#;
	let mut file = parse_str(yaml).unwrap();
	file.redact_inline_content();

	assert_eq!(
		file.secrets["inline_secret"].content.as_deref(),
		Some("<redacted>")
	);
	// A `file:` source carries no embedded value, so nothing to redact.
	assert!(file.secrets["file_secret"].content.is_none());
	assert_eq!(
		file.secrets["file_secret"].file.as_deref(),
		Some("./token.txt")
	);

	assert_eq!(
		file.configs["inline_config"].content.as_deref(),
		Some("<redacted>")
	);
	// An `environment:` source names an env var; the value is not embedded.
	assert!(file.configs["env_config"].content.is_none());
	assert_eq!(
		file.configs["env_config"].environment.as_deref(),
		Some("CONFIG_FROM_ENV")
	);
}

/// A project whose service `app` declares the ingress filter, with the config
/// the loader generates for it. The config's content is written inline.
fn filter_config_file(declaring: &str, config_name: &str) -> ComposeFile {
	let yaml = format!(
		r#"
services:
  {declaring}:
    image: x
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: "127.0.0.1:8080"
configs:
  {config_name}:
    content: effective-policy-body
"#
	);
	parse_str(&yaml).unwrap()
}

#[test]
fn redaction_keeps_the_policy_podup_generated_for_a_declared_filter() {
	let dir = tempfile::tempdir().expect("a temporary directory");
	std::fs::write(
		dir.path().join("ingress.policy"),
		"podup-ingress 1\npublic-host www.example.com\n",
	)
	.expect("the policy is written");
	let mut file = parse_str(
		r#"
services:
  app:
    image: x
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: "127.0.0.1:8080"
"#,
	)
	.unwrap();
	crate::compose::normalize_default_network(&mut file);
	crate::compose::ingress::add_ingress(&mut file, dir.path()).unwrap();
	file.redact_inline_content();
	let kept = file.configs["ingress-app"]
		.content
		.as_deref()
		.unwrap_or_default();
	assert!(kept.starts_with("podup-ingress 1\n"), "{kept}");
	assert_ne!(kept, REDACTED_PLACEHOLDER);
}

#[test]
fn redaction_blanks_a_user_config_named_like_a_declared_filter() {
	let mut file = filter_config_file("app", "ingress-app");
	file.redact_inline_content();
	assert_eq!(
		file.configs["ingress-app"].content.as_deref(),
		Some(REDACTED_PLACEHOLDER),
		"a config the user wrote under the generated name is not podup's"
	);
}

#[test]
fn redaction_keeps_the_rules_podup_generated_for_a_declared_egress_proxy() {
	let mut file = parse_str(
		r#"
services:
  app:
    image: x
    x-podup-egress: [{host: api.example.com}]
"#,
	)
	.unwrap();
	crate::compose::normalize_default_network(&mut file);
	crate::compose::egress::add_proxies(&mut file).unwrap();
	file.redact_inline_content();
	let kept = file.configs["egress-app"]
		.content
		.as_deref()
		.unwrap_or_default();
	assert!(kept.starts_with("podup-egress "), "{kept}");
	assert_ne!(kept, REDACTED_PLACEHOLDER);
}

#[test]
fn redaction_blanks_a_user_config_named_like_a_declared_egress_proxy() {
	let mut file = parse_str(
		r#"
services:
  app:
    image: x
    x-podup-egress: [{host: api.example.com}]
  web:
    image: x
configs:
  egress-app:
    content: token=s3cret
  egress-web:
    content: written-by-the-user
"#,
	)
	.unwrap();
	file.redact_inline_content();
	assert_eq!(
		file.configs["egress-app"].content.as_deref(),
		Some(REDACTED_PLACEHOLDER),
		"a config the user wrote under the generated name is not podup's"
	);
	assert_eq!(
		file.configs["egress-web"].content.as_deref(),
		Some(REDACTED_PLACEHOLDER),
		"a config a service does not generate for stays blanked"
	);
}

#[test]
fn redaction_hides_a_config_named_like_a_filter_of_a_service_that_declares_nothing() {
	let mut file = parse_str(
		r#"
services:
  app:
    image: x
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: "127.0.0.1:8080"
  web:
    image: nginx
configs:
  ingress-web:
    content: web-config-body
"#,
	)
	.unwrap();
	file.redact_inline_content();
	assert_eq!(
		file.configs["ingress-web"].content.as_deref(),
		Some("<redacted>"),
		"`web` declares no filter, so no config is reserved for it"
	);
}

#[test]
fn redaction_hides_a_config_with_any_other_name() {
	let mut file = filter_config_file("app", "app-settings");
	file.redact_inline_content();
	assert_eq!(
		file.configs["app-settings"].content.as_deref(),
		Some("<redacted>"),
		"only the reserved `ingress-<owner>` name is kept"
	);
}

#[test]
fn redaction_hides_an_ingress_named_config_when_its_owner_does_not_declare_the_filter() {
	let mut file = filter_config_file("app", "ingress-app");
	file.services.get_mut("app").unwrap().ingress = None;
	file.redact_inline_content();
	assert_eq!(
		file.configs["ingress-app"].content.as_deref(),
		Some("<redacted>"),
		"`app` does not declare the filter, so its name is not reserved"
	);
}

#[test]
fn rendered_config_never_contains_inline_secret_value() {
	let yaml = r#"
secrets:
  db_password:
    content: hunter2-do-not-leak
"#;
	let mut file = parse_str(yaml).unwrap();
	file.redact_inline_content();
	let rendered = serde_yaml::to_string(&file).unwrap();
	assert!(!rendered.contains("hunter2-do-not-leak"));
	assert!(rendered.contains("<redacted>"));
}

#[test]
fn strip_ignored_unknown_keys_drops_non_extension_at_every_level() {
	// Unknown keys at the top level, in a service, a service sub-object
	// (deploy), a network, and a volume are all dropped, while `x-*` extension
	// keys at any level survive, so the rendered config agrees with the
	// diagnostics that flagged the rest as ignored.
	let yaml = r#"
bogus_top: 1
x-keep-top: ok
services:
  web:
    image: nginx
    bogus_svc: 2
    x-keep-svc: ok
    deploy:
      bogus_deploy: 3
networks:
  netA:
    bogus_net: 4
volumes:
  volA:
    bogus_vol: 5
"#;
	let mut file = parse_str(yaml).unwrap();
	file.strip_ignored_unknown_keys();
	let out = serde_yaml::to_string(&file).unwrap();
	for dropped in [
		"bogus_top",
		"bogus_svc",
		"bogus_deploy",
		"bogus_net",
		"bogus_vol",
	] {
		assert!(
			!out.contains(dropped),
			"{dropped} should be stripped: {out}"
		);
	}
	assert!(out.contains("x-keep-top"), "top x- kept: {out}");
	assert!(out.contains("x-keep-svc"), "svc x- kept: {out}");
}
