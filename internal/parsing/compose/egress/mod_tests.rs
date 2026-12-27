//! Tests of `add_proxies`: what a declaration becomes in the model.

use super::{add_proxies, IMAGE, MARK};
use crate::compose::types::command::Command;
use crate::compose::types::{
	ComposeFile, DependsOn, EnvVars, Service, ServiceCondition, ServiceConfigRef, ServiceNetworks,
	Sysctls,
};
use crate::parse_str;

/// Parse a file, build the default network as the CLI does, and add the proxies.
pub(super) fn load(yaml: &str) -> ComposeFile {
	let mut file = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	add_proxies(&mut file).unwrap();
	file
}

pub(super) fn load_err(yaml: &str) -> String {
	let mut file = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	add_proxies(&mut file)
		.expect_err("the declaration must be refused")
		.to_string()
}

pub(super) fn text(file: &ComposeFile) -> String {
	serde_yaml::to_string(file).unwrap()
}

pub(super) fn network_names(svc: &Service) -> Vec<String> {
	svc.networks.names()
}

pub(super) fn env_list(svc: &Service) -> Vec<String> {
	match &svc.environment {
		EnvVars::List(entries) => entries.clone(),
		_ => panic!("expected the list form"),
	}
}

pub(super) fn marked(file: &ComposeFile) -> Vec<String> {
	file.services
		.iter()
		.filter(|(_, svc)| svc.unknown.contains_key(MARK))
		.map(|(name, _)| name.clone())
		.collect()
}

pub(super) const ONE_SERVICE: &str = "services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
networks:
  inside:
    internal: true
";

#[test]
fn one_service_gets_its_proxy_networks_and_config() {
	let file = load(ONE_SERVICE);

	let internal = file.networks["egress-in-app"].as_ref().unwrap();
	assert_eq!(internal.internal, Some(true));
	assert!(file.networks["egress-out-app"].is_none());
	assert_eq!(
		file.configs["egress-app"].content.as_deref(),
		Some("podup-egress 2\nlisten 3128\nallow example.com 443\n")
	);

	let proxy = &file.services["app-egress"];
	assert_eq!(proxy.image.as_deref(), Some(IMAGE));
	assert!(matches!(&proxy.command, Some(Command::Exec(args)) if args == &["/rules"]));
	assert_eq!(network_names(proxy), ["egress-in-app", "egress-out-app"]);
	assert!(proxy.ports.is_empty());
	assert_eq!(proxy.read_only, Some(true));
	assert_eq!(proxy.cap_drop, ["ALL"]);
	assert_eq!(proxy.security_opt, ["no-new-privileges:true"]);
	assert_eq!(proxy.mem_limit.as_deref(), Some("64m"));
	assert_eq!(proxy.pids_limit, Some(64));
	assert_eq!(proxy.memswap_limit.as_deref(), Some("64m"));
	assert_eq!(proxy.user.as_deref(), Some("1000:1000"));
	assert_eq!(proxy.userns_mode.as_deref(), Some("auto:size=1024"));
	assert_eq!(proxy.init, Some(true));
	assert!(matches!(&proxy.sysctls, Sysctls::Empty));
	assert_eq!(proxy.unknown[MARK], serde_yaml::Value::String("app".into()));
	assert!(matches!(
		&proxy.configs[0],
		ServiceConfigRef::Long { source, target: Some(target), uid, gid, mode: Some(0o444), .. }
			if source == "egress-app"
				&& target == "/rules"
				&& uid.as_deref() == Some("1000")
				&& gid.as_deref() == Some("1000")
	));

	let app = &file.services["app"];
	assert_eq!(network_names(app), ["inside", "egress-in-app"]);
	let DependsOn::Map(deps) = &app.depends_on else {
		panic!("depends_on must be the long form")
	};
	assert_eq!(deps["app-egress"].restart, Some(true));
	assert_eq!(
		deps["app-egress"].condition,
		ServiceCondition::ServiceStarted
	);
	assert!(app.egress.is_some(), "the declaration stays on the service");
	let env = env_list(app);
	assert!(env.contains(&"HTTPS_PROXY=http://app-egress:3128".to_string()));
	assert!(env.contains(&"http_proxy=http://app-egress:3128".to_string()));
	assert!(env.contains(&"NO_PROXY=localhost,127.0.0.1,::1".to_string()));
}

#[test]
fn two_services_get_two_proxies_that_share_no_network() {
	let file = load(
		"services:
  a:
    image: x
    networks: [one]
    x-podup-egress:
      - host: a.example
  b:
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
	assert_eq!(marked(&file), ["a-egress", "b-egress"]);
	let a = network_names(&file.services["a-egress"]);
	let b = network_names(&file.services["b-egress"]);
	assert!(a.iter().all(|net| !b.contains(net)), "{a:?} and {b:?}");
	assert_eq!(file.networks.len(), 2 + 4, "two internal and two outbound");
}

#[test]
fn tcp_names_become_aliases_and_addresses_do_not() {
	let file = load(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - tcp: \"api.example.com:8443\"
      - tcp: \"[2001:db8::1]:9443\"
      - tcp: \"203.0.113.7:7000\"
      - tcp: \"API.example.com:8444\"
networks:
  inside:
    internal: true
",
	);
	let proxy = &file.services["app-egress"];
	let aliases = match &proxy.networks {
		ServiceNetworks::Map(map) => map["egress-in-app"].as_ref().unwrap().aliases.clone(),
		_ => panic!("the proxy uses the map form"),
	};
	assert_eq!(aliases, Some(vec!["api.example.com".to_string()]));
	assert!(file.services["app"].environment.to_map().is_empty());
	let rules = file.configs["egress-app"].content.as_deref().unwrap();
	assert!(
		!rules.contains("api.example.com"),
		"a name is written at up, not at load: {rules}"
	);
	assert!(rules.contains("forward 9443 [2001:db8::1] 9443\n"));
}

#[test]
fn sysctl_only_when_a_tcp_port_is_below_1024() {
	let low = load(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - tcp: \"db.example:443\"
networks:
  inside:
    internal: true
",
	);
	assert!(matches!(
		&low.services["app-egress"].sysctls,
		Sysctls::List(list) if list == &["net.ipv4.ip_unprivileged_port_start=0"]
	));
	let high = load(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - tcp: \"db.example:8443\"
networks:
  inside:
    internal: true
",
	);
	assert!(matches!(
		&high.services["app-egress"].sysctls,
		Sysctls::Empty
	));
}

#[test]
fn environment_keeps_its_form_and_the_authors_own_values() {
	let file = load(
		"services:
  app:
    image: x
    networks: [inside]
    environment:
      - A=1
      - HTTPS_PROXY=http://mine:1
    x-podup-egress:
      - host: example.com
  db:
    image: x
    networks: [inside]
networks:
  inside:
    internal: true
",
	);
	let env = env_list(&file.services["app"]);
	assert_eq!(env[0], "A=1");
	assert!(env.contains(&"HTTPS_PROXY=http://mine:1".to_string()));
	assert!(!env
		.iter()
		.any(|e| e == "HTTPS_PROXY=http://app-egress:3128"));
	assert!(env.contains(&"HTTP_PROXY=http://app-egress:3128".to_string()));
	assert!(env.contains(&"NO_PROXY=localhost,127.0.0.1,::1,db".to_string()));

	let file = load(
		"services:
  app:
    image: x
    networks: [inside]
    environment:
      B: \"2\"
      http_proxy:
    x-podup-egress:
      - host: example.com
networks:
  inside:
    internal: true
",
	);
	let EnvVars::Map(map) = &file.services["app"].environment else {
		panic!("the map form is kept")
	};
	assert_eq!(map["B"], Some(serde_yaml::Value::String("2".into())));
	assert_eq!(map["http_proxy"], None, "a bare key counts as set");
	assert_eq!(
		map["HTTPS_PROXY"],
		Some(serde_yaml::Value::String("http://app-egress:3128".into()))
	);
}

#[test]
fn depends_on_keeps_each_form_and_gains_the_proxy() {
	let file = load(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
  web:
    image: x
    networks: [inside]
    depends_on: [db]
    x-podup-egress:
      - host: example.com
  api:
    image: x
    networks: [inside]
    depends_on:
      db:
        condition: service_healthy
    x-podup-egress:
      - host: example.com
  db:
    image: x
    networks: [inside]
networks:
  inside:
    internal: true
",
	);
	let DependsOn::Map(web) = &file.services["web"].depends_on else {
		panic!("a list becomes the long form")
	};
	assert_eq!(web.keys().collect::<Vec<_>>(), ["db", "web-egress"]);
	let DependsOn::Map(api) = &file.services["api"].depends_on else {
		panic!("the long form is kept")
	};
	assert_eq!(api["db"].condition, ServiceCondition::ServiceHealthy);
	assert_eq!(api["api-egress"].restart, Some(true));
}

#[test]
fn tcp_only_declaration_sets_no_proxy_variables() {
	let file = load(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - tcp: \"db.example:5432\"
networks:
  inside:
    internal: true
",
	);
	let app = &file.services["app"];
	assert!(matches!(&app.environment, EnvVars::Empty));
	assert!(network_names(app).contains(&"egress-in-app".to_string()));
}

#[test]
fn empty_list_gives_a_proxy_with_only_the_header_lines() {
	let file = load(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress: []
networks:
  inside:
    internal: true
",
	);
	assert_eq!(
		file.configs["egress-app"].content.as_deref(),
		Some("podup-egress 2\nlisten 3128\n")
	);
	assert!(matches!(&file.services["app"].environment, EnvVars::Empty));
}

#[test]
fn running_twice_gives_the_same_file() {
	let mut file = load(ONE_SERVICE);
	let first = text(&file);
	add_proxies(&mut file).unwrap();
	assert_eq!(text(&file), first);
}

#[test]
fn a_file_without_the_key_is_untouched() {
	let mut file = parse_str(
		"services:
  app:
    image: x
    networks: [inside]
networks:
  inside:
    internal: true
",
	)
	.unwrap();
	crate::compose::normalize_default_network(&mut file);
	let before = text(&file);
	add_proxies(&mut file).unwrap();
	assert_eq!(text(&file), before);
}

#[test]
fn a_job_with_the_key_is_refused() {
	let err = load_err(
		"jobs:
  backup:
    image: x
    triggers: {manual: true}
    x-podup-egress:
      - host: example.com
",
	);
	assert!(err.contains("job 'backup'"), "{err}");
}

#[test]
fn an_init_step_with_another_list_is_refused_and_the_same_list_passes() {
	let step = "    pre_start:
      - image: y
        x-podup-egress:
          - host: other.example
networks:
  inside:
    internal: true
";
	let err = load_err(&format!(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
{step}"
	));
	assert!(err.contains("init step"), "{err}");

	let same = "services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
    pre_start:
      - image: y
        x-podup-egress:
          - host: example.com
networks:
  inside:
    internal: true
";
	load(same);
}

#[test]
fn the_privileged_port_boundary_is_below_1024() {
	for (port, low) in [(1023u16, true), (1024u16, false)] {
		let file = load(&format!(
			"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"db.example:{port}\"\nnetworks:\n  inside:\n    internal: true\n"
		));
		let proxy = &file.services["app-egress"];
		assert_eq!(
			matches!(&proxy.sysctls, Sysctls::List(_)),
			low,
			"port {port}"
		);
	}
}

#[test]
fn a_host_and_a_tcp_entry_set_the_proxy_variables_and_the_alias() {
	let file = load(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n      - tcp: \"api.example.com:443\"\nnetworks:\n  inside:\n    internal: true\n",
	);
	let env = env_list(&file.services["app"]);
	assert!(
		env.contains(&"HTTPS_PROXY=http://app-egress:3128".to_string()),
		"{env:?}"
	);
	let crate::compose::types::ServiceNetworks::Map(map) = &file.services["app-egress"].networks
	else {
		panic!("the proxy's networks are a map");
	};
	let aliases = map["egress-in-app"]
		.as_ref()
		.and_then(|cfg| cfg.aliases.clone())
		.unwrap_or_default();
	assert!(
		aliases.contains(&"api.example.com".to_string()),
		"{aliases:?}"
	);
}

#[test]
fn an_authors_condition_on_the_proxy_dependency_is_kept() {
	let file = load(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    depends_on:\n      app-egress:\n        condition: service_healthy\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	let crate::compose::types::DependsOn::Map(map) = &file.services["app"].depends_on else {
		panic!("the dependencies are a map");
	};
	assert_eq!(
		map["app-egress"].condition,
		crate::compose::types::ServiceCondition::ServiceHealthy
	);
}

#[test]
fn a_port_past_the_range_is_refused_by_the_parser_and_named() {
	let err = parse_str(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n        ports: [70000]\nnetworks:\n  inside:\n    internal: true\n",
	)
	.expect_err("70000 is not a port");
	// The parser's message names the value in its source, not in the outer text.
	let mut chain = err.to_string();
	let mut source = std::error::Error::source(&err);
	while let Some(cause) = source {
		chain.push_str(&cause.to_string());
		source = cause.source();
	}
	assert!(chain.contains("70000"), "{chain}");
}

#[test]
fn an_authors_condition_on_the_proxy_dependency_survives_a_second_load() {
	let mut file = load(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    depends_on:\n      app-egress:\n        condition: service_healthy\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	add_proxies(&mut file).unwrap();
	let crate::compose::types::DependsOn::Map(map) = &file.services["app"].depends_on else {
		panic!("the dependencies are a map");
	};
	assert_eq!(
		map["app-egress"].condition,
		crate::compose::types::ServiceCondition::ServiceHealthy
	);
}

#[test]
fn the_proxy_image_is_named_by_digest() {
	let digest = IMAGE
		.strip_prefix("ghcr.io/glyndor/podup-egress@sha256:")
		.expect("the proxy image is named by its sha256 digest");
	assert_eq!(digest.len(), 64);
	assert!(digest
		.bytes()
		.all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
	assert!(!IMAGE.contains(":v"));
	assert_eq!(IMAGE.matches(':').count(), 1);
}
