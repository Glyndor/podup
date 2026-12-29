use super::super::merge::deserialize_with_merge_interp;
use super::tests::{accepted, refused};
use std::collections::HashMap;

#[test]
fn leading_zero_in_blkio_device_read_bps_rate_is_refused() {
	let message = refused(
		"services:\n  a:\n    image: x\n    blkio_config:\n      device_read_bps:\n        - path: /dev/sda\n          rate: 0644\n",
	);
	assert!(message.contains("service 'a'"), "{message}");
	assert!(
		message.contains("blkio_config.device_read_bps.rate: 0644 starts with a zero"),
		"{message}"
	);
	assert!(
		message.contains("Write 644, or 420 if you meant octal"),
		"{message}"
	);
}

#[test]
fn leading_zero_in_blkio_device_write_bps_rate_is_refused() {
	let message = refused(
		"services:\n  a:\n    image: x\n    blkio_config:\n      device_write_bps:\n        - path: /dev/sda\n          rate: 0644\n",
	);
	assert!(message.contains("service 'a'"), "{message}");
	assert!(
		message.contains("blkio_config.device_write_bps.rate: 0644 starts with a zero"),
		"{message}"
	);
	assert!(
		message.contains("Write 644, or 420 if you meant octal"),
		"{message}"
	);
}

#[test]
fn leading_zero_in_blkio_device_read_iops_rate_is_refused() {
	let message = refused(
		"services:\n  a:\n    image: x\n    blkio_config:\n      device_read_iops:\n        - path: /dev/sda\n          rate: 0644\n",
	);
	assert!(message.contains("service 'a'"), "{message}");
	assert!(
		message.contains("blkio_config.device_read_iops.rate: 0644 starts with a zero"),
		"{message}"
	);
	assert!(
		message.contains("Write 644, or 420 if you meant octal"),
		"{message}"
	);
}

#[test]
fn leading_zero_in_blkio_device_write_iops_rate_is_refused() {
	let message = refused(
		"services:\n  a:\n    image: x\n    blkio_config:\n      device_write_iops:\n        - path: /dev/sda\n          rate: 0644\n",
	);
	assert!(message.contains("service 'a'"), "{message}");
	assert!(
		message.contains("blkio_config.device_write_iops.rate: 0644 starts with a zero"),
		"{message}"
	);
	assert!(
		message.contains("Write 644, or 420 if you meant octal"),
		"{message}"
	);
}

#[test]
fn quoted_leading_zero_in_group_add_and_blkio_stays() {
	accepted(
		"services:\n  a:\n    image: x\n    group_add:\n      - \"0644\"\n    blkio_config:\n      weight: \"0644\"\n      device_read_bps:\n        - path: /dev/sda\n          rate: \"0644\"\n",
	);
}

#[test]
fn leading_zero_in_a_shadowed_second_merge_source_is_not_judged() {
	accepted(
		"x-a: &a {scale: 3}\nx-b: &b {scale: 0644}\nservices:\n  a:\n    <<: [*a, *b]\n    image: x\n",
	);
}

#[test]
fn single_quoted_leading_zero_stays() {
	accepted("services:\n  a:\n    image: x\n    scale: '0644'\n");
}

/// A placeholder that resolves to a fraction is refused, and the message names
/// the resolved value, not the placeholder.
#[test]
fn fraction_through_a_variable_is_refused_naming_the_resolved_value() {
	let mut vars = HashMap::new();
	vars.insert("M".to_string(), "1.5".to_string());
	let message = deserialize_with_merge_interp(
		"services:\n  a:\n    image: x\n    mem_limit: ${M}\n",
		Some(&vars),
	)
	.expect_err("the file must be refused")
	.to_string();
	assert!(
		message.contains("service 'a': mem_limit: 1.5 is not a whole number"),
		"{message}"
	);
	assert!(!message.contains("${M}"), "{message}");
}

#[test]
fn placeholder_with_default_leading_zero_is_refused_naming_the_value() {
	let message = deserialize_with_merge_interp(
		"services:\n  a:\n    image: x\n    scale: ${N:-0644}\n",
		Some(&HashMap::new()),
	)
	.expect_err("the file must be refused")
	.to_string();
	assert!(
		message.contains("scale: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn fraction_through_a_merged_base_is_refused() {
	let message = refused("x-base: &base {image: x, mem_limit: 1.5}\nservices: {a: {<<: *base}}\n");
	assert!(
		message.contains("service 'a': mem_limit: 1.5 is not a whole number"),
		"{message}"
	);
}

#[test]
fn fraction_through_an_alias_is_refused() {
	let message = refused("x-m: &m 1.5\nservices:\n  a:\n    image: x\n    mem_limit: *m\n");
	assert!(
		message.contains("service 'a': mem_limit: 1.5 is not a whole number"),
		"{message}"
	);
}

#[test]
fn leading_zero_in_deploy_update_config_failure_ratio_is_refused() {
	let message = refused(
		"services:\n  a:\n    image: x\n    deploy: {update_config: {max_failure_ratio: 0644}}\n",
	);
	assert!(
		message.contains("deploy.update_config.max_failure_ratio: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn leading_zero_in_unquoted_blkio_weight_is_refused() {
	let message = refused("services:\n  a:\n    image: x\n    blkio_config: {weight: 0644}\n");
	assert!(
		message.contains("blkio_config.weight: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn leading_zero_in_long_form_tmpfs_size_is_refused() {
	let message = refused(
		"services:\n  a:\n    image: x\n    volumes:\n      - {type: tmpfs, target: /x, tmpfs: {size: 0644}}\n",
	);
	assert!(
		message.contains("tmpfs.size: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn exponent_mem_limit_is_refused_as_not_a_whole_number() {
	let message = refused("services:\n  a:\n    image: x\n    mem_limit: 1e100\n");
	assert!(
		message.contains("mem_limit: 1e100 is not a whole number"),
		"{message}"
	);
}

#[test]
fn octal_overflow_is_refused_without_an_octal_reading() {
	let message = refused("services:\n  a:\n    image: x\n    scale: 077777777777777777777777\n");
	assert!(
		message.contains("write 77777777777777777777777"),
		"{message}"
	);
	assert!(!message.contains("as octal"), "{message}");
}

#[test]
fn negative_zero_with_leading_zeros_is_refused() {
	let message = refused("services:\n  a:\n    image: x\n    scale: -00\n");
	assert!(
		message.contains("scale: -00 starts with a zero"),
		"{message}"
	);
}

#[test]
fn control_character_in_a_key_is_escaped_in_the_message() {
	let message = refused("services:\n  a:\n    image: x\n    ulimits:\n      \"\\u0001\": 0644\n");
	assert!(!message.contains('\u{1}'), "{message:?}");
	assert!(message.contains("\\u{1}"), "{message:?}");
}

#[test]
fn leading_zero_in_a_whole_service_taken_by_alias_is_refused() {
	let message = refused("x-svc: &svc {image: x, scale: 0644}\nservices: {a: *svc}\n");
	assert!(
		message.contains("service 'a': scale: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn unquoted_amount_with_a_unit_loads() {
	accepted("services:\n  a:\n    image: x\n    mem_limit: 1.5g\n");
}

#[test]
fn a_whole_number_above_u64_is_not_called_a_fraction() {
	let result = deserialize_with_merge_interp(
		"services:\n  a:\n    image: x\n    mem_limit: 18446744073709551616\n",
		None,
	);
	match result {
		Ok(_) => {}
		Err(error) => assert!(
			!error.to_string().contains("is not a whole number"),
			"{error}"
		),
	}
}

#[test]
fn leading_zero_in_user_is_refused() {
	let message = refused("services:\n  a:\n    image: x\n    user: 0644\n");
	assert!(
		message.contains("service 'a': user: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn leading_zero_in_second_group_add_item_is_refused() {
	let message = refused("services:\n  a:\n    image: x\n    group_add: [1000, 0644]\n");
	assert!(
		message.contains("group_add: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn user_and_group_add_forms_that_are_not_a_leading_zero_load() {
	accepted("services:\n  a:\n    image: x\n    user: \"0644\"\n");
	accepted("services:\n  a:\n    image: x\n    user: 0644:0644\n");
	accepted("services:\n  a:\n    image: x\n    user: www-data\n");
	accepted("services:\n  a:\n    image: x\n    group_add: [\"0644\"]\n");
}

#[test]
fn leading_zero_in_user_through_a_placeholder_is_refused() {
	let mut vars = HashMap::new();
	vars.insert("U".to_string(), "0644".to_string());
	let message = deserialize_with_merge_interp(
		"services:\n  a:\n    image: x\n    user: ${U}\n",
		Some(&vars),
	)
	.expect_err("the file must be refused")
	.to_string();
	assert!(
		message.contains("user: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn leading_zero_in_a_later_merge_source_only_is_refused() {
	let message = refused(
		"x-a: &a {image: x}\nx-b: &b {scale: 0644}\nservices:\n  a:\n    <<: [*a, *b]\n    image: x\n",
	);
	assert!(
		message.contains("service 'a': scale: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn leading_zero_in_expose_list_is_refused() {
	let message = refused("services:\n  a:\n    image: x\n    expose: [80, 0644]\n");
	assert!(
		message.contains("expose: 0644 starts with a zero"),
		"{message}"
	);
}
