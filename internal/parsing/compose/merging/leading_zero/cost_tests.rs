use super::tests::{accepted, refused};
use super::{refuse_leading_zeros, refuse_leading_zeros_within};

/// A mapping of `count` keys under `x-base`, plus `extra`, merged by a service.
fn merged_mapping(count: usize, extra: &str) -> String {
	let mut yaml = String::from("x-base: &base\n");
	for i in 0..count {
		yaml.push_str(&format!("  k{i}: 1\n"));
	}
	yaml.push_str(extra);
	yaml.push_str("services:\n  a:\n    image: x\n    <<: *base\n");
	yaml
}

#[test]
fn a_large_merged_mapping_is_still_checked() {
	let message = refused(&merged_mapping(3000, "  scale: 0644\n"));
	assert!(
		message.contains("scale: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn a_deep_shared_merge_is_resolved_once() {
	let mut yaml = String::from("x-l0: &l0 {scale: 0644}\n");
	for level in 1..=14 {
		let below = level - 1;
		yaml.push_str(&format!(
			"x-l{level}: &l{level} {{<<: [*l{below}, *l{below}]}}\n"
		));
	}
	yaml.push_str("services:\n  a:\n    image: x\n    <<: *l14\n");
	// The typed parse limits alias repetition, so the merged value is written out.
	let value = serde_yaml::from_str("services:\n  a:\n    image: x\n    scale: 0644\n")
		.expect("the file must parse");
	let message = refuse_leading_zeros(&yaml, &value)
		.expect_err("the file must be refused")
		.to_string();
	assert!(
		message.contains("scale: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn a_file_over_the_merge_budget_is_refused() {
	let yaml = merged_mapping(200, "");
	let value = serde_yaml::from_str(&yaml).expect("the file must parse");
	let message = refuse_leading_zeros_within(&yaml, &value, 50)
		.expect_err("the file must be refused")
		.to_string();
	assert!(message.contains("merges too many entries"), "{message}");
}

#[test]
fn first_writer_still_wins_after_caching() {
	let file = |order: &str| {
		format!(
			"x-a: &a {{scale: 3}}\nx-b: &b {{scale: 0644}}\nservices:\n  a:\n    image: x\n    <<: {order}\n"
		)
	};
	accepted(&file("[*a, *b]"));
	let message = refused(&file("[*b, *a]"));
	assert!(
		message.contains("scale: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn a_mapping_cut_by_depth_inside_a_chain_is_rebuilt_when_reached_directly() {
	let mut yaml = String::from("x-u: &u {scale: 0644}\nx-t: &t {<<: *u}\n");
	for level in (1..=15).rev() {
		let below = if level == 15 {
			"t".to_string()
		} else {
			format!("c{}", level + 1)
		};
		yaml.push_str(&format!("x-c{level}: &c{level} {{<<: *{below}}}\n"));
	}
	yaml.push_str("services:\n  a:\n    image: x\n    <<: [*c1, *t]\n");
	let message = refused(&yaml);
	assert!(
		message.contains("service 'a': scale: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn the_merge_budget_has_one_threshold() {
	let yaml = merged_mapping(200, "");
	let value = serde_yaml::from_str(&yaml).expect("the file must parse");
	let threshold = (1..=2000)
		.find(|&n| refuse_leading_zeros_within(&yaml, &value, n).is_ok())
		.expect("some budget must pass");
	assert!((200..=410).contains(&threshold), "{threshold}");
	let refused_within = |n: usize| {
		refuse_leading_zeros_within(&yaml, &value, n)
			.expect_err("the budget must be refused")
			.to_string()
	};
	assert!(refused_within(threshold - 1).contains("merges too many entries"));
	assert!(refused_within(1).contains("merges too many entries"));
	assert!(refuse_leading_zeros_within(&yaml, &value, threshold + 1).is_ok());
}

#[test]
fn a_file_without_merge_keys_passes_under_a_small_budget() {
	let yaml = "services:\n  a:\n    image: x\n";
	let value = serde_yaml::from_str(yaml).expect("the file must parse");
	assert!(refuse_leading_zeros_within(yaml, &value, 3).is_ok());
}
