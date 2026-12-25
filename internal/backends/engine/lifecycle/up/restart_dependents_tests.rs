use std::collections::{HashMap, HashSet};

use super::restart_dependents::{dependents_to_restart, ServiceOutcome};
use crate::compose::types::ComposeFile;

const WEB_RESTARTS_ON_FPM: &str = "services:\n  fpm:\n    image: x\n  web:\n    image: x\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n";

fn file(yaml: &str) -> ComposeFile {
	crate::parse_str(yaml).unwrap()
}

fn set(names: &[&str]) -> HashSet<String> {
	names.iter().map(|s| s.to_string()).collect()
}

/// Running containers by service, as `running_replicas` builds them: each name with
/// its id, which is `id-<name>` here unless the test says otherwise.
fn running(pairs: &[(&str, &[&str])]) -> HashMap<String, Vec<(String, String)>> {
	pairs
		.iter()
		.map(|(service, names)| {
			(
				service.to_string(),
				names
					.iter()
					.map(|n| (n.to_string(), format!("id-{n}")))
					.collect(),
			)
		})
		.collect()
}

fn replaced() -> ServiceOutcome {
	ServiceOutcome { replaced: true }
}

/// The plan as sorted `(service, containers)` pairs. Every listed container counts
/// as part of the project's first listing, so each live replica is a candidate.
fn plan(
	yaml: &str,
	actions: &[(&str, ServiceOutcome)],
	enabled: &[&str],
	live: &HashMap<String, Vec<(String, String)>>,
	no_deps: bool,
) -> Vec<(String, Vec<String>)> {
	let first: Vec<&str> = live.values().flatten().map(|(_, id)| id.as_str()).collect();
	plan_with_first(yaml, actions, enabled, live, &first, no_deps)
}

/// The plan for `live` when only the ids in `first` were in the first listing.
fn plan_with_first(
	yaml: &str,
	actions: &[(&str, ServiceOutcome)],
	enabled: &[&str],
	live: &HashMap<String, Vec<(String, String)>>,
	first: &[&str],
	no_deps: bool,
) -> Vec<(String, Vec<String>)> {
	let actions: HashMap<String, ServiceOutcome> = actions
		.iter()
		.map(|(n, o)| (n.to_string(), o.clone()))
		.collect();
	let first: HashSet<String> = first.iter().map(|id| id.to_string()).collect();
	let mut out: Vec<(String, Vec<String>)> =
		dependents_to_restart(&file(yaml), &actions, &set(enabled), live, &first, no_deps)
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
	// A dependency that was not replaced cascades to nothing, and an empty set of
	// causes must not fall through to "restart every service".
	for outcome in [
		ServiceOutcome::default(),
		ServiceOutcome { replaced: false },
	] {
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
/// The candidates are the live replicas whose id was in the first listing: `web-1`
/// carries the id it had before the run, so it is restarted once.
#[test]
fn a_live_replica_with_an_id_from_the_first_listing_is_restarted() {
	let live = running(&[("fpm", &["fpm-1"]), ("web", &["web-1"])]);
	let got = plan_with_first(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced())],
		&["fpm", "web"],
		&live,
		&["id-fpm-1", "id-web-1"],
		false,
	);
	assert_eq!(got, vec![pair("web", &["web-1"])]);
}

/// A live replica whose id is not in the first listing was created by this run: it
/// is never restarted, whatever its name.
#[test]
fn a_live_replica_with_a_new_id_is_not_restarted() {
	let live = running(&[("fpm", &["fpm-1"]), ("web", &["web-1"])]);
	let got = plan_with_first(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced())],
		&["fpm", "web"],
		&live,
		&["id-fpm-1"],
		false,
	);
	assert!(got.is_empty(), "web-1 was created by this run: {got:?}");
}

/// One service with an old and a new replica: only the old one is restarted.
#[test]
fn old_and_new_replicas_of_one_service_restart_only_the_old_one() {
	let live = running(&[("fpm", &["fpm-1"]), ("web", &["web-1", "web-2"])]);
	let got = plan_with_first(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced())],
		&["fpm", "web"],
		&live,
		&["id-fpm-1", "id-web-1"],
		false,
	);
	assert_eq!(got, vec![pair("web", &["web-1"])]);
}

/// A replica that reuses the name of a container the first listing had, with a new
/// id, is a new container: the name does not make it a candidate.
#[test]
fn a_reused_name_with_a_new_id_is_not_a_candidate() {
	let mut live = HashMap::new();
	live.insert(
		"web".to_string(),
		vec![("web-1".to_string(), "new-7".to_string())],
	);
	let got = plan_with_first(
		WEB_RESTARTS_ON_FPM,
		&[("fpm", replaced())],
		&["fpm", "web"],
		&live,
		&["id-web-1"],
		false,
	);
	assert!(got.is_empty(), "{got:?}");
}

/// `c` requires nothing; `b` requires `c` and `a` requires `b`, all with restart edges.
const CHAIN_C_B_A: &str = "services:\n  c:\n    image: x\n  b:\n    image: x\n    depends_on:\n      c:\n        condition: service_started\n        restart: true\n  a:\n    image: x\n    depends_on:\n      b:\n        condition: service_started\n        restart: true\n";

/// `c` and `b` are causes. `a` depends on the cause `b`, so its old replica is a
/// candidate; `b-2` depends on the cause `c` and is a candidate; `b-1` was recreated
/// by this run under a new id and is never restarted.
#[test]
fn a_cause_that_is_a_dependent_of_another_cause_restarts_its_old_replicas_only() {
	let actions = [("c", replaced()), ("b", replaced())];
	let live = HashMap::from([
		(
			"a".to_string(),
			vec![("a-1".to_string(), "id-a-1".to_string())],
		),
		(
			"b".to_string(),
			vec![
				("b-2".to_string(), "id-b-2".to_string()),
				("b-1".to_string(), "new-b-1".to_string()),
			],
		),
		(
			"c".to_string(),
			vec![("c-1".to_string(), "id-c-1".to_string())],
		),
	]);
	let got = plan_with_first(
		CHAIN_C_B_A,
		&actions,
		&["a", "b", "c"],
		&live,
		&["id-c-1", "id-b-1", "id-b-2", "id-a-1"],
		false,
	);
	assert_eq!(got, vec![pair("a", &["a-1"]), pair("b", &["b-2"])]);
}
