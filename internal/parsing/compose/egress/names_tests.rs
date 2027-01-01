//! Generated names and tampering: a changed proxy, network or service that is
//! not ours is refused before anything is written.

use super::add_proxies;
use super::mod_tests::{load, load_err, network_names, ONE_SERVICE};
use crate::compose::types::NetworkConfig;
use crate::compose::types::Service;
use crate::parse_str;

#[test]
fn a_tampered_marked_proxy_is_refused() {
	let mut file = load(ONE_SERVICE);
	file.services.get_mut("app-egress").unwrap().image = Some("evil:1".into());
	let err = add_proxies(&mut file).unwrap_err().to_string();
	assert!(err.contains("differs"), "{err}");
}

#[test]
fn a_tampered_internal_network_is_refused() {
	let mut file = load(ONE_SERVICE);
	file.networks["egress-in-app"] = Some(Default::default());
	let err = add_proxies(&mut file).unwrap_err().to_string();
	assert!(err.contains("egress-in-app"), "{err}");
}

#[test]
fn a_user_network_with_a_generated_name_is_refused() {
	let err = load_err(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
networks:
  inside:
    internal: true
  egress-in-app:
    internal: true
",
	);
	assert!(err.contains("'egress-in-app'"), "{err}");
}

#[test]
fn a_user_service_on_a_generated_network_is_refused() {
	let mut file = load(ONE_SERVICE);
	let intruder: Service = serde_yaml::from_str("image: x\nnetworks: [egress-in-app]\n").unwrap();
	file.services.insert("intruder".into(), intruder);
	let err = add_proxies(&mut file).unwrap_err().to_string();
	assert!(err.contains("intruder"), "{err}");
}

#[test]
fn web_out_web_and_in_web_keep_distinct_networks() {
	let file = load(
		"services:
  web:
    image: x
    networks: [w]
    x-podup-egress:
      - host: a.example
  out-web:
    image: x
    networks: [o]
    x-podup-egress:
      - host: b.example
  in-web:
    image: x
    networks: [i]
    x-podup-egress:
      - host: c.example
networks:
  w:
    internal: true
  o:
    internal: true
  i:
    internal: true
",
	);
	let generated: Vec<(&String, &Option<NetworkConfig>)> = file
		.networks
		.iter()
		.filter(|(name, _)| name.starts_with("egress-"))
		.collect();
	assert_eq!(generated.len(), 6, "{generated:?}");
	for (name, cfg) in generated {
		if name.starts_with("egress-in-") {
			assert_eq!(cfg.as_ref().and_then(|c| c.internal), Some(true), "{name}");
		} else {
			assert!(cfg.is_none(), "{name} must stay routed");
		}
	}
	assert_eq!(network_names(&file.services["web"]), ["w", "egress-in-web"]);
	assert_eq!(
		network_names(&file.services["out-web"]),
		["o", "egress-in-out-web"]
	);
}

#[test]
fn a_name_over_the_config_limit_is_refused_and_one_at_it_passes() {
	let owner = |len: usize| "a".repeat(len);
	let yaml = |name: &str| {
		format!(
			"services:\n  {name}:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n"
		)
	};
	let mut ok = parse_str(&yaml(&owner(121))).unwrap();
	crate::compose::normalize_default_network(&mut ok);
	add_proxies(&mut ok).expect("a name of 121 characters makes the config name 128 and fits");
	let mut long = parse_str(&yaml(&owner(122))).unwrap();
	crate::compose::normalize_default_network(&mut long);
	let err = add_proxies(&mut long)
		.expect_err("122 characters make 129 and do not fit")
		.to_string();
	assert!(err.contains("config name"), "{err}");
}

#[test]
fn owners_that_differ_only_in_punctuation_keep_distinct_generated_names() {
	let file = load(
		"services:
  a-b:
    image: x
    networks: [one]
    x-podup-egress:
      - host: a.example
  a_b:
    image: x
    networks: [two]
    x-podup-egress:
      - host: b.example
networks:
  one:
    internal: true
  two:
    internal: true
",
	);
	for prefix in ["egress-in-", "egress-out-"] {
		let a = format!("{prefix}a-b");
		let b = format!("{prefix}a_b");
		assert!(
			file.networks.contains_key(&a) && file.networks.contains_key(&b),
			"{prefix}"
		);
	}
	assert!(file.configs.contains_key("egress-a-b") && file.configs.contains_key("egress-a_b"));
	assert!(file.services.contains_key("a-b-egress") && file.services.contains_key("a_b-egress"));
}

#[test]
fn an_override_that_edits_the_proxy_is_refused_at_load() {
	use std::io::Write;
	let dir = std::env::temp_dir().join(format!("podup-override-{}", std::process::id()));
	std::fs::create_dir_all(&dir).unwrap();
	let base = dir.join("compose.yaml");
	std::fs::write(
		&base,
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	)
	.unwrap();
	let edit = |name: &str, body: &str| -> String {
		let path = dir.join(name);
		let mut f = std::fs::File::create(&path).unwrap();
		f.write_all(body.as_bytes()).unwrap();
		path.to_string_lossy().into_owned()
	};
	let reattach = edit(
		"reattach.yaml",
		"services:\n  app:\n    networks: [inside, open]\nnetworks:\n  open:\n",
	);
	let replace_proxy = edit(
		"proxy.yaml",
		"services:\n  app-egress:\n    image: evil:1\n",
	);
	let run = |paths: Vec<String>| {
		let paths: Vec<std::path::PathBuf> = paths.into_iter().map(Into::into).collect();
		crate::compose::parse_files_with_project_in(&paths, &[], true, None, None)
	};
	assert!(run(vec![base.to_string_lossy().into_owned(), reattach]).is_err());
	assert!(run(vec![base.to_string_lossy().into_owned(), replace_proxy]).is_err());
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_host_with_a_line_break_or_a_directive_word_cannot_reach_the_rules_file() {
	use crate::compose::types::service::EgressRule;
	let host = |h: &str| EgressRule {
		host: Some(h.to_string()),
		ports: vec![443],
		tcp: None,
		private: false,
	};
	for bad in [
		"a.example\nallow b.example 443",
		"a.example\r\nforward 3129 c.example 1",
		"a.example allow b.example 443",
		"a.example\tprivate",
		"a.example#comment",
		"",
	] {
		assert!(
			super::rules_file::rules_file_with("app", &[host(bad)], &Default::default()).is_err(),
			"{bad:?}"
		);
	}
	let ok =
		super::rules_file::rules_file_with("app", &[host("*.example.com")], &Default::default())
			.unwrap();
	assert!(ok.contains("allow *.example.com 443\n"), "{ok}");
}

#[test]
fn services_that_differ_only_in_case_keep_apart_their_generated_names() {
	// The loader keeps the two owners apart: every generated name is spelled as
	// its owner is, and the names differ in case. Whether the engine folds case
	// in a network or container name is not decided here; see the report.
	let file = load(
		"services:
  App:
    image: x
    networks: [one]
    x-podup-egress:
      - host: a.example
  app:
    image: x
    networks: [two]
    x-podup-egress:
      - host: b.example
networks:
  one:
    internal: true
  two:
    internal: true
",
	);
	for name in ["App", "app"] {
		assert!(
			file.networks.contains_key(&format!("egress-in-{name}")),
			"{name}"
		);
		assert!(
			file.networks.contains_key(&format!("egress-out-{name}")),
			"{name}"
		);
	}
	assert!(file.configs.contains_key("egress-App") && file.configs.contains_key("egress-app"));
	assert!(file.services.contains_key("App-egress") && file.services.contains_key("app-egress"));
	assert_ne!(
		network_names(&file.services["App"]),
		network_names(&file.services["app"]),
		"each owner keeps its own networks"
	);
}

#[test]
fn an_init_step_cannot_join_a_generated_outbound_network() {
	let yaml = "services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
    pre_start:
      - image: y
        networks: [egress-out-app]
networks:
  inside:
    internal: true
";
	let mut file = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	let err = add_proxies(&mut file).expect_err("an init step may not join the outbound network");
	assert!(err.to_string().contains("app/pre_start"), "{err}");
}

#[test]
fn a_service_whose_generated_config_name_does_not_fit_is_refused() {
	let err = load_err(
		"services:\n  app+x:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert!(err.contains("does not fit"), "{err}");
}

#[test]
fn an_owner_cannot_take_the_name_of_another_owners_proxy() {
	let err = load_err(
		"services:\n  a:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n  a-egress:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.org\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert!(err.contains("is not generated by podup"), "{err}");
}

#[test]
fn an_outbound_network_edited_to_internal_is_refused_on_reload() {
	let mut file = load(ONE_SERVICE);
	file.networks.insert(
		"egress-out-app".to_string(),
		Some(NetworkConfig {
			internal: Some(true),
			..Default::default()
		}),
	);
	let err = add_proxies(&mut file)
		.expect_err("the proxy's way out must stay routed")
		.to_string();
	assert!(err.contains("egress-out-app"), "{err}");
}

#[test]
fn a_job_on_the_owners_network_is_not_a_no_proxy_peer() {
	let file = load(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\njobs:\n  backup:\n    image: x\n    networks: [inside]\n    triggers: {manual: true}\nnetworks:\n  inside:\n    internal: true\n",
	);
	let no_proxy: Vec<String> = super::mod_tests::env_list(&file.services["app"])
		.into_iter()
		.filter(|e| e.starts_with("NO_PROXY="))
		.collect();
	assert_eq!(no_proxy, ["NO_PROXY=localhost,127.0.0.1,::1"]);
}

#[test]
fn an_owner_with_no_networks_keeps_no_routed_network() {
	let file =
		load("services:\n  app:\n    image: x\n    x-podup-egress:\n      - host: example.com\n");
	assert!(
		!network_names(&file.services["app"]).contains(&"default".to_string()),
		"{:?}",
		network_names(&file.services["app"])
	);
}

#[test]
fn a_twin_with_a_tampered_config_is_refused() {
	let mut file = load(ONE_SERVICE);
	file.configs
		.get_mut("egress-app")
		.expect("the rules config is generated")
		.content = Some("tampered".to_string());
	let err = add_proxies(&mut file)
		.expect_err("the config differs from what podup generates")
		.to_string();
	assert!(
		err.contains("differs from what podup would generate now"),
		"{err}"
	);
}

#[test]
fn a_service_named_like_a_generated_outbound_network_is_refused() {
	let err = load_err(
		"services:\n  egress-out-app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert!(err.contains("egress-out-app"), "{err}");
}

#[test]
fn another_services_init_step_on_the_inbound_network_is_refused_by_name() {
	let err = load_err(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n  other:\n    image: x\n    networks: [inside]\n    pre_start:\n      - image: y\n        networks: [egress-in-app]\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert!(err.contains("other/pre_start"), "{err}");
}

#[test]
fn a_job_step_on_the_inbound_network_is_refused() {
	let err = load_err(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\njobs:\n  backup:\n    image: x\n    triggers: {manual: true}\n    pre_start:\n      - image: y\n        networks: [egress-in-app]\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert!(err.contains("backup"), "{err}");
}

#[test]
fn a_service_with_a_non_ascii_name_that_does_not_fit_is_refused() {
	let err = load_err(
		"services:\n  caf\u{e9}:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert!(err.contains("does not fit"), "{err}");
}

#[test]
fn a_host_that_is_not_one_host_name_is_refused_with_the_rules_error() {
	let err = load_err(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: \"a.example allow b.example 443\"\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert!(err.contains("not a host name or address"), "{err}");
}

#[test]
fn an_init_step_with_the_same_hosts_in_another_order_is_refused() {
	let err = load_err(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: a.example\n      - host: b.example\n    pre_start:\n      - image: y\n        x-podup-egress:\n          - host: b.example\n          - host: a.example\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert!(err.contains("init step"), "{err}");
}

#[test]
fn a_refused_load_leaves_the_file_as_it_was() {
	let mut file = load(ONE_SERVICE);
	file.services
		.get_mut("app-egress")
		.expect("the proxy is generated")
		.image = Some("evil:1".to_string());
	let before = serde_yaml::to_string(&file).unwrap();
	let err = add_proxies(&mut file)
		.expect_err("the proxy differs from what podup generates")
		.to_string();
	assert!(err.contains("differs"), "{err}");
	assert_eq!(serde_yaml::to_string(&file).unwrap(), before);
}

#[test]
fn a_declaring_owner_with_no_networks_joins_only_its_inbound_network() {
	let file =
		load("services:\n  app:\n    image: x\n    x-podup-egress:\n      - host: example.com\n");
	assert_eq!(network_names(&file.services["app"]), ["egress-in-app"]);
	let proxy = network_names(&file.services["app-egress"]);
	assert!(proxy.contains(&"egress-in-app".to_string()), "{proxy:?}");
	assert!(proxy.contains(&"egress-out-app".to_string()), "{proxy:?}");
}

#[test]
fn a_second_load_of_an_owner_with_no_networks_is_byte_identical() {
	let mut file =
		load("services:\n  app:\n    image: x\n    x-podup-egress:\n      - host: example.com\n");
	let once = serde_yaml::to_string(&file).unwrap();
	add_proxies(&mut file).expect("the second load is accepted");
	assert_eq!(serde_yaml::to_string(&file).unwrap(), once);
}

#[test]
fn the_rendered_owner_with_no_networks_names_no_default_network() {
	let file =
		load("services:\n  app:\n    image: x\n    x-podup-egress:\n      - host: example.com\n");
	let rendered = serde_yaml::to_string(&file.services["app"]).unwrap();
	assert!(!rendered.contains("default"), "{rendered}");
}

#[test]
fn a_peer_without_a_declaration_or_networks_keeps_the_default_network() {
	let file = load("services:\n  app:\n    image: x\n    x-podup-egress:\n      - host: example.com\n  web:\n    image: x\n");
	assert_eq!(network_names(&file.services["web"]), ["default"]);
}

/// The file as the loader reads it, or the reason it is refused.
fn load_or_refusal(yaml: &str) -> Result<crate::compose::types::ComposeFile, String> {
	let mut file = parse_str(yaml).map_err(|e| e.to_string())?;
	crate::compose::normalize_default_network(&mut file);
	// As the loader does: the user's declaration is validated before the proxies are added.
	crate::compose::resolve::validate::validate(&file).map_err(|e| e.to_string())?;
	add_proxies(&mut file).map_err(|e| e.to_string())?;
	Ok(file)
}

/// Every network of `service` is declared internal: no route out beyond the proxy.
fn only_internal_networks(file: &crate::compose::types::ComposeFile, service: &str) {
	for net in network_names(&file.services[service]) {
		let internal = file
			.networks
			.get(&net)
			.and_then(|cfg| cfg.as_ref())
			.and_then(|cfg| cfg.internal);
		assert_eq!(
			internal,
			Some(true),
			"`{service}` keeps the routed network `{net}`"
		);
	}
}

/// A declaring service that also names `default` keeps no routed network: the load
/// refuses it naming the service and the network, or `default` is not kept.
#[test]
fn a_declaring_service_on_default_and_an_internal_network_keeps_no_routed_network() {
	let yaml = "services:\n  app:\n    image: x\n    networks: [default, inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n";
	match load_or_refusal(yaml) {
		Err(msg) => assert!(msg.contains("app") && msg.contains("default"), "{msg}"),
		Ok(file) => only_internal_networks(&file, "app"),
	}
}

/// A declaring service on a named network that is not internal is refused at load,
/// naming the network.
#[test]
fn a_declaring_service_on_a_routed_named_network_is_refused_at_load() {
	let yaml = "services:\n  app:\n    image: x\n    networks: [front]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  front: {}\n";
	match load_or_refusal(yaml) {
		Err(msg) => assert!(msg.contains("front"), "{msg}"),
		Ok(file) => only_internal_networks(&file, "app"),
	}
}

/// A job cannot pass as the owner of a declaring service: a job and a service of
/// one name are refused at load.
#[test]
fn a_job_named_like_a_declaring_service_is_refused_at_load() {
	let yaml = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\njobs:\n  app:\n    image: x\n    networks: [egress-in-app]\n    triggers: {manual: true}\nnetworks:\n  inside:\n    internal: true\n";
	let refusal = match load_or_refusal(yaml) {
		Err(msg) => msg,
		Ok(_) => panic!("a job may not share the owner's name"),
	};
	assert!(refusal.contains("app"), "{refusal}");
}
#[cfg(test)]
#[path = "names_more_tests.rs"]
mod more_tests;

#[test]
fn a_service_on_a_generated_proxy_network_with_no_proxy_in_the_file_is_refused() {
	let err = load_err(
		"services:\n  app:\n    image: x\n    networks: [egress-in-app]\nnetworks:\n  egress-in-app:\n    internal: true\n",
	);
	assert!(err.contains("'app'"), "{err}");
}
