//! The live names of the networks of a file, across every owner: a generated
//! network keeps the name podup gives it, no two generated networks share one,
//! no other network takes one of theirs, and a network with the shape of a
//! generated one belongs to an owner that declares a filter or a proxy.

use super::{check_live_names, Generated};
use crate::error::ComposeError;

/// A generated network of `owner`, as `generated_networks` lists it.
fn net(network: &str, owner: &str) -> Generated {
	let what = if network.starts_with("egress") {
		"egress proxy"
	} else {
		"ingress filter"
	};
	Generated {
		network: network.to_string(),
		owner: owner.to_string(),
		what,
	}
}

/// A file with one service `a` and the networks given, indented as they are
/// written under `networks:`.
fn file(networks: &str) -> String {
	format!("services:\n  a:\n    image: x\nnetworks:\n{networks}")
}

/// The refusal `check_live_names` gives for `yaml` with `generated`, or
/// panics when it accepts.
fn refused(yaml: &str, generated: &[Generated]) -> String {
	let parsed = crate::parse_str(yaml).expect("the file parses");
	let refuse = |text: String| ComposeError::Invalid(text);
	check_live_names(&parsed, generated, &refuse)
		.expect_err("the live names must be refused")
		.to_string()
}

/// Whether `check_live_names` accepts `yaml` with `generated`.
fn accepted(yaml: &str, generated: &[Generated]) -> bool {
	let parsed = crate::parse_str(yaml).expect("the file parses");
	let refuse = |text: String| ComposeError::Invalid(text);
	check_live_names(&parsed, generated, &refuse).is_ok()
}

#[test]
fn a_generated_network_named_other_than_its_own_key_is_refused() {
	let yaml = file("  ingress-in-app:\n    name: shared\n");
	let error = refused(&yaml, &[net("ingress-in-app", "app")]);
	assert!(
		error.contains("'ingress-in-app' of 'app' is 'shared'"),
		"{error}"
	);
}

#[test]
fn a_generated_network_without_a_name_or_with_the_name_podup_writes_is_accepted() {
	let generated = [net("ingress-in-app", "app")];
	assert!(accepted(
		&file("  ingress-in-app:\n    internal: true\n"),
		&generated
	));
	assert!(accepted(
		&file("  ingress-in-app:\n    name: lab_ingress-in-app\n"),
		&generated
	));
}

#[test]
fn a_generated_name_with_nothing_before_the_underscore_is_refused() {
	assert!(!accepted(
		&file("  ingress-in-app:\n    name: _ingress-in-app\n"),
		&[net("ingress-in-app", "app")]
	));
}

#[test]
fn another_network_whose_key_ends_in_a_generated_key_is_refused_unless_named() {
	let generated = [net("ingress-in-app", "app")];
	let error = refused(
		&file("  ingress-in-app:\n    internal: true\n  x_ingress-in-app:\n    internal: true\n"),
		&generated,
	);
	assert!(error.contains("'x_ingress-in-app' is"), "{error}");
	assert!(accepted(
		&file("  ingress-in-app:\n    internal: true\n  x_ingress-in-app:\n    name: other\n"),
		&generated,
	));
}

#[test]
fn an_external_network_called_shared_and_a_network_named_shared_are_accepted() {
	let generated = [net("ingress-in-app", "app")];
	assert!(accepted(
		&file("  ingress-in-app:\n    internal: true\n  shared:\n    external: true\n"),
		&generated,
	));
	assert!(accepted(
		&file("  ingress-in-app:\n    internal: true\n  shared:\n    name: shared\n"),
		&generated,
	));
}

#[test]
fn two_owners_whose_names_collide_through_an_underscore_are_refused_naming_both() {
	// `b_ingress-in-a` gives the key `ingress-in-b_ingress-in-a`, which ends
	// in `_ingress-in-a`: one name ending in both keys is a name of each.
	let generated = [
		net("ingress-in-a", "a"),
		net("ingress-in-b_ingress-in-a", "b_ingress-in-a"),
	];
	let error = refused(
		&file("  ingress-in-a:\n    name: lab_ingress-in-b_ingress-in-a\n  ingress-in-b_ingress-in-a:\n    name: lab_ingress-in-b_ingress-in-a\n"),
		&generated,
	);
	assert!(error.contains("'ingress-in-a' of 'a'"), "{error}");
	assert!(
		error.contains("'ingress-in-b_ingress-in-a' of 'b_ingress-in-a'"),
		"{error}"
	);
	assert!(accepted(
		&file("  ingress-in-a:\n    name: lab_ingress-in-a\n  ingress-in-b_ingress-in-a:\n    name: lab_ingress-in-b_ingress-in-a\n"),
		&generated,
	));
}

#[test]
fn a_filter_and_a_proxy_of_two_owners_with_one_name_are_refused_naming_both() {
	// `q_ingress-in-a` gives the proxy key `egress-out-q_ingress-in-a`, which
	// ends in `_ingress-in-a`: the filter of `a` and that proxy share a name.
	let generated = [
		net("ingress-in-a", "a"),
		net("egress-out-q_ingress-in-a", "q_ingress-in-a"),
	];
	let error = refused(
		&file("  ingress-in-a:\n    name: lab_egress-out-q_ingress-in-a\n  egress-out-q_ingress-in-a:\n    name: lab_egress-out-q_ingress-in-a\n"),
		&generated,
	);
	assert!(error.contains("'ingress-in-a' of 'a'"), "{error}");
	assert!(
		error.contains("'egress-out-q_ingress-in-a' of 'q_ingress-in-a'"),
		"{error}"
	);
	assert!(accepted(
		&file("  ingress-in-a:\n    name: lab_ingress-in-a\n  egress-out-q_ingress-in-a:\n    name: lab_egress-out-q_ingress-in-a\n"),
		&generated,
	));
}

#[test]
fn three_owners_without_a_collision_are_accepted() {
	let generated = [
		net("ingress-in-x", "x"),
		net("ingress-pub-x", "x"),
		net("egress-in-y", "y"),
		net("egress-out-z", "z"),
	];
	assert!(accepted(
		&file("  ingress-in-x:\n    internal: true\n  ingress-pub-x:\n    name: lab_ingress-pub-x\n  egress-in-y:\n    name: lab_egress-in-y\n  egress-out-z:\n    name: lab_egress-out-z\n"),
		&generated,
	));
}

#[test]
fn a_network_with_the_shape_of_a_generated_one_is_refused_without_an_owner() {
	let error = refused(
		&file("  egress-in-ghost:\n    internal: true\n"),
		&[net("ingress-in-app", "app")],
	);
	assert!(error.contains("'egress-in-ghost'"), "{error}");
	assert!(
		error.contains("a network with that name is not generated by podup"),
		"{error}"
	);
	assert!(accepted(
		&file("  egress-in-ghost:\n    internal: true\n  egress-ghost:\n    internal: true\n"),
		&[net("egress-in-ghost", "ghost")],
	));
}

#[test]
fn a_named_network_ending_in_the_key_of_an_unnamed_generated_one_is_refused_naming_both() {
	let generated = [
		net("ingress-in-a", "a"),
		net("ingress-in-b_ingress-in-a", "b_ingress-in-a"),
	];
	let error = refused(
		&file("  ingress-in-a:\n    name: lab_ingress-in-b_ingress-in-a\n  ingress-in-b_ingress-in-a:\n    internal: true\n"),
		&generated,
	);
	assert!(
		error.contains("which ends in '_ingress-in-b_ingress-in-a'"),
		"{error}"
	);
	assert!(
		error.contains("'ingress-in-b_ingress-in-a' of 'b_ingress-in-a'"),
		"{error}"
	);
}

#[test]
fn every_generated_prefix_is_refused_for_an_owner_that_declares_nothing() {
	for network in ["ingress-in-ghost", "ingress-pub-ghost", "egress-out-ghost"] {
		let error = refused(
			&file(&format!("  {network}:\n    internal: true\n")),
			&[net("ingress-in-app", "app")],
		);
		assert!(error.contains(&format!("'{network}'")), "{error}");
	}
}

#[test]
fn generated_networks_lists_each_owner_ingress_first_then_egress() {
	let file = crate::parse_str(
		"services:\n  app:\n    image: x\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\n    x-podup-egress:\n      - host: example.com\n  other:\n    image: x\n    x-podup-egress:\n      - host: example.com\n",
	)
	.expect("the file parses");
	let names: Vec<String> = super::generated_networks(&file)
		.into_iter()
		.map(|net| net.network)
		.collect();
	assert_eq!(
		names,
		[
			"ingress-in-app",
			"ingress-pub-app",
			"egress-in-app",
			"egress-out-app",
			"egress-in-other",
			"egress-out-other"
		]
		.map(str::to_string)
	);
}
