use std::collections::{HashMap, HashSet};

use super::restart_dependents::{dependents_to_restart, Replica, ServiceOutcome};
use crate::compose::types::ComposeFile;

const WEB_RESTARTS_ON_FPM: &str = "services:\n  fpm:\n    image: x\n  web:\n    image: x\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n";

fn file(yaml: &str) -> ComposeFile {
	crate::parse_str(yaml).unwrap()
}

fn set(names: &[&str]) -> HashSet<String> {
	names.iter().map(|s| s.to_string()).collect()
}

/// Running containers by service, as `running_replicas` builds them.
fn running(pairs: &[(&str, &[&str])]) -> HashMap<String, Vec<String>> {
	pairs
		.iter()
		.map(|(service, names)| {
			(
				service.to_string(),
				names.iter().map(|n| n.to_string()).collect(),
			)
		})
		.collect()
}

fn replaced() -> ServiceOutcome {
	ServiceOutcome {
		replaced: true,
		..Default::default()
	}
}

fn kept(names: &[&str]) -> ServiceOutcome {
	ServiceOutcome {
		kept: names.iter().map(|n| n.to_string()).collect(),
		..Default::default()
	}
}

/// The plan as sorted `(service, containers)` pairs, for readable assertions.
fn plan(
	yaml: &str,
	actions: &[(&str, ServiceOutcome)],
	enabled: &[&str],
	live: &HashMap<String, Vec<String>>,
	no_deps: bool,
) -> Vec<(String, Vec<String>)> {
	let actions: HashMap<String, ServiceOutcome> = actions
		.iter()
		.map(|(n, o)| (n.to_string(), o.clone()))
		.collect();
	let mut out: Vec<(String, Vec<String>)> =
		dependents_to_restart(&file(yaml), &actions, &set(enabled), live, no_deps)
			.into_iter()
			.collect();
	out.sort();
	out
}

fn pair(service: &str, names: &[&str]) -> (String, Vec<String>) {
	(
		service.to_string(),
		names.iter().map(|n| n.to_string()).collect(),
	)
}

#[test]
fn replaced_dependency_restarts_every_running_replica_of_an_untouched_dependent() {
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced())],
		&["fpm", "web"],
		&running(&[("fpm", &["fpm-1"]), ("web", &["web-1", "web-2"])]),
		false,
	);
	assert_eq!(got, vec![pair("web", &["web-1", "web-2"])]);
}

#[test]
fn dependent_without_restart_true_is_not_restarted() {
	let explicit_false = WEB_RESTARTS_ON_FPM.replace("restart: true", "restart: false");
	let list_form =
		"services:\n  fpm:\n    image: x\n  web:\n    image: x\n    depends_on: [fpm]\n";
	for yaml in [explicit_false.as_str(), list_form] {
		let got = plan(
			yaml,
			&[("fpm", replaced())],
			&["fpm", "web"],
			&running(&[("web", &["web-1"])]),
			false,
		);
		assert!(got.is_empty(), "restart false or absent: got {got:?}");
	}
}

#[test]
fn dependency_that_was_not_replaced_restarts_nothing() {
	// A created or kept dependency cascades to nothing, and an empty set of
	// causes must not fall through to "restart every service".
	for outcome in [ServiceOutcome::default(), kept(&["fpm-1"])] {
		let got = plan(
			WEB_RESTARTS_ON_FPM,
			&[("fpm", outcome.clone())],
			&["fpm", "web"],
			&running(&[("fpm", &["fpm-1"]), ("web", &["web-1"])]),
			false,
		);
		assert!(got.is_empty(), "{outcome:?} dependency: got {got:?}");
	}
	let none = plan(
		WEB_RESTARTS_ON_FPM,
		&[],
		&["fpm", "web"],
		&running(&[("web", &["web-1"])]),
		false,
	);
	assert!(none.is_empty());
}

#[test]
fn mixed_replaced_and_kept_replicas_restart_only_the_kept_one() {
	// web-1 was replaced by this run and web-2 was left as it was: web-2 still
	// points at the old fpm, so it is the one that restarts.
	let web = ServiceOutcome {
		replaced: true,
		kept: vec!["web-2".into()],
		..Default::default()
	};
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced()), ("web", web)],
		&["fpm", "web"],
		&running(&[("fpm", &["fpm-1"]), ("web", &["web-1", "web-2"])]),
		false,
	);
	assert_eq!(got, vec![pair("web", &["web-2"])]);
}

#[test]
fn mixed_created_and_kept_replicas_restart_only_the_kept_one() {
	// A scale-up created web-2 in this run; web-1 was left as it was.
	let web = ServiceOutcome {
		created: true,
		kept: vec!["web-1".into()],
		..Default::default()
	};
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced()), ("web", web)],
		&["fpm", "web"],
		&running(&[("fpm", &["fpm-1"]), ("web", &["web-1", "web-2"])]),
		false,
	);
	assert_eq!(got, vec![pair("web", &["web-1"])]);
}

#[test]
fn dependent_whose_replicas_are_all_new_is_not_restarted() {
	let web = ServiceOutcome {
		replaced: true,
		created: true,
		kept: vec![],
	};
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced()), ("web", web)],
		&["fpm", "web"],
		&running(&[("fpm", &["fpm-1"]), ("web", &["web-1", "web-2"])]),
		false,
	);
	assert!(got.is_empty(), "all replicas new: got {got:?}");
}

#[test]
fn chain_of_two_restarts_one_hop_like_restart() {
	// A depends on B (restart: true), B depends on C (restart: true). Replacing
	// C cascades to B only, the same one hop `restart` makes.
	let chain = "services:\n  c:\n    image: x\n  b:\n    image: x\n    depends_on:\n      c:\n        condition: service_started\n        restart: true\n  a:\n    image: x\n    depends_on:\n      b:\n        condition: service_started\n        restart: true\n";
	let got = plan(
		chain,
		&[("c", replaced())],
		&["a", "b", "c"],
		&running(&[("a", &["a-1"]), ("b", &["b-1"]), ("c", &["c-1"])]),
		false,
	);
	assert_eq!(got, vec![pair("b", &["b-1"])]);
}

#[test]
fn no_deps_restarts_no_dependent() {
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced())],
		&["fpm", "web"],
		&running(&[("web", &["web-1"])]),
		true,
	);
	assert!(got.is_empty());
}

#[test]
fn stopped_or_one_off_dependent_is_not_restarted() {
	// A stopped dependent is absent from the running map, and a one-off run
	// container is filtered out before the map is built.
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced())],
		&["fpm", "web"],
		&running(&[("fpm", &["fpm-1"])]),
		false,
	);
	assert!(got.is_empty(), "no running web: got {got:?}");
}

#[test]
fn dependent_outside_the_active_profiles_is_not_restarted() {
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced())],
		&["fpm"],
		&running(&[("web", &["web-1"])]),
		false,
	);
	assert!(got.is_empty(), "inactive profile: got {got:?}");
}

#[test]
fn replica_outcomes_fold_into_the_service_facts() {
	let mut outcome = ServiceOutcome::default();
	outcome.absorb(Replica::Kept("web-1".into()));
	outcome.absorb(Replica::Replaced);
	outcome.absorb(Replica::Created);
	assert!(outcome.replaced && outcome.created);
	assert_eq!(outcome.kept, vec!["web-1".to_string()]);
}

#[test]
fn scheduled_dependent_with_two_kept_replicas_restarts_both() {
	let web = ServiceOutcome {
		kept: vec!["web-1".into(), "web-2".into()],
		..Default::default()
	};
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced()), ("web", web)],
		&["fpm", "web"],
		&running(&[("fpm", &["fpm-1"]), ("web", &["web-1", "web-2"])]),
		false,
	);
	assert_eq!(got, vec![pair("web", &["web-1", "web-2"])]);
}

#[test]
fn network_mode_dependent_is_restarted_when_db_is_replaced() {
	// `network_mode: service:db` is an implicit restart dependency, as the
	// cascade of `restart` already treats it (pinned by
	// `restart_service_set_includes_implicit_link_but_not_implicit_volumes_from`
	// in parallel/tests/restart_set.rs).
	let yaml =
		"services:\n  db:\n    image: x\n  web:\n    image: x\n    network_mode: \"service:db\"\n";
	let got = plan(
		yaml,
		&[("db", replaced())],
		&["db", "web"],
		&running(&[("db", &["db-1"]), ("web", &["web-1"])]),
		false,
	);
	assert_eq!(got, vec![pair("web", &["web-1"])]);
}

#[test]
fn absorbing_two_kept_replicas_keeps_both_names_in_order() {
	let mut outcome = ServiceOutcome::default();
	outcome.absorb(Replica::Kept("web-1".into()));
	outcome.absorb(Replica::Kept("web-2".into()));
	assert_eq!(outcome.kept, vec!["web-1".to_string(), "web-2".to_string()]);
	assert!(!outcome.replaced && !outcome.created);
}

#[test]
fn a_dependent_of_two_replaced_causes_is_listed_once() {
	let yaml = "services:\n  fpm:\n    image: x\n  db:\n    image: x\n  web:\n    image: x\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n      db:\n        condition: service_started\n        restart: true\n";
	let got = plan(
		yaml,
		&[("fpm", replaced()), ("db", replaced())],
		&["fpm", "db", "web"],
		&running(&[("fpm", &["fpm-1"]), ("db", &["db-1"]), ("web", &["web-1"])]),
		false,
	);
	assert_eq!(got, vec![pair("web", &["web-1"])]);
}

#[test]
fn a_dependent_replaced_with_nothing_kept_restarts_nothing() {
	let web = ServiceOutcome {
		replaced: true,
		kept: vec![],
		..Default::default()
	};
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced()), ("web", web)],
		&["fpm", "web"],
		&running(&[("fpm", &["fpm-1"]), ("web", &["web-1"])]),
		false,
	);
	assert!(got.is_empty(), "replaced, nothing kept: got {got:?}");
}

#[test]
fn a_scale_up_dependent_created_with_nothing_kept_restarts_nothing() {
	let web = ServiceOutcome {
		created: true,
		..Default::default()
	};
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced()), ("web", web)],
		&["fpm", "web"],
		&running(&[("fpm", &["fpm-1"]), ("web", &["web-1", "web-2"])]),
		false,
	);
	assert!(got.is_empty(), "created only: got {got:?}");
}

/// `required: false` only decides whether a failed wait aborts `up`; it does
/// not clear `restart: true`, so the dependent is still restarted.
#[test]
fn an_optional_dependency_with_restart_true_is_restarted() {
	let yaml = "services:\n  fpm:\n    image: x\n  web:\n    image: x\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n        required: false\n";
	let got = plan(
		yaml,
		&[("fpm", replaced())],
		&["fpm", "web"],
		&running(&[("web", &["web-1"])]),
		false,
	);
	assert_eq!(got, vec![pair("web", &["web-1"])]);
}

#[test]
fn two_dependents_of_one_replaced_cause_are_both_restarted() {
	let yaml = "services:\n  fpm:\n    image: x\n  web:\n    image: x\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n  worker:\n    image: x\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n";
	let got = plan(
		yaml,
		&[("fpm", replaced())],
		&["fpm", "web", "worker"],
		&running(&[
			("fpm", &["fpm-1"]),
			("web", &["web-1"]),
			("worker", &["worker-1"]),
		]),
		false,
	);
	assert_eq!(
		got,
		vec![pair("web", &["web-1"]), pair("worker", &["worker-1"])]
	);
}

/// `b` is a cause itself and also a dependent of `c`: `a` is in the cascade
/// because `b` was replaced, and `b`'s kept replica restarts while its
/// replaced one does not.
#[test]
fn a_cause_that_is_a_dependent_of_another_cause_restarts_only_its_kept_replica() {
	let chain = "services:\n  c:\n    image: x\n  b:\n    image: x\n    depends_on:\n      c:\n        condition: service_started\n        restart: true\n  a:\n    image: x\n    depends_on:\n      b:\n        condition: service_started\n        restart: true\n";
	let b = ServiceOutcome {
		replaced: true,
		kept: vec!["b-2".into()],
		..Default::default()
	};
	let got = plan(
		chain,
		&[("c", replaced()), ("b", b)],
		&["a", "b", "c"],
		&running(&[("a", &["a-1"]), ("b", &["b-1", "b-2"]), ("c", &["c-1"])]),
		false,
	);
	assert_eq!(got, vec![pair("a", &["a-1"]), pair("b", &["b-2"])]);
}

/// `volumes_from` is not a restart dependency: `restart` does not cascade to
/// it (pinned by `restart_service_set_includes_implicit_link_but_not_implicit_volumes_from`),
/// and `up` agrees.
#[test]
fn a_volumes_from_only_dependent_is_not_restarted_by_up_either() {
	let yaml = "services:\n  db:\n    image: x\n  app:\n    image: x\n    volumes_from: [\"db\"]\n";
	let got = plan(
		yaml,
		&[("db", replaced())],
		&["db", "app"],
		&running(&[("db", &["db-1"]), ("app", &["app-1"])]),
		false,
	);
	assert!(got.is_empty(), "volumes_from does not cascade: got {got:?}");
}

#[test]
fn a_dependent_of_two_causes_is_restarted_when_only_one_is_replaced() {
	let yaml = "services:\n  fpm:\n    image: x\n  db:\n    image: x\n  web:\n    image: x\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n      db:\n        condition: service_started\n        restart: true\n";
	let got = plan(
		yaml,
		&[("fpm", replaced())],
		&["fpm", "db", "web"],
		&running(&[("fpm", &["fpm-1"]), ("db", &["db-1"]), ("web", &["web-1"])]),
		false,
	);
	assert_eq!(got, vec![pair("web", &["web-1"])]);
}

/// A legacy `links:` entry cascades a restart as `restart` does: the cascade
/// set of `restart` and the plan of `up` both include the linking service.
#[test]
fn a_dependent_through_links_is_restarted_as_restart_does() {
	let yaml = "services:\n  db:\n    image: x\n  web:\n    image: x\n    links: [db]\n";
	let (cascade, _) = crate::engine::lifecycle::parallel::restart_service_set(
		&file(yaml),
		&["db".to_string()],
		false,
	);
	assert!(
		cascade.contains("web"),
		"restart cascades through links: {cascade:?}"
	);
	let got = plan(
		yaml,
		&[("db", replaced())],
		&["db", "web"],
		&running(&[("db", &["db-1"]), ("web", &["web-1"])]),
		false,
	);
	assert_eq!(got, vec![pair("web", &["web-1"])], "up agrees with restart");
}

/// The plan is built from running containers, so a kept replica that is not
/// running (an exited `web-2`) is never planned, even though it is kept.
#[test]
fn a_kept_replica_that_is_not_running_is_never_planned() {
	let web = ServiceOutcome {
		kept: vec!["web-2".into()],
		..Default::default()
	};
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced()), ("web", web)],
		&["fpm", "web"],
		&running(&[("fpm", &["fpm-1"]), ("web", &["web-1"])]),
		false,
	);
	assert!(
		got.is_empty(),
		"web-2 is not running, so nothing restarts: got {got:?}"
	);
}

#[test]
fn a_dependency_created_in_this_run_restarts_nothing() {
	let fpm = ServiceOutcome {
		created: true,
		..Default::default()
	};
	let web = ServiceOutcome {
		kept: vec!["web-1".into()],
		..Default::default()
	};
	let got = plan(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", fpm), ("web", web)],
		&["fpm", "web"],
		&running(&[("fpm", &["fpm-1"]), ("web", &["web-1"])]),
		false,
	);
	assert!(got.is_empty(), "no cause was replaced: got {got:?}");
}
