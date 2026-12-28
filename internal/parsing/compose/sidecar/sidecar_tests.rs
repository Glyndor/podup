//! The shared helpers write a network and a dependency the same way for both
//! sidecars: each case below pins one shape the helpers must leave behind.

use indexmap::IndexMap;
use serde::Serialize;

use super::{
	add_dependency, attach_network, check_live_names, check_namespace, check_network,
	config_name_fits, detach_network, remove_dependency, same_network, same_yaml, Generated,
	Refusals,
};
use crate::compose::types::{
	ComposeFile, DependsOn, DependsOnCondition, NetworkConfig, ServiceCondition,
	ServiceNetworkConfig, ServiceNetworks,
};
use crate::error::ComposeError;

/// A dependency entry as `add_dependency` writes it.
fn generated(restart: Option<bool>) -> DependsOnCondition {
	DependsOnCondition {
		condition: ServiceCondition::ServiceStarted,
		restart,
		required: None,
	}
}

/// A network attachment with a static IPv4 address.
fn with_ipv4(address: &str) -> ServiceNetworkConfig {
	serde_yaml::from_str(&format!("ipv4_address: {address}")).expect("the address parses")
}

/// A map of dependencies with the given entries, in order.
fn map(entries: Vec<(&str, DependsOnCondition)>) -> DependsOn {
	DependsOn::Map(
		entries
			.into_iter()
			.map(|(name, entry)| (name.to_string(), entry))
			.collect::<IndexMap<_, _>>(),
	)
}

#[test]
fn remove_dependency_keeps_an_entry_with_another_condition() {
	let mut depends = map(vec![(
		"app-egress",
		DependsOnCondition {
			condition: ServiceCondition::ServiceHealthy,
			restart: Some(true),
			required: None,
		},
	)]);
	remove_dependency(&mut depends, "app-egress", Some(true));
	let DependsOn::Map(entries) = &depends else {
		panic!("the entry is kept in the map form");
	};
	assert_eq!(
		entries["app-egress"].condition,
		ServiceCondition::ServiceHealthy
	);
	assert_eq!(entries.len(), 1);
}

#[test]
fn remove_dependency_keeps_an_entry_with_another_restart() {
	let mut depends = map(vec![("app-egress", generated(Some(false)))]);
	remove_dependency(&mut depends, "app-egress", Some(true));
	let DependsOn::Map(entries) = &depends else {
		panic!("the entry is kept in the map form");
	};
	assert_eq!(entries["app-egress"].restart, Some(false));
}

#[test]
fn remove_dependency_keeps_an_entry_the_author_made_required() {
	let mut depends = map(vec![(
		"app-egress",
		DependsOnCondition {
			condition: ServiceCondition::ServiceStarted,
			restart: Some(true),
			required: Some(false),
		},
	)]);
	remove_dependency(&mut depends, "app-egress", Some(true));
	let DependsOn::Map(entries) = &depends else {
		panic!("the entry is kept in the map form");
	};
	assert_eq!(entries["app-egress"].required, Some(false));
}

#[test]
fn remove_dependency_takes_out_the_generated_entry_and_keeps_the_order() {
	let mut depends = map(vec![
		("db", generated(None)),
		("app-egress", generated(Some(true))),
		("cache", generated(None)),
	]);
	remove_dependency(&mut depends, "app-egress", Some(true));
	let DependsOn::Map(entries) = &depends else {
		panic!("the others stay in the map form");
	};
	let names: Vec<&str> = entries.keys().map(String::as_str).collect();
	assert_eq!(names, ["db", "cache"]);
}

#[test]
fn remove_dependency_makes_a_map_with_only_the_generated_entry_empty() {
	let mut depends = map(vec![("app-egress", generated(Some(true)))]);
	remove_dependency(&mut depends, "app-egress", Some(true));
	assert!(matches!(depends, DependsOn::Empty));
}

#[test]
fn remove_dependency_drops_the_name_from_a_list() {
	let mut depends = DependsOn::List(vec!["app-egress".to_string(), "db".to_string()]);
	remove_dependency(&mut depends, "app-egress", Some(true));
	assert!(matches!(&depends, DependsOn::List(names) if names == &["db".to_string()]));
}

#[test]
fn remove_dependency_makes_a_list_with_only_the_name_empty() {
	let mut depends = DependsOn::List(vec!["app-egress".to_string()]);
	remove_dependency(&mut depends, "app-egress", Some(true));
	assert!(matches!(depends, DependsOn::Empty));
}

#[test]
fn add_dependency_keeps_the_condition_of_an_authors_entry() {
	let mut depends = map(vec![(
		"app-egress",
		DependsOnCondition {
			condition: ServiceCondition::ServiceHealthy,
			restart: None,
			required: None,
		},
	)]);
	add_dependency(&mut depends, "app-egress", Some(true));
	let DependsOn::Map(entries) = &depends else {
		panic!("the dependency is a map");
	};
	assert_eq!(entries.len(), 1);
	assert_eq!(
		entries["app-egress"].condition,
		ServiceCondition::ServiceHealthy
	);
	assert_eq!(entries["app-egress"].restart, Some(true));
}

#[test]
fn add_dependency_widens_a_list_with_the_name_first_and_the_sidecar_after() {
	let mut depends = DependsOn::List(vec!["db".to_string()]);
	add_dependency(&mut depends, "app-egress", Some(true));
	let DependsOn::Map(entries) = &depends else {
		panic!("the list is widened to a map");
	};
	let names: Vec<&str> = entries.keys().map(String::as_str).collect();
	assert_eq!(names, ["db", "app-egress"]);
	assert_eq!(entries["db"].condition, ServiceCondition::ServiceStarted);
	assert_eq!(entries["db"].restart, None);
	assert_eq!(entries["app-egress"].restart, Some(true));
}

#[test]
fn add_dependency_on_a_list_holding_the_name_gives_one_entry_with_restart() {
	let mut depends = DependsOn::List(vec!["app-egress".to_string()]);
	add_dependency(&mut depends, "app-egress", Some(true));
	let DependsOn::Map(entries) = &depends else {
		panic!("the list is widened to a map");
	};
	assert_eq!(entries.len(), 1);
	assert_eq!(entries["app-egress"].restart, Some(true));
}

#[test]
fn add_dependency_writes_no_restart_when_asked_for_none() {
	let mut depends = DependsOn::List(vec!["app-egress".to_string()]);
	add_dependency(&mut depends, "app-egress", None);
	let DependsOn::Map(entries) = &depends else {
		panic!("the list is widened to a map");
	};
	assert_eq!(entries["app-egress"].restart, None);
}

#[test]
fn attach_network_on_an_absent_field_gives_a_list_with_the_name() {
	let mut networks = ServiceNetworks::Empty;
	attach_network(&mut networks, "inside");
	assert!(matches!(&networks, ServiceNetworks::List(names) if names == &["inside".to_string()]));
}

#[test]
fn attach_network_leaves_a_list_that_already_has_the_name_unchanged() {
	let mut networks = ServiceNetworks::List(vec!["inside".to_string()]);
	attach_network(&mut networks, "inside");
	assert!(matches!(&networks, ServiceNetworks::List(names) if names == &["inside".to_string()]));
}

#[test]
fn attach_network_keeps_the_address_of_another_network_in_a_map() {
	let mut networks = ServiceNetworks::Map(
		[("a".to_string(), Some(with_ipv4("10.0.0.5")))]
			.into_iter()
			.collect(),
	);
	attach_network(&mut networks, "b");
	let ServiceNetworks::Map(map) = &networks else {
		panic!("the field stays a map");
	};
	let names: Vec<&str> = map.keys().map(String::as_str).collect();
	assert_eq!(names, ["a", "b"]);
	assert_eq!(
		map["a"].as_ref().and_then(|c| c.ipv4_address.as_deref()),
		Some("10.0.0.5")
	);
	assert!(map["b"].is_none());
}

#[test]
fn attach_network_keeps_the_address_the_author_gave_the_name() {
	let mut networks = ServiceNetworks::Map(
		[("b".to_string(), Some(with_ipv4("10.0.0.9")))]
			.into_iter()
			.collect(),
	);
	attach_network(&mut networks, "b");
	let ServiceNetworks::Map(map) = &networks else {
		panic!("the field stays a map");
	};
	assert_eq!(
		map["b"].as_ref().and_then(|c| c.ipv4_address.as_deref()),
		Some("10.0.0.9")
	);
}

#[test]
fn detach_network_on_a_list_with_only_the_name_gives_empty() {
	let mut networks = ServiceNetworks::List(vec!["inside".to_string()]);
	detach_network(&mut networks, "inside");
	assert!(matches!(networks, ServiceNetworks::Empty));
}

#[test]
fn detach_network_keeps_the_other_networks_of_a_map_in_order() {
	let mut networks = ServiceNetworks::Map(
		[
			("a".to_string(), None),
			("inside".to_string(), None),
			("c".to_string(), None),
		]
		.into_iter()
		.collect(),
	);
	detach_network(&mut networks, "inside");
	let ServiceNetworks::Map(map) = &networks else {
		panic!("the other networks stay in the map form");
	};
	let names: Vec<&str> = map.keys().map(String::as_str).collect();
	assert_eq!(names, ["a", "c"]);
}

#[test]
fn detach_network_leaves_a_list_without_the_name_unchanged() {
	let mut networks = ServiceNetworks::List(vec!["a".to_string()]);
	detach_network(&mut networks, "inside");
	assert!(matches!(&networks, ServiceNetworks::List(names) if names == &["a".to_string()]));
}

/// A value whose serialization always fails.
struct Fails;

impl Serialize for Fails {
	fn serialize<S: serde::Serializer>(&self, _serializer: S) -> Result<S::Ok, S::Error> {
		Err(<S::Error as serde::ser::Error>::custom("no"))
	}
}

#[test]
fn same_yaml_holds_for_equal_values_only() {
	assert!(same_yaml(&"x", &"x"));
	assert!(!same_yaml(&"x", &"y"));
}

#[test]
fn same_yaml_never_holds_for_values_that_do_not_serialize() {
	assert!(!same_yaml(&Fails, &Fails));
	assert!(!same_yaml(&Fails, &"x"));
}

#[test]
fn detach_network_on_a_map_with_only_the_name_gives_empty() {
	let mut networks = ServiceNetworks::Map([("inside".to_string(), None)].into_iter().collect());
	detach_network(&mut networks, "inside");
	assert!(matches!(networks, ServiceNetworks::Empty));
}

#[test]
fn remove_dependency_keeps_the_generated_entry_when_asked_for_another_restart() {
	let mut depends = map(vec![("app-egress", generated(None))]);
	remove_dependency(&mut depends, "app-egress", Some(true));
	let DependsOn::Map(entries) = &depends else {
		panic!("the entry is kept in the map form");
	};
	assert_eq!(entries.len(), 1);
	assert_eq!(
		entries["app-egress"].condition,
		ServiceCondition::ServiceStarted
	);
	assert_eq!(entries["app-egress"].restart, None);
}

#[test]
fn remove_dependency_takes_the_entry_with_no_restart_when_asked_for_none() {
	let mut depends = map(vec![("app-egress", generated(None))]);
	remove_dependency(&mut depends, "app-egress", None);
	assert!(matches!(depends, DependsOn::Empty));
}

#[test]
fn add_dependency_keeps_required_false_and_sets_the_restart() {
	let mut depends = map(vec![(
		"app-egress",
		DependsOnCondition {
			condition: ServiceCondition::ServiceStarted,
			restart: None,
			required: Some(false),
		},
	)]);
	add_dependency(&mut depends, "app-egress", Some(true));
	let DependsOn::Map(entries) = &depends else {
		panic!("the dependency is a map");
	};
	assert_eq!(entries.len(), 1);
	assert_eq!(
		entries["app-egress"].condition,
		ServiceCondition::ServiceStarted
	);
	assert_eq!(entries["app-egress"].required, Some(false));
	assert_eq!(entries["app-egress"].restart, Some(true));
}

#[test]
fn add_dependency_appends_the_sidecar_after_the_authors_entries_in_a_map() {
	let mut depends = map(vec![("db", generated(None)), ("cache", generated(None))]);
	add_dependency(&mut depends, "app-egress", Some(true));
	let DependsOn::Map(entries) = &depends else {
		panic!("the dependency is a map");
	};
	let names: Vec<&str> = entries.keys().map(String::as_str).collect();
	assert_eq!(names, ["db", "cache", "app-egress"]);
	assert_eq!(entries["db"].restart, None);
	assert_eq!(entries["cache"].restart, None);
	assert_eq!(entries["db"].condition, ServiceCondition::ServiceStarted);
	assert_eq!(entries["cache"].condition, ServiceCondition::ServiceStarted);
}

#[test]
fn remove_dependency_leaves_a_list_without_the_name_unchanged() {
	let mut depends = DependsOn::List(vec!["db".to_string()]);
	remove_dependency(&mut depends, "app-egress", Some(true));
	assert!(matches!(&depends, DependsOn::List(names) if names == &["db".to_string()]));
}

#[test]
fn a_config_name_of_128_characters_fits() {
	assert!(config_name_fits(&"a".repeat(128)));
}

#[test]
fn a_config_name_of_129_characters_does_not_fit() {
	assert!(!config_name_fits(&"a".repeat(129)));
}

#[test]
fn an_empty_config_name_does_not_fit() {
	assert!(!config_name_fits(""));
}

#[test]
fn a_config_name_starting_with_a_dot_does_not_fit() {
	assert!(!config_name_fits(".app-egress"));
}

#[test]
fn a_config_name_with_a_space_does_not_fit() {
	assert!(!config_name_fits("app egress"));
}

#[test]
fn a_config_name_with_a_non_ascii_letter_does_not_fit() {
	assert!(!config_name_fits("caf\u{e9}-egress"));
}

/// A network as an author declares it: internal, with nothing else set.
fn internal_network() -> NetworkConfig {
	serde_yaml::from_str("internal: true").expect("the network parses")
}

/// A project whose top-level networks hold one network under `app-egress-in`.
fn project_with(network: NetworkConfig) -> ComposeFile {
	let mut file = crate::parse_str("services: {}\n").expect("the project parses");
	file.networks
		.insert("app-egress-in".to_string(), Some(network));
	file
}

#[test]
fn same_network_ignores_the_name() {
	let named: NetworkConfig =
		serde_yaml::from_str("name: real-name\ninternal: true").expect("the network parses");
	assert!(same_network(Some(&named), Some(&internal_network())));
}

#[test]
fn same_network_tells_an_internal_network_from_a_plain_one() {
	assert!(!same_network(
		Some(&internal_network()),
		Some(&NetworkConfig::default())
	));
}

/// Builds the error of a taken name. Its text starts with `taken: `, so a test
/// can see which builder made the error.
fn taken_by_test(owner: &str, name: &str, reason: &str) -> ComposeError {
	ComposeError::Unsupported(format!("taken: {owner} {name} {reason}"))
}

/// Builds the error of a generated network that differs. Its text starts with
/// `differs: `.
fn differs_by_test(owner: &str, name: &str) -> ComposeError {
	ComposeError::Invalid(format!("differs: {owner} {name}"))
}

const TEST_REFUSALS: Refusals = Refusals {
	taken: taken_by_test,
	differs: differs_by_test,
};

#[test]
fn check_network_passes_a_missing_network() {
	let file = crate::parse_str("services: {}\n").expect("the project parses");
	check_network(
		&file,
		"app",
		"app-egress-in",
		Some(&internal_network()),
		false,
		&TEST_REFUSALS,
	)
	.expect("a missing network passes");
}

#[test]
fn check_network_refuses_a_taken_network_without_a_twin_with_the_taken_builder() {
	let file = project_with(internal_network());
	let err = check_network(
		&file,
		"app",
		"app-egress-in",
		Some(&internal_network()),
		false,
		&TEST_REFUSALS,
	)
	.expect_err("a taken name is refused");
	assert!(
		matches!(&err, ComposeError::Unsupported(text) if text.starts_with("taken: app app-egress-in")),
		"{err}"
	);
}

#[test]
fn check_network_refuses_a_different_network_with_a_twin_with_the_differs_builder() {
	let file = project_with(NetworkConfig::default());
	let err = check_network(
		&file,
		"app",
		"app-egress-in",
		Some(&internal_network()),
		true,
		&TEST_REFUSALS,
	)
	.expect_err("a different network is refused");
	assert!(
		matches!(&err, ComposeError::Invalid(text) if text == "differs: app app-egress-in"),
		"{err}"
	);
}

#[test]
fn check_namespace_passes_a_network_mode_that_takes_no_generated_namespace() {
	let file = crate::parse_str(
		"services:\n  a:\n    image: x\n    network_mode: host\n  b:\n    image: x\n    network_mode: none\n  c:\n    image: x\n    network_mode: \"service:other\"\n  d:\n    image: x\n    network_mode: \"container:other-1\"\n",
	)
	.expect("the file parses");
	let refused = |_: &str| ComposeError::Invalid("refused".to_string());
	assert!(check_namespace(&file, "app-ingress", &refused).is_ok());
}

#[test]
fn check_live_names_passes_a_live_name_that_only_begins_like_a_generated_one() {
	let file = crate::parse_str(
		"services:\n  a:\n    image: x\nnetworks:\n  sneaky:\n    external: true\n    name: lab_ingress-in-app2\n",
	)
	.expect("the file parses");
	let generated = [
		Generated {
			network: "ingress-in-app".to_string(),
			owner: "app".to_string(),
			what: "ingress filter",
		},
		Generated {
			network: "ingress-pub-app".to_string(),
			owner: "app".to_string(),
			what: "ingress filter",
		},
	];
	let refused = |text: String| ComposeError::Invalid(text);
	assert!(check_live_names(&file, &generated, &refused).is_ok());
}
