//! Reloads and generated names: a config read back, markers that are not
//! ours, job attachments, and the scale of the proxy.

use super::add_proxies;
use super::mod_tests::{load, load_err, network_names, text, ONE_SERVICE};
use crate::compose::types::ComposeFile;
use crate::parse_str;

fn as_config_output(file: &mut ComposeFile) {
	for cfg in file.configs.values_mut() {
		cfg.content = Some(crate::compose::types::REDACTED_PLACEHOLDER.to_string());
	}
	for (key, net) in file.networks.iter_mut() {
		let net = net.get_or_insert_with(Default::default);
		net.name = Some(format!("project_{key}"));
	}
}
#[test]
fn a_config_output_read_again_is_accepted_as_the_generated_file() {
	let mut file = load(ONE_SERVICE);
	as_config_output(&mut file);
	add_proxies(&mut file).unwrap();
	assert_eq!(
		file.configs["egress-app"].content.as_deref(),
		Some("podup-egress 2\nlisten 3128\nallow example.com 443\n")
	);
	assert!(file.networks["egress-in-app"]
		.as_ref()
		.unwrap()
		.name
		.is_none());
}
#[test]
fn a_real_change_inside_a_config_output_is_still_refused() {
	let mut file = load(ONE_SERVICE);
	as_config_output(&mut file);
	file.networks["egress-in-app"].as_mut().unwrap().internal = None;
	let err = add_proxies(&mut file).unwrap_err().to_string();
	assert!(err.contains("egress-in-app"), "{err}");
}
#[test]
fn the_proxy_carries_no_replica_count_so_scaling_the_service_leaves_one_proxy() {
	let file = load(ONE_SERVICE);
	assert!(file.services["app-egress"].scale.is_none());
	assert!(file.services["app"].scale.is_none());
}
#[test]
fn an_orphaned_marker_is_refused_and_the_model_is_unchanged() {
	let mut file = parse_str(
		"services:
  app:
    image: x
    networks: [inside]
  ghost:
    image: x
    x-podup-egress-proxy: [1]
networks:
  inside:
    internal: true
",
	)
	.unwrap();
	crate::compose::normalize_default_network(&mut file);
	let before = text(&file);
	assert!(add_proxies(&mut file).is_err());
	assert_eq!(text(&file), before);
}
#[test]
fn a_marker_on_a_service_that_is_not_its_proxy_is_refused() {
	let mut file = parse_str(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
  other:
    image: x
    x-podup-egress-proxy: app
networks:
  inside:
    internal: true
",
	)
	.unwrap();
	crate::compose::normalize_default_network(&mut file);
	let err = add_proxies(&mut file).unwrap_err().to_string();
	assert!(err.contains("'other'"), "{err}");
}
#[test]
fn a_job_cannot_join_a_generated_network() {
	let yaml = format!(
		"{ONE_SERVICE}jobs:\n  backup:\n    image: x\n    networks: [egress-in-app]\n    triggers: {{manual: true}}\n"
	);
	let mut file = parse_str(&yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	let err = add_proxies(&mut file).unwrap_err().to_string();
	assert!(err.contains("backup"), "{err}");
}

pub(super) fn env_value(
	file: &crate::compose::types::ComposeFile,
	service: &str,
	key: &str,
) -> Option<String> {
	match &file.services[service].environment {
		crate::compose::types::EnvVars::List(entries) => entries
			.iter()
			.find_map(|entry| entry.strip_prefix(&format!("{key}=")).map(str::to_string)),
		_ => None,
	}
}

/// Set one variable of an environment written as a list, replacing its entry.
fn set_var(file: &mut ComposeFile, service: &str, key: &str, value: &str) {
	let crate::compose::types::EnvVars::List(entries) =
		&mut file.services.get_mut(service).unwrap().environment
	else {
		panic!("the environment is a list in these tests");
	};
	entries.retain(|e| !e.starts_with(&format!("{key}=")));
	entries.push(format!("{key}={value}"));
}

const AUTHOR_NO_PROXY: &str = "localhost,127.0.0.1,::1,corp.internal";

pub(super) fn with_app_env(env: &str) -> ComposeFile {
	load(&format!(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    environment:\n      - {env}\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n"
	))
}

#[test]
fn an_authors_own_no_proxy_survives_a_second_load_byte_for_byte() {
	let mut file = with_app_env(&format!("NO_PROXY={AUTHOR_NO_PROXY}"));
	add_proxies(&mut file).unwrap();
	assert_eq!(
		env_value(&file, "app", "NO_PROXY").as_deref(),
		Some(AUTHOR_NO_PROXY)
	);
}

#[test]
fn an_author_value_equal_to_the_generated_base_is_kept_across_reloads() {
	let mut file = with_app_env("NO_PROXY=localhost,127.0.0.1,::1");
	add_proxies(&mut file).unwrap();
	add_proxies(&mut file).unwrap();
	assert_eq!(
		env_value(&file, "app", "NO_PROXY").as_deref(),
		Some("localhost,127.0.0.1,::1")
	);
}

#[test]
fn an_empty_author_no_proxy_is_kept_across_reloads() {
	let mut file = with_app_env("NO_PROXY=");
	add_proxies(&mut file).unwrap();
	add_proxies(&mut file).unwrap();
	assert_eq!(env_value(&file, "app", "NO_PROXY").as_deref(), Some(""));
}

#[test]
fn an_author_lowercase_no_proxy_is_kept_and_the_generated_upper_one_is_regenerated() {
	let mut file = with_app_env(&format!("no_proxy={AUTHOR_NO_PROXY}"));
	add_proxies(&mut file).unwrap();
	add_proxies(&mut file).unwrap();
	assert_eq!(
		env_value(&file, "app", "no_proxy").as_deref(),
		Some(AUTHOR_NO_PROXY)
	);
	assert_eq!(
		env_value(&file, "app", "NO_PROXY").as_deref(),
		Some("localhost,127.0.0.1,::1")
	);
}

#[test]
fn a_generated_no_proxy_with_the_author_rest_put_back_exactly_is_restored() {
	let mut file = load(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert_eq!(
		env_value(&file, "app", "NO_PROXY").as_deref(),
		Some("localhost,127.0.0.1,::1")
	);
	set_var(
		&mut file,
		"app",
		"NO_PROXY",
		"localhost,127.0.0.1,::1,corp.internal",
	);
	add_proxies(&mut file).unwrap();
	assert_eq!(
		env_value(&file, "app", "NO_PROXY").as_deref(),
		Some("corp.internal")
	);
}

#[test]
fn a_value_that_only_starts_with_the_generated_text_is_left_alone() {
	let mut file = load(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	set_var(&mut file, "app", "NO_PROXY", "localhost,127.0.0.1,::1x");
	add_proxies(&mut file).unwrap();
	assert_eq!(
		env_value(&file, "app", "NO_PROXY").as_deref(),
		Some("localhost,127.0.0.1,::1x")
	);
}

#[test]
fn an_edited_no_proxy_is_kept_when_the_generated_proxy_is_detached() {
	let mut file = load(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    environment:\n      - NO_PROXY=custom.example\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert_eq!(
		env_value(&file, "app", "NO_PROXY").as_deref(),
		Some("custom.example")
	);
	add_proxies(&mut file).unwrap();
	assert_eq!(
		env_value(&file, "app", "NO_PROXY").as_deref(),
		Some("custom.example")
	);
}

#[test]
fn an_owner_listed_on_its_own_outbound_network_is_refused_on_first_load() {
	let yaml = "services:\n  app:\n    image: x\n    networks: [inside, egress-out-app]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n";
	let mut file = crate::parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	let err = add_proxies(&mut file)
		.expect_err("the owner may not join its outbound network")
		.to_string();
	assert!(err.contains("'app'"), "{err}");
}

pub(super) const APP_INSIDE: &str = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n";

fn env_list(file: &ComposeFile, service: &str) -> Vec<String> {
	match &file.services[service].environment {
		crate::compose::types::EnvVars::List(entries) => entries.clone(),
		_ => panic!("the environment is a list in this test"),
	}
}

#[test]
fn two_owners_on_one_network_list_each_other_in_no_proxy() {
	let file = load(
		"services:\n  a:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n  b:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.org\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert_eq!(
		env_value(&file, "a", "NO_PROXY").as_deref(),
		Some("localhost,127.0.0.1,::1,b")
	);
	assert_eq!(
		env_value(&file, "b", "NO_PROXY").as_deref(),
		Some("localhost,127.0.0.1,::1,a")
	);
}

#[test]
fn a_bare_proxy_variable_is_neither_overwritten_nor_removed() {
	let mut file = with_app_env("HTTP_PROXY");
	add_proxies(&mut file).unwrap();
	add_proxies(&mut file).unwrap();
	let env = env_list(&file, "app");
	assert!(env.iter().any(|e| e == "HTTP_PROXY"), "{env:?}");
	assert!(!env.iter().any(|e| e.starts_with("HTTP_PROXY=")), "{env:?}");
}

#[test]
fn a_map_form_network_entry_keeps_its_aliases_across_reloads() {
	let mut file = load(
		"services:\n  app:\n    image: x\n    networks:\n      inside:\n        aliases: [a]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	add_proxies(&mut file).unwrap();
	let crate::compose::types::ServiceNetworks::Map(map) = &file.services["app"].networks else {
		panic!("the map form is kept");
	};
	assert_eq!(
		map["inside"].as_ref().unwrap().aliases.as_deref(),
		Some(&["a".to_string()][..])
	);
	assert!(map.contains_key("egress-in-app"));
}

#[test]
fn a_map_form_depends_on_keeps_the_author_entry_across_reloads() {
	let mut file = load(
		"services:\n  db:\n    image: x\n  app:\n    image: x\n    networks: [inside]\n    depends_on:\n      db:\n        condition: service_healthy\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	add_proxies(&mut file).unwrap();
	let crate::compose::types::DependsOn::Map(map) = &file.services["app"].depends_on else {
		panic!("the map form is kept");
	};
	assert!(
		map.contains_key("db"),
		"{:?}",
		map.keys().collect::<Vec<_>>()
	);
	assert!(
		map.contains_key("app-egress"),
		"the owner keeps its proxy dependency"
	);
	assert_eq!(
		map["db"].condition,
		crate::compose::types::ServiceCondition::ServiceHealthy
	);
}

#[test]
fn a_map_form_environment_keeps_its_form_and_the_author_rest() {
	let mut file = load(APP_INSIDE);
	let crate::compose::types::EnvVars::List(entries) =
		file.services.get_mut("app").unwrap().environment.clone()
	else {
		panic!("the environment is a list here");
	};
	let mut map = indexmap::IndexMap::new();
	for entry in entries {
		if let Some((k, v)) = entry.split_once('=') {
			map.insert(
				k.to_string(),
				Some(serde_yaml::Value::String(v.to_string())),
			);
		}
	}
	map.insert(
		"NO_PROXY".to_string(),
		Some(serde_yaml::Value::String(
			"localhost,127.0.0.1,::1,corp.internal".to_string(),
		)),
	);
	file.services.get_mut("app").unwrap().environment = crate::compose::types::EnvVars::Map(map);
	add_proxies(&mut file).unwrap();
	let crate::compose::types::EnvVars::Map(after) = &file.services["app"].environment else {
		panic!("the map form is kept");
	};
	assert_eq!(
		after["NO_PROXY"].as_ref().and_then(|v| v.as_str()),
		Some("corp.internal")
	);
}

#[test]
fn a_marked_proxy_whose_owner_lost_its_declaration_is_refused_and_nothing_changes() {
	let mut file = load(APP_INSIDE);
	file.services.get_mut("app").unwrap().egress = None;
	let before = file.services.len();
	let err = add_proxies(&mut file)
		.expect_err("the marked proxy has no declaration")
		.to_string();
	assert!(err.contains("no longer declares x-podup-egress"), "{err}");
	assert_eq!(file.services.len(), before);
	assert!(file.services.contains_key("app-egress"));
}

#[test]
fn a_user_config_with_the_rules_name_is_refused() {
	let err = load_err(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\nconfigs:\n  egress-app:\n    content: mine\n",
	);
	assert!(
		err.contains("is not generated by podup, or differs from it"),
		"{err}"
	);
}

#[test]
fn a_user_service_named_like_a_generated_network_prefix_is_refused() {
	let err = load_err(
		"services:\n  egress-in:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert!(err.contains("egress-in"), "{err}");
}

#[test]
fn an_owner_still_on_its_generated_network_without_its_proxy_is_refused() {
	let mut file = load(APP_INSIDE);
	file.services.shift_remove("app-egress");
	let err = add_proxies(&mut file)
		.expect_err("the owner is attached to its network")
		.to_string();
	assert!(err.contains("egress-in-app"), "{err}");
}

#[test]
fn a_user_network_with_the_generated_outbound_name_is_refused() {
	let err = load_err(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n  egress-out-app:\n    internal: true\n",
	);
	assert!(err.contains("egress-out-app"), "{err}");
}

#[test]
fn a_step_declaring_a_list_under_a_service_without_one_is_refused() {
	let err = load_err(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    pre_start:\n      - image: y\n        x-podup-egress:\n          - host: other.example\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert!(
		err.contains("init step") || err.contains("pre_start"),
		"{err}"
	);
}

#[test]
fn detach_leaves_absent_networks_and_depends_on_absent() {
	let mut file = parse_str("services:\n  app:\n    image: x\n").unwrap();
	let svc = file.services.get_mut("app").unwrap();
	let added = super::service::attach(
		svc,
		"app-egress",
		"egress-in-app",
		"http://app-egress:3128",
		&[],
		true,
	);
	super::service::detach(svc, "app-egress", "egress-in-app", &added);
	assert!(
		matches!(svc.networks, crate::compose::types::ServiceNetworks::Empty),
		"{:?}",
		svc.networks
	);
	assert!(
		matches!(svc.depends_on, crate::compose::types::DependsOn::Empty),
		"{:?}",
		svc.depends_on
	);
}

#[test]
fn two_reloads_in_a_row_are_byte_identical() {
	let mut file = with_app_env("NO_PROXY=localhost,127.0.0.1,::1,corp.internal");
	let once = serde_yaml::to_string(&file).unwrap();
	add_proxies(&mut file).unwrap();
	let twice = serde_yaml::to_string(&file).unwrap();
	add_proxies(&mut file).unwrap();
	assert_eq!(once, twice);
	assert_eq!(serde_yaml::to_string(&file).unwrap(), twice);
}

#[test]
/// Documented in docs/egress.md: a rendered file loaded again keeps the generated
/// peer list where it was, so a service that joins the network later is not in the
/// direct list. The owner still has no direct route: its networks are internal only.
fn a_peer_added_after_the_first_load_keeps_the_old_no_proxy_list_and_no_direct_route() {
	let mut file = load(ONE_SERVICE);
	let db = parse_str("services:\n  db:\n    image: x\n    networks: [inside]\n")
		.unwrap()
		.services
		.shift_remove("db")
		.unwrap();
	file.services.insert("db".to_string(), db);
	add_proxies(&mut file).unwrap();
	assert_eq!(
		env_value(&file, "app", "NO_PROXY").as_deref(),
		Some("localhost,127.0.0.1,::1")
	);
	for net in network_names(&file.services["app"]) {
		assert_eq!(
			file.networks[net.as_str()]
				.as_ref()
				.and_then(|cfg| cfg.internal),
			Some(true),
			"{net} must be internal"
		);
	}
}

#[test]
fn an_authors_required_false_on_the_proxy_dependency_survives_a_reload() {
	let mut file = load(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    depends_on:\n      app-egress:\n        condition: service_started\n        restart: true\n        required: false\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	add_proxies(&mut file).unwrap();
	let crate::compose::types::DependsOn::Map(map) = &file.services["app"].depends_on else {
		panic!("the dependencies are a map");
	};
	assert_eq!(map["app-egress"].required, Some(false));
}
