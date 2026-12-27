//! Which declared service a pre_start step label is moved under.

use std::collections::{HashMap, HashSet};

use super::adopt_pre_start_steps;

#[test]
fn a_step_of_a_step_moves_under_the_step_before_its_last_index() {
	let mut by_service: HashMap<String, Vec<String>> = HashMap::from([(
		"a-pre-start-1-pre-start-2".to_string(),
		vec!["proj-a-pre-start-1-pre-start-2-1".to_string()],
	)]);
	let declared: HashSet<&str> = HashSet::from(["a", "a-pre-start-1"]);
	adopt_pre_start_steps(&mut by_service, &declared);
	assert!(!by_service.contains_key("a"), "{by_service:?}");
	assert_eq!(
		by_service.get("a-pre-start-1"),
		Some(&vec!["proj-a-pre-start-1-pre-start-2-1".to_string()]),
		"{by_service:?}"
	);
}

#[test]
fn every_step_of_a_declared_service_moves_under_it() {
	let mut by_service: HashMap<String, Vec<String>> = HashMap::from([
		(
			"web-pre-start-1".to_string(),
			vec!["proj-web-1-pre-start-1-1".to_string()],
		),
		(
			"web-pre-start-2".to_string(),
			vec!["proj-web-1-pre-start-2-1".to_string()],
		),
	]);
	let declared: HashSet<&str> = HashSet::from(["web"]);
	adopt_pre_start_steps(&mut by_service, &declared);
	let mut names = by_service.remove("web").unwrap_or_default();
	names.sort();
	assert_eq!(
		names,
		vec![
			"proj-web-1-pre-start-1-1".to_string(),
			"proj-web-1-pre-start-2-1".to_string(),
		]
	);
	assert!(by_service.is_empty(), "{by_service:?}");
}

#[test]
fn a_step_number_that_does_not_fit_is_not_a_step_name() {
	let label = "web-pre-start-4294967296".to_string();
	let mut by_service: HashMap<String, Vec<String>> = HashMap::from([(
		label.clone(),
		vec!["proj-web-1-pre-start-4294967296-1".to_string()],
	)]);
	let declared: HashSet<&str> = HashSet::from(["web"]);
	adopt_pre_start_steps(&mut by_service, &declared);
	assert!(by_service.contains_key(&label), "{by_service:?}");
	assert!(!by_service.contains_key("web"), "{by_service:?}");
}

/// A step number is digits only: a sign is not part of an index, so a label that
/// carries one is not a step of the service before it and stays where it is.
#[test]
fn a_step_index_with_a_sign_is_not_a_step() {
	for label in ["web-pre-start-+1", "web-pre-start--1", "web-pre-start-"] {
		let mut by_service: HashMap<String, Vec<String>> =
			HashMap::from([(label.to_string(), vec!["proj-web-x".to_string()])]);
		let declared: HashSet<&str> = HashSet::from(["web"]);
		adopt_pre_start_steps(&mut by_service, &declared);
		assert!(by_service.contains_key(label), "{label}: {by_service:?}");
		assert!(!by_service.contains_key("web"), "{label}: {by_service:?}");
	}
}

/// A declared service's own containers stay in its group when its steps are
/// moved into it: the step key is gone and both containers are under the service.
#[test]
fn a_step_joins_the_containers_its_service_already_has() {
	let mut by_service: HashMap<String, Vec<String>> = HashMap::from([
		("web".to_string(), vec!["proj-web-1".to_string()]),
		(
			"web-pre-start-1".to_string(),
			vec!["proj-web-1-pre-start-1-1".to_string()],
		),
	]);
	let declared: HashSet<&str> = HashSet::from(["web"]);
	adopt_pre_start_steps(&mut by_service, &declared);
	assert_eq!(
		by_service.get("web"),
		Some(&vec![
			"proj-web-1".to_string(),
			"proj-web-1-pre-start-1-1".to_string(),
		]),
		"{by_service:?}"
	);
	assert!(
		!by_service.contains_key("web-pre-start-1"),
		"{by_service:?}"
	);
}
