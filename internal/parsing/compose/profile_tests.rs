use super::*;
use crate::compose::parse_str;

const NETWORKS: &str = "networks:\n  front:\n";

/// A profiled service on `front` with `extra` service lines after it.
fn profiled(extra: &str) -> String {
	format!("services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\n{extra}{NETWORKS}")
}

fn web(yaml: &str) -> Service {
	parse_str(yaml)
		.expect("the fixture must parse")
		.services
		.swap_remove("web")
		.expect("the fixture declares `web`")
}

fn filled_keys(service: &Service) -> Vec<&str> {
	service
		.profile_filled
		.iter()
		.map(|(k, _)| k.as_str())
		.collect()
}

fn error_text(yaml: &str) -> String {
	match parse_str(yaml) {
		Ok(_) => panic!("expected a refusal for:\n{yaml}"),
		Err(err) => err.to_string(),
	}
}

#[test]
fn the_smallest_profiled_service_gets_every_value() {
	let svc = web(&profiled(""));
	assert_eq!(svc.cap_drop, ["ALL"]);
	assert_eq!(svc.security_opt, ["no-new-privileges:true"]);
	assert_eq!(svc.read_only, Some(true));
	assert_eq!(svc.init, Some(true));
	assert!(matches!(
		&svc.tmpfs,
		StringOrList::Single(t) if t == "/tmp:size=64m,nosuid,nodev"
	));
	assert_eq!(svc.pids_limit, Some(256));
	assert_eq!(svc.mem_limit.as_deref(), Some("512m"));
	assert_eq!(svc.memswap_limit.as_deref(), Some("512m"));
	assert_eq!(svc.cpus.as_deref(), Some("1"));
	assert!(matches!(
		svc.restart,
		Some(RestartPolicy::OnFailure {
			max_attempts: Some(3)
		})
	));
	assert_eq!(svc.userns_mode, None);
	assert_eq!(svc.privileged, None);
	assert_eq!(
		filled_keys(&svc),
		[
			"cap_drop",
			"security_opt",
			"read_only",
			"init",
			"tmpfs",
			"pids_limit",
			"mem_limit",
			"memswap_limit",
			"cpus",
			"restart",
		]
	);
}

#[test]
fn an_unknown_profile_value_is_refused_naming_the_key() {
	let err = error_text("services:\n  web:\n    image: alpine\n    x-podup-profile: paranoid\n");
	assert!(err.contains("x-podup-profile"), "{err}");
	assert!(err.contains("paranoid"), "{err}");
}

#[test]
fn a_profiled_service_without_networks_is_refused() {
	let err = error_text("services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n");
	assert!(err.contains("x-podup-profile"), "{err}");
	assert!(err.contains("networks:"), "{err}");
}

#[test]
fn a_profiled_service_on_default_is_refused() {
	let err = error_text(
		"services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [default]\n",
	);
	assert!(err.contains("x-podup-profile"), "{err}");
	assert!(err.contains("default"), "{err}");
}

#[test]
fn a_profiled_service_on_network_mode_host_is_refused() {
	let err = error_text(
		"services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    network_mode: host\n",
	);
	assert!(err.contains("x-podup-profile"), "{err}");
	assert!(
		err.contains("network_mode") && err.contains("host"),
		"{err}"
	);
}

#[test]
fn network_mode_none_is_accepted_and_filled() {
	let svc = web("services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    network_mode: none\n");
	assert_eq!(svc.network_mode.as_deref(), Some("none"));
	assert_eq!(svc.cap_drop, ["ALL"]);
}

#[test]
fn network_mode_service_is_refused_naming_its_value() {
	let err = error_text("services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    network_mode: service:db\n");
	assert!(
		err.contains("network_mode") && err.contains("service:db"),
		"{err}"
	);
}

#[test]
fn explicit_values_are_kept_and_only_the_absent_ones_are_filled() {
	let svc = web(&profiled(
		"    read_only: false\n    cap_drop: [NET_RAW]\n    init: false\n    mem_limit: 256m\n    restart: unless-stopped\n",
	));
	assert_eq!(svc.read_only, Some(false));
	assert_eq!(svc.cap_drop, ["NET_RAW"]);
	assert_eq!(svc.init, Some(false));
	assert_eq!(svc.mem_limit.as_deref(), Some("256m"));
	assert_eq!(svc.memswap_limit.as_deref(), Some("256m"));
	assert!(matches!(svc.restart, Some(RestartPolicy::UnlessStopped)));
	let mut keys = filled_keys(&svc);
	keys.sort_unstable();
	assert_eq!(
		keys,
		[
			"cpus",
			"memswap_limit",
			"pids_limit",
			"security_opt",
			"tmpfs"
		]
	);
}

#[test]
fn a_deploy_memory_limit_is_respected_and_mirrored_into_swap() {
	let svc = web(&profiled(
		"    deploy:\n      resources:\n        limits:\n          memory: 1g\n",
	));
	assert_eq!(svc.mem_limit, None);
	assert_eq!(svc.memswap_limit.as_deref(), Some("1g"));
	assert_eq!(svc.pids_limit, Some(256));
	assert_eq!(svc.cpus.as_deref(), Some("1"));
}

#[test]
fn a_deploy_pid_limit_is_respected() {
	let svc = web(&profiled(
		"    deploy:\n      resources:\n        limits:\n          pids: 99\n",
	));
	assert_eq!(svc.pids_limit, None);
}

#[test]
fn a_security_opt_without_no_new_privileges_gets_it_appended() {
	let svc = web(&profiled("    security_opt: [label:disable]\n"));
	assert_eq!(
		svc.security_opt,
		["label:disable", "no-new-privileges:true"]
	);
}

#[test]
fn a_security_opt_that_already_has_no_new_privileges_is_unchanged() {
	let svc = web(&profiled("    security_opt: [no-new-privileges:true]\n"));
	assert_eq!(svc.security_opt, ["no-new-privileges:true"]);
	assert!(!filled_keys(&svc).contains(&"security_opt"));
}

#[test]
fn an_explicit_empty_security_opt_is_unchanged() {
	let svc = web(&profiled("    security_opt: []\n"));
	assert!(svc.security_opt.is_empty());
	assert!(!filled_keys(&svc).contains(&"security_opt"));
}

#[test]
fn an_explicit_empty_cap_drop_is_unchanged() {
	let svc = web(&profiled("    cap_drop: []\n"));
	assert!(svc.cap_drop.is_empty());
	assert!(!filled_keys(&svc).contains(&"cap_drop"));
}

#[test]
fn an_explicit_empty_tmpfs_is_unchanged() {
	let svc = web(&profiled("    tmpfs: []\n"));
	assert!(svc.tmpfs.is_empty());
	assert!(!filled_keys(&svc).contains(&"tmpfs"));
}

#[test]
fn a_volume_mounting_tmp_suppresses_the_profile_tmpfs() {
	for volumes in [
		"[data:/tmp]",
		"[./x:/tmp/]",
		"\n      - type: volume\n        source: data\n        target: /tmp\n",
	] {
		let svc = web(&profiled(&format!("    volumes: {volumes}\n")));
		assert!(svc.tmpfs.is_empty(), "{volumes}");
		assert!(!filled_keys(&svc).contains(&"tmpfs"), "{volumes}");
	}
}

#[test]
fn a_volume_below_tmp_does_not_suppress_the_profile_tmpfs() {
	let svc = web(&profiled("    volumes: [data:/tmp/cache]\n"));
	assert!(matches!(&svc.tmpfs, StringOrList::Single(t) if t == "/tmp:size=64m,nosuid,nodev"));
}

#[test]
fn a_profiled_job_fills_everything_but_the_restart_policy() {
	let yaml = format!(
		"{}jobs:\n  j:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\n    triggers:\n      manual: true\n",
		profiled("")
	);
	let file = parse_str(&yaml).expect("the fixture must parse");
	let job = &file.jobs["j"].service;
	assert_eq!(job.cap_drop, ["ALL"]);
	assert_eq!(job.read_only, Some(true));
	assert_eq!(job.pids_limit, Some(256));
	assert_eq!(job.restart, None);
	assert!(!filled_keys(job).contains(&"restart"));
}

#[test]
fn applying_the_profile_twice_fills_nothing_the_second_time() {
	let mut file = parse_str(&profiled("")).expect("the fixture must parse");
	let once = format!("{:?}", file.services["web"]);
	apply(&mut file).expect("a second run must not refuse");
	assert_eq!(format!("{:?}", file.services["web"]), once);
}

#[test]
fn a_blank_mem_limit_counts_as_absent_and_the_swap_follows_the_filled_limit() {
	let svc = web(&profiled("    mem_limit: \"\"\n"));
	assert_eq!(svc.mem_limit.as_deref(), Some("512m"));
	assert_eq!(svc.memswap_limit.as_deref(), Some("512m"));
	assert!(filled_keys(&svc).contains(&"mem_limit"));
}

#[test]
fn a_blank_cpus_counts_as_absent() {
	let svc = web(&profiled("    cpus: \"  \"\n"));
	assert_eq!(svc.cpus.as_deref(), Some("1"));
	assert!(filled_keys(&svc).contains(&"cpus"));
}

#[test]
fn a_declared_cpu_quota_leaves_the_cpu_limit_unfilled() {
	let svc = web(&profiled("    cpu_quota: 50000\n"));
	assert_eq!(svc.cpus, None);
	assert!(!filled_keys(&svc).contains(&"cpus"));
}

#[test]
fn a_deploy_cpu_limit_leaves_the_cpu_limit_unfilled() {
	let svc = web(&profiled(
		"    deploy:\n      resources:\n        limits:\n          cpus: \"0.5\"\n",
	));
	assert_eq!(svc.cpus, None);
	assert!(!filled_keys(&svc).contains(&"cpus"));
}

#[test]
fn a_blank_deploy_cpu_limit_does_not_count_as_declared() {
	let svc = web(&profiled(
		"    deploy:\n      resources:\n        limits:\n          cpus: \"  \"\n",
	));
	assert_eq!(svc.cpus.as_deref(), Some("1"));
}

#[test]
fn a_deploy_restart_policy_is_a_declared_restart() {
	let svc = web(&profiled(
		"    deploy:\n      restart_policy:\n        condition: on-failure\n",
	));
	assert_eq!(svc.restart, None);
	assert!(!filled_keys(&svc).contains(&"restart"));
}

#[test]
fn no_new_privileges_switched_off_is_left_as_written_in_both_spellings() {
	for entry in ["no-new-privileges:false", "no-new-privileges=false"] {
		let svc = web(&profiled(&format!("    security_opt: [{entry}]\n")));
		assert_eq!(svc.security_opt, [entry], "{entry}");
		assert!(!filled_keys(&svc).contains(&"security_opt"), "{entry}");
	}
}

#[test]
fn a_profiled_and_an_unprofiled_service_do_not_share_fills() {
	let file = parse_str(
		"services:\n  app:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\n  plain:\n    image: alpine\n    networks: [front]\nnetworks:\n  front:\n",
	)
	.expect("the fixture must parse");
	assert_eq!(file.services["app"].cap_drop, ["ALL"]);
	assert!(file.services["plain"].cap_drop.is_empty());
	assert!(file.services["plain"].profile_filled.is_empty());
	assert!(!file.services["app"].profile_filled.is_empty());
}

#[test]
fn a_job_with_an_explicit_empty_cap_drop_keeps_it() {
	let file = parse_str(
		"services:\n  app:\n    image: alpine\n    networks: [front]\njobs:\n  j:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\n    cap_drop: []\n    triggers:\n      manual: true\nnetworks:\n  front:\n",
	)
	.expect("the fixture must parse");
	let job = &file.jobs["j"].service;
	assert!(job.cap_drop.is_empty());
	assert!(job.declared("cap_drop"));
	assert!(!job.profile_filled.iter().any(|(key, _)| key == "cap_drop"));
}

#[test]
fn a_profiled_service_on_front_and_default_is_refused() {
	let err = error_text(
		"services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front, default]\nnetworks:\n  front:\n",
	);
	assert!(err.contains("x-podup-profile"), "{err}");
	assert!(err.contains("default"), "{err}");
}

#[test]
fn a_declared_cpuset_counts_as_a_cpu_limit() {
	let svc = web(&profiled("    cpuset: \"0\"\n"));
	assert_eq!(svc.cpus, None);
	assert!(!filled_keys(&svc).contains(&"cpus"));
}

#[test]
fn a_blank_deploy_memory_limit_counts_as_absent() {
	let svc = web(&profiled(
		"    deploy:\n      resources:\n        limits:\n          memory: \"  \"\n",
	));
	assert_eq!(svc.mem_limit.as_deref(), Some("512m"));
	assert_eq!(svc.memswap_limit.as_deref(), Some("512m"));
}

#[test]
fn a_blank_mem_limit_with_a_deploy_limit_keeps_the_deploy_limit_and_swaps_against_it() {
	let svc = web(&profiled(
		"    mem_limit: \" \"\n    deploy:\n      resources:\n        limits:\n          memory: 1g\n",
	));
	assert_eq!(svc.mem_limit, None);
	assert_eq!(svc.memswap_limit.as_deref(), Some("1g"));
	assert!(!filled_keys(&svc).contains(&"mem_limit"));
}

#[test]
fn an_extends_that_changes_the_profile_to_an_unknown_value_is_refused() {
	let err = error_text(
		"services:\n  base:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\n  app:\n    extends: base\n    x-podup-profile: paranoid\nnetworks:\n  front:\n",
	);
	assert!(err.contains("paranoid"), "{err}");
	assert!(err.contains("x-podup-profile"), "{err}");
}
