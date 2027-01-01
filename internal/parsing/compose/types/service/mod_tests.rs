//! Unit tests for the service-level `x-podman-autoupdate` extension and for
//! the pull-policy fields a service declares.

use super::{AutoUpdate, EgressRule, Service, X_PODMAN_AUTOUPDATE};
use indexmap::IndexMap;

fn parse_service(yaml: &str) -> Service {
	let file: crate::compose::types::ComposeFile =
		serde_yaml::from_str(yaml).unwrap_or_else(|e| panic!("failed to parse yaml: {e}\n{yaml}"));
	file.services
		.into_values()
		.next()
		.expect("expected at least one service in the yaml")
}

#[test]
fn x_podman_autoupdate_parses_registry_and_local() {
	for (raw, want) in [
		("registry", AutoUpdate::Registry),
		("local", AutoUpdate::Local),
	] {
		let yaml = format!("services:\n  web:\n    image: x\n    {X_PODMAN_AUTOUPDATE}: {raw}\n");
		let svc = parse_service(&yaml);
		assert_eq!(svc.podman_autoupdate().unwrap(), Some(want), "{raw}");

		let round_tripped = serde_yaml::to_string(&svc).unwrap();
		assert!(
			round_tripped.contains(X_PODMAN_AUTOUPDATE),
			"{round_tripped}"
		);
		assert!(
			round_tripped.contains(raw),
			"value {raw} did not survive a round trip: {round_tripped}"
		);
	}
}

#[test]
fn x_podman_autoupdate_rejects_any_other_value_naming_the_allowed_ones() {
	let yaml = format!("services:\n  web:\n    image: x\n    {X_PODMAN_AUTOUPDATE}: always\n");
	let svc = parse_service(&yaml);
	let err = svc
		.podman_autoupdate()
		.expect_err("always must not be accepted");
	assert!(
		err.contains("always"),
		"the offending value must be named in the error: {err}"
	);
	assert!(
		err.contains("registry") && err.contains("local"),
		"the allowed spellings must both be named in the error: {err}"
	);

	// A non-string value lives in `unknown` as a typed YAML value; the accessor
	// is what rejects it, naming the key and the two allowed spellings.
	let yaml = format!("services:\n  web:\n    image: x\n    {X_PODMAN_AUTOUPDATE}: 1\n");
	let svc = parse_service(&yaml);
	let err = svc
		.podman_autoupdate()
		.expect_err("a non-string value must be rejected at access time");
	let msg = err.to_string();
	assert!(
		msg.contains(X_PODMAN_AUTOUPDATE),
		"a non-string value must surface a message naming the key: {msg}"
	);
	assert!(
		msg.contains("registry") && msg.contains("local"),
		"the non-string error must also name the allowed spellings: {msg}"
	);
}

#[test]
fn x_podman_autoupdate_is_absent_by_default() {
	let svc: Service = serde_yaml::from_str("{image: x}").unwrap();
	assert_eq!(svc.podman_autoupdate().unwrap(), None);
}

#[test]
fn x_podman_autoupdate_skips_the_unknown_key_diagnostic() {
	// The diagnostics pass skips any captured key starting with `x-`, so the
	// extension is invisible to it. The key still lands in `unknown` because
	// the typed Service struct has no field for it, that is how the accessor
	// reads it, but no "unknown key" warning is emitted for it.
	let yaml = format!("services:\n  web:\n    image: x\n    {X_PODMAN_AUTOUPDATE}: registry\n");
	let svc = parse_service(&yaml);
	let diagnostics = crate::compose::diagnostics::collect(&crate::compose::types::ComposeFile {
		services: std::iter::once(("web".to_string(), svc)).collect(),
		..crate::compose::types::ComposeFile::default()
	});
	let unknown_warnings: Vec<&String> = diagnostics
		.iter()
		.filter(|w| w.contains(X_PODMAN_AUTOUPDATE))
		.collect();
	assert!(
		unknown_warnings.is_empty(),
		"x- extensions must not trigger the unknown-key diagnostic: {unknown_warnings:?}"
	);
}

/// The key round-trips through `config`: it lands in `unknown` only because
/// there is no typed field, but re-serializing the service keeps it. A dropped
/// extension would make `config` output that no longer does what the input
/// did.
#[test]
fn x_podman_autoupdate_survives_a_round_trip() {
	let yaml = format!("services:\n  web:\n    image: x\n    {X_PODMAN_AUTOUPDATE}: registry\n");
	let svc = parse_service(&yaml);
	let out = serde_yaml::to_string(&svc).unwrap();
	assert!(out.contains(X_PODMAN_AUTOUPDATE), "{out}");
	assert!(out.contains("registry"), "{out}");
}

/// Constructing an `unknown` map by hand and reading it through the accessor
/// must work, that path is what the integration tests use when they build a
/// service without round-tripping through YAML.
#[test]
fn x_podman_autoupdate_reads_from_a_hand_built_unknown_map() {
	let mut unknown: IndexMap<String, serde_yaml::Value> = IndexMap::new();
	unknown.insert(
		X_PODMAN_AUTOUPDATE.to_string(),
		serde_yaml::Value::String("local".to_string()),
	);
	let svc = Service {
		image: Some("x".to_string()),
		unknown,
		..Service::default()
	};
	assert_eq!(svc.podman_autoupdate().unwrap(), Some(AutoUpdate::Local));
}

#[test]
fn auto_update_as_str_matches_podman_spelling() {
	assert_eq!(AutoUpdate::Registry.as_str(), "registry");
	assert_eq!(AutoUpdate::Local.as_str(), "local");
}

/// The policy and extension interval retain their YAML strings so the
/// resolver can validate their syntax before mapping time policies to newer.
#[test]
fn pull_policy_and_pull_refresh_after_are_read_from_the_yaml() {
	let svc = parse_service(
		"services:\n  web:\n    image: x\n    pull_policy: refresh\n    pull_refresh_after: 24h\n",
	);
	assert_eq!(svc.pull_policy.as_deref(), Some("refresh"));
	assert_eq!(svc.pull_refresh_after.as_deref(), Some("24h"));
}

/// A service that declares no `pull_refresh_after:` has none, and the field
/// round-trips through `config` when it does: a dropped field would make the
/// `config` output no longer do what the input did.
#[test]
fn pull_refresh_after_is_absent_by_default_and_round_trips() {
	let svc: Service = serde_yaml::from_str("{image: x}").unwrap();
	assert_eq!(svc.pull_refresh_after, None);

	let svc = parse_service("services:\n  web:\n    image: x\n    pull_refresh_after: 1h30m\n");
	assert_eq!(svc.pull_refresh_after.as_deref(), Some("1h30m"));
	// The key is a modelled field, not a captured unknown one: a key that
	// fell through to `unknown` would round-trip just as well, and the
	// diagnostics pass would warn about a field podup understands.
	assert!(
		!svc.unknown.contains_key("pull_refresh_after"),
		"the key must be read as a field, not captured as unknown: {:?}",
		svc.unknown
	);
	let out = serde_yaml::to_string(&svc).unwrap();
	assert!(out.contains("pull_refresh_after:"), "{out}");
	assert!(out.contains("1h30m"), "{out}");
}

#[test]
fn the_profile_key_is_parsed_and_round_trips() {
	let yaml = "services:\n  web:\n    image: x\n    x-podup-profile: hardened\n";
	let svc = parse_service(yaml);
	assert_eq!(svc.profile.as_deref(), Some("hardened"));
	let rendered = serde_yaml::to_string(&svc).unwrap();
	assert!(rendered.contains("x-podup-profile: hardened"), "{rendered}");
	// The key is a typed field, so it is not captured as an unknown key.
	assert!(
		!svc.unknown.contains_key("x-podup-profile"),
		"{:?}",
		svc.unknown
	);
}

#[test]
fn the_fill_metadata_is_never_serialized() {
	let mut svc = parse_service("services:\n  web:\n    image: x\n");
	svc.profile_filled
		.push(("read_only".to_string(), "true".to_string()));
	let rendered = serde_yaml::to_string(&svc).unwrap();
	assert!(!rendered.contains("read_only"), "{rendered}");
	assert!(!rendered.contains("profile_filled"), "{rendered}");
}

/// `x-podup-egress:` reads a host entry, a host entry with ports, and a `tcp:`
/// entry into typed rules, in the order written.
#[test]
fn x_podup_egress_parses_host_ports_and_tcp_entries() {
	let svc = parse_service(
		"services:\n  web:\n    image: x\n    x-podup-egress:\n      - host: api.example.com\n      - host: db.example.com\n        ports: [5432, 6432]\n      - tcp: cache.example.com:6379\n",
	);
	assert_eq!(
		svc.egress,
		Some(vec![
			EgressRule {
				host: Some("api.example.com".to_string()),
				ports: vec![],
				tcp: None,
				private: false,
			},
			EgressRule {
				host: Some("db.example.com".to_string()),
				ports: vec![5432, 6432],
				tcp: None,
				private: false,
			},
			EgressRule {
				host: None,
				ports: vec![],
				tcp: Some("cache.example.com:6379".to_string()),
				private: false,
			},
		])
	);
}

/// Serializing an egress list and parsing it again gives the same rules, and
/// the empty fields of each entry are not written out.
#[test]
fn x_podup_egress_survives_a_round_trip() {
	let svc = parse_service(
		"services:\n  web:\n    image: x\n    x-podup-egress:\n      - host: db.example.com\n        ports: [5432]\n      - tcp: cache.example.com:6379\n",
	);
	let out = serde_yaml::to_string(&svc).unwrap();
	assert!(out.contains("x-podup-egress:"), "{out}");
	assert!(!out.contains("tcp: null"), "{out}");
	assert!(!out.contains("ports: []"), "{out}");

	let again: Service = serde_yaml::from_str(&out).unwrap();
	assert_eq!(again.egress, svc.egress, "{out}");
}

/// An unknown key inside an egress entry is a parse error, not a silently
/// ignored field.
#[test]
fn x_podup_egress_rejects_an_unknown_key_inside_an_entry() {
	let result: Result<Service, _> =
		serde_yaml::from_str("{image: x, x-podup-egress: [{host: a.example.com, port: [443]}]}");
	assert!(
		result.is_err(),
		"an unknown key in an egress entry must fail"
	);
}

/// A service without `x-podup-egress:` has no egress list.
#[test]
fn x_podup_egress_is_absent_by_default() {
	let svc: Service = serde_yaml::from_str("{image: x}").unwrap();
	assert_eq!(svc.egress, None);
}

#[test]
fn a_null_egress_body_is_no_declaration() {
	let svc: Service = serde_yaml::from_str("{image: x, x-podup-egress: null}").unwrap();
	assert_eq!(svc.egress, None);
}

#[test]
fn a_map_in_place_of_the_list_is_refused() {
	let result: Result<Service, _> =
		serde_yaml::from_str("{image: x, x-podup-egress: {host: a.example.com}}");
	let err = result.expect_err("the body is a map").to_string();
	assert!(err.contains("sequence"), "{err}");
}

#[test]
fn memory_keys_accept_a_yaml_number_as_bytes() {
	let svc = parse_service(
		"services:\n  web:\n    image: x\n    mem_limit: 512\n    memswap_limit: 1024\n    mem_reservation: 256\n    shm_size: 65536\n",
	);
	assert_eq!(svc.mem_limit.as_deref(), Some("512"));
	assert_eq!(svc.memswap_limit.as_deref(), Some("1024"));
	assert_eq!(svc.mem_reservation.as_deref(), Some("256"));
	assert_eq!(svc.shm_size.as_deref(), Some("65536"));
	assert_eq!(crate::parsing::values::size::parse_memory("512"), Some(512));
}

#[test]
fn memory_keys_keep_size_strings_and_absence() {
	let svc = parse_service("services:\n  web:\n    image: x\n    mem_limit: 512m\n");
	assert_eq!(svc.mem_limit.as_deref(), Some("512m"));
	assert_eq!(svc.memswap_limit, None);
	assert_eq!(svc.mem_reservation, None);
	assert_eq!(svc.shm_size, None);
}

#[test]
fn a_memory_number_past_i64_max_keeps_its_digits() {
	let svc =
		parse_service("services:\n  web:\n    image: x\n    mem_limit: 9223372036854775808\n");
	assert_eq!(svc.mem_limit.as_deref(), Some("9223372036854775808"));
}

#[test]
fn a_negative_memswap_number_is_kept_as_its_text() {
	let svc = parse_service("services:\n  web:\n    image: x\n    memswap_limit: -1\n");
	assert_eq!(svc.memswap_limit.as_deref(), Some("-1"));
}

#[test]
fn a_null_memory_key_is_absent() {
	let svc = parse_service("services:\n  web:\n    image: x\n    mem_limit: null\n");
	assert_eq!(svc.mem_limit, None);
}

#[test]
fn a_boolean_memory_key_is_refused() {
	let parsed = serde_yaml::from_str::<crate::compose::types::ComposeFile>(
		"services:\n  web:\n    image: x\n    mem_limit: true\n",
	);
	assert!(parsed.is_err(), "a boolean is not a memory size");
}

#[test]
fn a_memory_key_given_a_fraction_is_kept_as_the_text_of_the_number() {
	let svc = parse_service("services:\n  web:\n    image: x\n    mem_limit: 1.5\n");
	assert_eq!(svc.mem_limit.as_deref(), Some("1.5"));
}
