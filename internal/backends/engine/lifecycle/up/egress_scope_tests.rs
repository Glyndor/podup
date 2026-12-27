//! The scope of the names `up` resolves: a run that starts a generated proxy
//! resolves the names of the service the proxy serves.

use std::collections::HashSet;
use std::net::IpAddr;
use std::time::Duration;

use super::resolution_scope;
use crate::compose::types::ComposeFile;
use crate::engine::lifecycle::targets::expand_targets;
use crate::engine::project::profiles::{active_profiles_set, enabled_profile_services};
use crate::parse_str;

fn file(yaml: &str) -> ComposeFile {
	let mut file = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	crate::compose::egress::add_proxies(&mut file).unwrap();
	file
}

/// `app` declares a `tcp:` name; `plain` declares nothing.
const TCP_APP: &str = "services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - tcp: \"db.example.com:5432\"
  plain:
    image: x
networks:
  inside:
    internal: true
";

fn set(names: &[&str]) -> HashSet<String> {
	names.iter().map(|name| name.to_string()).collect()
}

/// The scope a run of `targets` resolves, as `up` computes it.
fn scope_for(file: &ComposeFile, targets: &[&str]) -> HashSet<String> {
	let targets: Vec<String> = targets.iter().map(|name| name.to_string()).collect();
	let active = active_profiles_set(&[]);
	let enabled = enabled_profile_services(file, &active, &targets);
	let started = expand_targets(file, &targets, false);
	resolution_scope(file, &enabled, started.as_ref())
}

/// A lookup that answers `address` for every name.
fn resolves_to(
	address: &str,
) -> impl Fn(String, u16) -> std::future::Ready<std::io::Result<Vec<IpAddr>>> {
	let ip: IpAddr = address.parse().unwrap();
	move |_host: String, _port: u16| std::future::ready(Ok(vec![ip]))
}

#[test]
fn a_started_proxy_brings_the_name_of_its_owner_into_the_scope() {
	let file = file(TCP_APP);
	assert_eq!(
		scope_for(&file, &["app-egress"]),
		set(&["app", "app-egress"])
	);
}

#[test]
fn a_run_without_targets_resolves_every_enabled_service() {
	let file = file(TCP_APP);
	let active = active_profiles_set(&[]);
	let enabled = enabled_profile_services(&file, &active, &[]);
	assert_eq!(resolution_scope(&file, &enabled, None), enabled);
}

#[test]
fn a_started_service_without_a_proxy_adds_no_owner() {
	let file = file(TCP_APP);
	assert_eq!(scope_for(&file, &["plain"]), set(&["plain"]));
}

#[tokio::test]
async fn the_rules_of_a_started_proxy_carry_the_resolved_name() {
	let mut file = file(TCP_APP);
	let scope = scope_for(&file, &["app-egress"]);
	crate::compose::resolve_egress_targets_scoped_with(
		&mut file,
		&scope,
		Duration::from_secs(1),
		resolves_to("93.184.216.34"),
	)
	.await
	.expect("the lookup answers");
	let text = file.configs["egress-app"].content.clone().unwrap();
	assert!(
		text.contains("fixed 5432 db.example.com 5432 93.184.216.34"),
		"{text}"
	);
}
