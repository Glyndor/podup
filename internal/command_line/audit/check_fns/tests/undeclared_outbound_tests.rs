//! Coverage for `undeclared_outbound`: a service that declares no egress list
//! and has a route beyond the project, through its network or through a shared
//! namespace. Each test enables the flag, because the check is silent without it.

use podup::parse_str;

use crate::audit::audit_file;
use podup::compose::types::ComposeFile;

/// The flag that enables `undeclared_outbound`.
const OUTBOUND_OPT_IN: &[&str] = &["--undeclared-outbound"];

/// The `(service, reason)` pairs of `undeclared_outbound` for a file.
fn outbound(yaml: &str) -> Vec<(String, String)> {
	let file = parse_str(yaml).expect("compose parses");
	audit_file(&file, OUTBOUND_OPT_IN)
		.findings
		.into_iter()
		.filter(|f| f.check == "undeclared_outbound")
		.map(|f| (f.service, f.reason))
		.collect()
}

const OPEN_NET: &str = "networks:\n  open:\n";
const INSIDE_NET: &str = "networks:\n  inside:\n    internal: true\n";

#[test]
fn undeclared_outbound_stays_silent_with_no_network() {
	let yaml = "services:\n  web:\n    image: x\n    network_mode: none\n";
	assert!(outbound(yaml).is_empty(), "{yaml}");
}

#[test]
fn undeclared_outbound_stays_silent_on_internal_networks_only() {
	let yaml = format!("services:\n  web:\n    image: x\n    networks: [inside]\n{INSIDE_NET}");
	assert!(outbound(&yaml).is_empty());
}

#[test]
fn undeclared_outbound_names_only_the_non_internal_network_in_a_mixed_attachment() {
	let yaml = format!(
		"services:\n  web:\n    image: x\n    networks: [inside, open]\n{INSIDE_NET}  open:\n"
	);
	let hits = outbound(&yaml);
	assert_eq!(hits.len(), 1, "{hits:#?}");
	assert_eq!(hits[0].0, "web");
	assert!(hits[0].1.contains("`open`"), "{hits:#?}");
	assert!(!hits[0].1.contains("`inside`"), "{hits:#?}");
}

#[test]
fn undeclared_outbound_fires_for_the_host_namespace() {
	let yaml = "services:\n  web:\n    image: x\n    network_mode: host\n";
	let hits = outbound(yaml);
	assert_eq!(hits.len(), 1, "{hits:#?}");
	assert!(hits[0].1.contains("host network namespace"), "{hits:#?}");
}

#[test]
fn undeclared_outbound_follows_a_shared_namespace_to_its_owner() {
	let yaml = format!(
		"services:\n  web:\n    image: x\n    networks: [open]\n  side:\n    image: x\n    network_mode: \"service:web\"\n{OPEN_NET}"
	);
	let hits = outbound(&yaml);
	let side: Vec<_> = hits.iter().filter(|(svc, _)| svc == "side").collect();
	assert_eq!(side.len(), 1, "{hits:#?}");
	assert!(side[0].1.contains("namespace of `web`"), "{hits:#?}");
}

#[test]
fn undeclared_outbound_reports_an_unresolved_shared_namespace_as_unknown() {
	let yaml = "services:\n  side:\n    image: x\n    network_mode: \"container:ghost\"\n";
	let hits = outbound(yaml);
	assert_eq!(hits.len(), 1, "{hits:#?}");
	assert!(hits[0].1.starts_with("unknown:"), "{hits:#?}");
	assert!(hits[0].1.contains("`ghost`"), "{hits:#?}");
}

#[test]
fn undeclared_outbound_stays_silent_when_the_shared_owner_is_internal() {
	let yaml = format!(
		"services:\n  web:\n    image: x\n    networks: [inside]\n  side:\n    image: x\n    network_mode: \"service:web\"\n{INSIDE_NET}"
	);
	assert!(outbound(&yaml).is_empty(), "{yaml}");
}

#[test]
fn undeclared_outbound_reports_an_external_network_as_unknown() {
	let yaml = "services:\n  web:\n    image: x\n    networks: [ext]\nnetworks:\n  ext:\n    external: true\n";
	let hits = outbound(yaml);
	assert_eq!(hits.len(), 1, "{hits:#?}");
	assert!(hits[0].1.starts_with("unknown:"), "{hits:#?}");
	assert!(hits[0].1.contains("`ext`"), "{hits:#?}");
}

#[test]
fn undeclared_outbound_stays_silent_for_a_declared_egress_list() {
	let yaml = format!(
		"services:\n  web:\n    image: x\n    networks: [open]\n    x-podup-egress:\n      - host: example.com\n{OPEN_NET}"
	);
	assert!(outbound(&yaml).is_empty(), "{yaml}");
}

#[test]
fn undeclared_outbound_applies_to_a_job() {
	let yaml = format!(
		"jobs:\n  backup:\n    image: x\n    triggers: {{manual: true}}\n    networks: [open]\n{OPEN_NET}"
	);
	let hits = outbound(&yaml);
	assert!(hits.iter().any(|(svc, _)| svc == "backup"), "{hits:#?}");
}

#[test]
fn undeclared_outbound_applies_to_a_pre_start_step() {
	let yaml = format!(
		"services:\n  app:\n    image: x\n    networks: [open]\n    pre_start:\n      - image: y\n{OPEN_NET}"
	);
	let hits = outbound(&yaml);
	assert!(
		hits.iter().any(|(svc, _)| svc.starts_with("app/pre_start")),
		"{hits:#?}"
	);
}

#[test]
fn a_literal_container_name_is_not_a_service_key() {
	// `container:target` names the container `target`, which is the network-disabled
	// one below (its container_name), not the routed service with the key `target`.
	let yaml = format!(
		"services:\n  target:\n    image: x\n    network_mode: host\n  closed:\n    image: x\n    container_name: target\n    network_mode: none\n  side:\n    image: x\n    network_mode: \"container:target\"\n{OPEN_NET}"
	);
	let hits = outbound(&yaml);
	assert!(
		!hits.iter().any(|(svc, _)| svc == "side"),
		"the explicit container has no route: {hits:#?}"
	);
}

#[test]
fn an_unresolved_literal_container_is_unknown_even_when_a_service_key_matches() {
	let yaml = format!(
		"services:\n  target:\n    image: x\n    network_mode: host\n  side:\n    image: x\n    network_mode: \"container:target\"\n{OPEN_NET}"
	);
	let hits = outbound(&yaml);
	let side: Vec<_> = hits.iter().filter(|(svc, _)| svc == "side").collect();
	assert_eq!(side.len(), 1, "{hits:#?}");
	assert!(side[0].1.starts_with("unknown:"), "{hits:#?}");
}

#[test]
fn a_namespace_cycle_is_unknown() {
	let yaml = "services:\n  a:\n    image: x\n    network_mode: \"service:b\"\n  b:\n    image: x\n    network_mode: \"service:a\"\n";
	let hits = outbound(yaml);
	assert!(
		hits.iter()
			.any(|(svc, reason)| svc == "a" && reason.starts_with("unknown:")),
		"{hits:#?}"
	);
}

#[test]
fn a_marked_job_is_audited_like_any_other_container() {
	// An init step that inherits a declared list is refused at load when it
	// names its own network_mode (resolve/validate.rs), so only a job is audited here.
	let job = "jobs:\n  backup:\n    image: x\n    triggers: {manual: true}\n    network_mode: host\n    x-podup-egress-proxy: arbitrary\n";
	let hits = outbound(job);
	assert!(
		hits.iter()
			.any(|(svc, reason)| svc == "backup" && reason.contains("host network")),
		"{hits:#?}"
	);
}

#[test]
fn a_marked_service_that_is_not_its_owners_proxy_is_audited() {
	let yaml = "services:\n  app:\n    image: x\n    x-podup-egress:\n      - host: example.com\n    network_mode: none\n  odd:\n    image: x\n    network_mode: host\n    x-podup-egress-proxy: app\n";
	let hits = outbound(yaml);
	assert!(hits.iter().any(|(svc, _)| svc == "odd"), "{hits:#?}");
}

#[test]
fn a_generated_proxy_keeps_its_exemption() {
	let yaml = "services:\n  app:\n    image: x\n    x-podup-egress:\n      - host: example.com\n    network_mode: none\n  app-egress:\n    image: x\n    network_mode: host\n    x-podup-egress-proxy: app\n";
	let hits = outbound(yaml);
	assert!(
		!hits.iter().any(|(svc, _)| svc == "app-egress"),
		"{hits:#?}"
	);
}

#[test]
fn conflicting_aliases_of_one_live_network_are_unknown_in_either_order() {
	let closed_first = "services:\n  app:\n    image: x\n    networks: [open]\nnetworks:\n  closed:\n    name: review-shared\n    internal: true\n  open:\n    name: review-shared\n";
	let open_first = "services:\n  app:\n    image: x\n    networks: [open]\nnetworks:\n  open:\n    name: review-shared\n  closed:\n    name: review-shared\n    internal: true\n";
	for yaml in [closed_first, open_first] {
		let hits = outbound(yaml);
		assert_eq!(hits.len(), 1, "{hits:#?}");
		assert!(hits[0].1.starts_with("unknown:"), "{hits:#?}");
		assert!(
			!hits[0].1.contains("which is not internal"),
			"no definite route: {hits:#?}"
		);
	}
}

#[test]
fn aliases_that_agree_on_isolation_are_classified_normally() {
	let agree = "services:\n  app:\n    image: x\n    networks: [closed]\nnetworks:\n  closed:\n    name: shared\n    internal: true\n  other:\n    name: shared\n    internal: true\n";
	assert!(outbound(agree).is_empty(), "{agree}");
}

#[test]
fn a_sidecar_sharing_a_declaring_services_namespace_reports_what_the_owner_routes() {
	// Loaded files cannot put a declaring service on a routed network, so the
	// owner here has only its internal network: the sidecar has no route either.
	let owner_internal = format!(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n  side:\n    image: x\n    network_mode: \"service:app\"\n{INSIDE_NET}"
	);
	assert!(
		!outbound(&owner_internal)
			.iter()
			.any(|(svc, _)| svc == "side"),
		"{owner_internal}"
	);
	// The same shape with the owner on a routed network: the sidecar shares the
	// namespace, so the audit reports the route it inherits.
	let owner_routed = format!(
		"services:\n  app:\n    image: x\n    networks: [open]\n    x-podup-egress:\n      - host: example.com\n  side:\n    image: x\n    network_mode: \"service:app\"\n{OPEN_NET}"
	);
	let hits = outbound(&owner_routed);
	assert!(
		hits.iter()
			.any(|(svc, reason)| svc == "side" && reason.contains("namespace of `app`")),
		"{hits:#?}"
	);
}

#[test]
fn a_chain_of_eight_links_is_followed_and_nine_is_unknown() {
	let chain = |links: usize| {
		let mut yaml = String::from("services:\n");
		for i in 0..links {
			yaml.push_str(&format!(
				"  s{i}:\n    image: x\n    network_mode: \"service:s{}\"\n",
				i + 1
			));
		}
		yaml.push_str(&format!(
			"  s{links}:\n    image: x\n    networks: [open]\n{OPEN_NET}"
		));
		yaml
	};
	let eight = outbound(&chain(8));
	assert!(
		eight
			.iter()
			.any(|(svc, reason)| svc == "s0" && reason.contains("through the namespace")),
		"{eight:#?}"
	);
	assert!(
		!eight
			.iter()
			.any(|(svc, reason)| svc == "s0" && reason.starts_with("unknown:")),
		"{eight:#?}"
	);
	let nine = outbound(&chain(9));
	assert!(
		nine.iter()
			.any(|(svc, reason)| svc == "s0" && reason.contains("longer than 8 links")),
		"{nine:#?}"
	);
}

#[test]
fn two_containers_with_one_name_leave_the_sharing_unresolved() {
	let yaml = "services:\n  dup1:\n    image: x\n    container_name: dup\n    networks: [open]\n  dup2:\n    image: x\n    container_name: dup\n    networks: [open]\n  side:\n    image: x\n    network_mode: \"container:dup\"\n";
	let hits = outbound(&format!("{yaml}{OPEN_NET}"));
	assert!(
		hits.iter().any(|(svc, reason)| svc == "side"
			&& reason.starts_with("unknown:")
			&& reason.contains("`dup`")),
		"{hits:#?}"
	);
}

#[test]
fn a_service_with_no_network_is_on_the_default_network_and_its_sharer_reports_it() {
	let yaml = "services:\n  app:\n    image: x\n    x-podup-egress: []\n  side:\n    image: x\n    network_mode: \"service:app\"\n";
	let hits = outbound(yaml);
	let side: Vec<_> = hits.iter().filter(|(svc, _)| svc == "side").collect();
	assert_eq!(side.len(), 1, "{hits:#?}");
	assert!(
		side[0].1.contains("through the namespace of `app`"),
		"{hits:#?}"
	);
}

#[test]
fn a_bridge_network_mode_is_a_direct_route() {
	let hits = outbound("services:\n  web:\n    image: x\n    network_mode: bridge\n");
	assert!(
		hits.iter()
			.any(|(svc, reason)| svc == "web" && reason.contains("default bridge")),
		"{hits:#?}"
	);
}

#[test]
fn a_service_sharing_a_job_namespace_is_refused_at_load_so_audit_never_sees_it() {
	let yaml = "services:\n  side:\n    image: x\n    network_mode: \"service:backup\"\njobs:\n  backup:\n    image: x\n    triggers: {manual: true}\n    networks: [open]\n";
	let Err(err) = parse_str(yaml) else {
		panic!("a service sharing a job's namespace must be refused when the file is read");
	};
	assert!(err.to_string().contains("cannot depend on a job"), "{err}");
}

#[test]
fn a_service_joining_a_job_namespace_by_container_name_is_audited() {
	let hits = outbound(
		"services:\n  side:\n    image: x\n    network_mode: \"container:bk\"\njobs:\n  backup:\n    image: x\n    container_name: bk\n    network_mode: host\n    triggers: {manual: true}\n",
	);
	assert!(
		hits.iter()
			.any(|(svc, reason)| svc == "side" && reason.contains("bk")),
		"{hits:#?}"
	);
}

/// The `(service, reason)` pairs of `undeclared_outbound` for an audited file.
fn findings_of(file: &ComposeFile, flags: &'static [&'static str]) -> Vec<(String, String)> {
	audit_file(file, flags)
		.findings
		.into_iter()
		.filter(|f| f.check == "undeclared_outbound")
		.map(|f| (f.service, f.reason))
		.collect()
}

#[test]
fn the_generated_proxy_is_exempt_as_the_loader_writes_it() {
	// The proxy as `add_proxies` writes it: marked, on the routed outbound network.
	let file = parse_str(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n  app-egress:\n    image: x\n    networks: [egress-in-app, egress-out-app]\n    x-podup-egress-proxy: app\nnetworks:\n  inside:\n    internal: true\n  egress-in-app:\n    internal: true\n  egress-out-app: {}\n",
	)
	.expect("compose parses");
	let hits = findings_of(&file, OUTBOUND_OPT_IN);
	assert!(hits.iter().all(|(svc, _)| svc != "app-egress"), "{hits:#?}");
}

#[test]
fn a_service_with_no_networks_is_reported_on_the_default_network() {
	let hits = outbound("services:\n  web:\n    image: x\n");
	assert_eq!(hits.len(), 1, "{hits:#?}");
	assert_eq!(hits[0].0, "web");
	assert!(hits[0].1.contains("network `default`"), "{hits:#?}");
	assert!(hits[0].1.contains("not internal"), "{hits:#?}");
}

#[test]
fn undeclared_outbound_is_silent_without_its_flag() {
	let file = parse_str("services:\n  web:\n    image: x\n").expect("compose parses");
	assert!(findings_of(&file, &[]).is_empty());
}

#[test]
fn a_network_mode_this_build_does_not_know_is_unknown_and_named() {
	let hits = outbound("services:\n  web:\n    image: x\n    network_mode: \"slirp4netns\"\n");
	assert_eq!(hits.len(), 1, "{hits:#?}");
	assert!(hits[0].1.starts_with("unknown:"), "{hits:#?}");
	assert!(hits[0].1.contains("slirp4netns"), "{hits:#?}");
}

#[test]
fn a_shared_namespace_of_a_missing_service_is_unknown_and_named() {
	let hits = outbound("services:\n  web:\n    image: x\n    network_mode: \"service:ghost\"\n");
	assert_eq!(hits.len(), 1, "{hits:#?}");
	assert!(hits[0].1.starts_with("unknown:"), "{hits:#?}");
	assert!(hits[0].1.contains("ghost"), "{hits:#?}");
}

#[test]
fn the_mark_alone_does_not_exempt_a_container() {
	let hits = outbound(
		"services:\n  app:\n    image: x\n  app-egress:\n    image: x\n    network_mode: host\n    x-podup-egress-proxy: app\n",
	);
	assert!(hits.iter().any(|(svc, _)| svc == "app-egress"), "{hits:#?}");
}

#[test]
fn an_empty_egress_declaration_is_still_a_declaration() {
	let hits = outbound(
		"services:\n  web:\n    image: x\n    networks: [open]\n    x-podup-egress: []\nnetworks:\n  open: {}\n",
	);
	assert!(hits.iter().all(|(svc, _)| svc != "web"), "{hits:#?}");
}

#[test]
fn the_registry_gate_is_silent_for_a_routed_service_without_the_flag() {
	let file =
		parse_str("services:\n  web:\n    image: x\n    networks: [open]\nnetworks:\n  open: {}\n")
			.expect("compose parses");
	assert!(findings_of(&file, &[]).is_empty());
}
