//! The namespaces a container may take beside a generated container, the name
//! a generated config may carry, and a network that is already in the file
//! exactly as podup would write it.

use super::{check_namespace, check_network, config_name_fits, Refusals};
use crate::compose::types::NetworkConfig;
use crate::error::ComposeError;

/// The refusal a container is reported under: its own name.
fn named(name: &str) -> ComposeError {
	ComposeError::Invalid(name.to_string())
}

/// The name of the container that is refused for taking `mode` as its network
/// namespace beside the generated container `app-ingress`, or `None` when it
/// passes.
fn refused_for(mode: &str) -> Option<String> {
	let file = crate::parse_str(&format!(
		"services:\n  app:\n    image: x\n  other:\n    image: x\n    network_mode: \"{mode}\"\n"
	))
	.expect("the file parses");
	match check_namespace(&file, "app-ingress", &named) {
		Ok(()) => None,
		Err(ComposeError::Invalid(name)) => Some(name),
		Err(other) => panic!("{other}"),
	}
}

#[test]
fn a_replica_of_the_generated_container_is_refused_for_any_index() {
	for mode in [
		"container:lab-app-ingress-1",
		"container:lab-app-ingress-2",
		"container:lab-app-ingress-12",
	] {
		assert_eq!(refused_for(mode).as_deref(), Some("other"), "{mode}");
	}
}

#[test]
fn a_name_that_is_not_a_replica_of_the_generated_container_passes() {
	for mode in [
		"container:other-1",
		"container:lab-app-ingress",
		"container:lab-app-ingress2",
		"container:lab-app-ingress-",
		"container:lab-app-ingress-x",
	] {
		assert_eq!(refused_for(mode), None, "{mode}");
	}
}

#[test]
fn a_replica_of_another_project_with_the_generated_name_is_refused() {
	assert_eq!(
		refused_for("container:legacy-app-ingress-1").as_deref(),
		Some("other")
	);
}

#[test]
fn the_namespace_of_the_service_itself_passes_for_the_filter() {
	for mode in ["service:app", "container:lab-app-1", "container:lab-app-2"] {
		assert_eq!(refused_for(mode), None, "{mode}");
	}
}

#[test]
fn a_job_taking_the_namespace_of_the_generated_container_is_refused_naming_the_job() {
	let file = crate::parse_str(
		"services:\n  app:\n    image: x\njobs:\n  backup:\n    image: y\n    triggers: {manual: true}\n    network_mode: \"service:app-ingress\"\n",
	)
	.expect("the file parses");
	let err = check_namespace(&file, "app-ingress", &named).expect_err("the job is refused");
	assert!(
		matches!(&err, ComposeError::Invalid(text) if text == "backup"),
		"{err}"
	);
}

#[test]
fn a_config_name_with_a_slash_does_not_fit_the_engine_rule() {
	assert!(!config_name_fits("app/egress"));
	assert!(config_name_fits("app-egress"));
}

#[test]
fn a_network_equal_to_the_expected_one_with_a_twin_is_accepted() {
	let file = crate::parse_str(
		"services:\n  app:\n    image: x\nnetworks:\n  app-egress-in:\n    internal: true\n",
	)
	.expect("the file parses");
	let expected = NetworkConfig {
		internal: Some(true),
		..Default::default()
	};
	let refusals = Refusals {
		taken: |_, _, _| named("taken"),
		differs: |_, _| named("differs"),
	};
	check_network(
		&file,
		"app",
		"app-egress-in",
		Some(&expected),
		true,
		&refusals,
	)
	.expect("an equal network with its twin is accepted");
}

#[test]
fn a_container_whose_name_only_ends_in_the_generated_name_is_not_a_replica() {
	// `lab-xapp-ingress-1` is the replica of a service named `xapp`, not of `app`.
	assert_eq!(refused_for("container:lab-xapp-ingress-1"), None);
	assert_eq!(
		refused_for("container:lab-app-ingress-1").as_deref(),
		Some("other")
	);
}

#[test]
fn a_pre_start_step_taking_the_generated_namespace_is_refused_naming_the_step() {
	let file = crate::parse_str(
		"services:\n  app:\n    image: x\n    pre_start:\n      - image: y\n        network_mode: \"service:app-ingress\"\n",
	)
	.expect("the file parses");
	let err = check_namespace(&file, "app-ingress", &named).expect_err("the step is refused");
	assert!(
		matches!(&err, ComposeError::Invalid(text) if text == "app/pre_start"),
		"{err}"
	);
}
