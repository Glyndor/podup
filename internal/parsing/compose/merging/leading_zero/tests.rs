use super::super::merge::{deserialize_with_merge, deserialize_with_merge_interp};
use std::collections::HashMap;

pub(super) fn refused(yaml: &str) -> String {
	deserialize_with_merge(yaml)
		.expect_err("the file must be refused")
		.to_string()
}

pub(super) fn accepted(yaml: &str) {
	deserialize_with_merge(yaml).expect("the file must load");
}

#[test]
fn leading_zero_is_refused_in_numeric_fields() {
	let cases = [
		("deploy:\n      replicas: 0644", "deploy.replicas"),
		("scale: 0644", "scale"),
		("pids_limit: 0644", "pids_limit"),
		("cpu_quota: 0644", "cpu_quota"),
		("cpu_period: 0644", "cpu_period"),
		("cpu_shares: 0644", "cpu_shares"),
		("oom_score_adj: 0644", "oom_score_adj"),
		("healthcheck:\n      retries: 0644", "healthcheck.retries"),
		("ulimits:\n      nofile: 0644", "ulimits.nofile"),
		(
			"ulimits:\n      nofile:\n        soft: 0644\n        hard: 2048",
			"ulimits.nofile.soft",
		),
		(
			"ulimits:\n      nofile:\n        soft: 1024\n        hard: 0644",
			"ulimits.nofile.hard",
		),
		(
			"deploy:\n      resources:\n        limits:\n          pids: 0644",
			"deploy.resources.limits.pids",
		),
	];
	for (body, key) in cases {
		let yaml = format!("services:\n  a:\n    image: x\n    {body}\n");
		let message = refused(&yaml);
		assert!(message.contains("service 'a'"), "{message}");
		assert!(message.contains(key), "{message}");
		assert!(message.contains("starts with a zero"), "{message}");
		assert!(
			message.contains("Write 644, or 420 if you meant octal"),
			"{message}"
		);
	}
}

#[test]
fn negative_leading_zero_names_the_signed_octal_value() {
	let message = refused("services:\n  a:\n    image: x\n    scale: -010\n");
	assert!(
		message.contains("scale: -010 starts with a zero"),
		"{message}"
	);
	assert!(
		message.contains("Write -10, or -8 if you meant octal"),
		"{message}"
	);
}

#[test]
fn double_zero_writes_zero_without_octal_part() {
	let message = refused("services:\n  a:\n    image: x\n    scale: 00\n");
	assert!(message.contains("write 0"), "{message}");
	assert!(!message.contains("octal"), "{message}");
}

#[test]
fn digits_that_are_not_octal_leave_out_the_octal_part() {
	let message = refused("services:\n  a:\n    image: x\n    scale: 089\n");
	assert!(
		message.contains("scale: 089 starts with a zero"),
		"{message}"
	);
	assert!(message.contains("write 89"), "{message}");
	assert!(!message.contains("octal ("), "{message}");
}

#[test]
fn plain_zero_and_plain_fraction_in_cpus_stay() {
	accepted("services:\n  a:\n    image: x\n    scale: 0\n    cpus: 0.5\n");
	accepted("services:\n  a:\n    image: x\n    cpus: 1.5\n");
}

#[test]
fn leading_zero_is_refused_in_byte_amounts() {
	let message = refused("services:\n  a:\n    image: x\n    mem_limit: 0644\n");
	assert!(
		message.contains("mem_limit: 0644 starts with a zero"),
		"{message}"
	);
	assert!(
		message.contains("Write 644, or 420 if you meant octal"),
		"{message}"
	);
}

#[test]
fn unquoted_fraction_in_byte_amount_is_refused_with_the_unit_hint() {
	let message = refused("services:\n  a:\n    image: x\n    mem_limit: 1.5\n");
	assert!(
		message.contains(
			"service 'a': mem_limit: 1.5 is not a whole number; write whole bytes, or an amount with its unit in quotes, such as \"1.5g\""
		),
		"{message}"
	);
}

#[test]
fn quoted_amounts_stay() {
	accepted("services:\n  a:\n    image: x\n    mem_limit: \"1.5g\"\n    shm_size: \"0644\"\n");
}

#[test]
fn leading_zero_is_refused_in_ports_and_long_form_target() {
	let message = refused("services:\n  a:\n    image: x\n    ports:\n      - 0644\n");
	assert!(
		message.contains("ports: 0644 starts with a zero"),
		"{message}"
	);
	let message = refused(
		"services:\n  a:\n    image: x\n    ports:\n      - target: 0644\n        published: 8080\n",
	);
	assert!(
		message.contains("ports.target: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn quoted_port_text_stays() {
	accepted("services:\n  a:\n    image: x\n    ports:\n      - \"0644:80\"\n");
}

#[test]
fn text_fields_keep_leading_zeros_character_by_character() {
	accepted(
		"services:\n  a:\n    image: x\n    environment:\n      A: 0644\n      B: 00573001234567\n      C: 0099\n    labels:\n      a: 0644\n      b: 00573001234567\n      c: 0099\n    annotations:\n      a: 0644\n    sysctls:\n      a: 0644\n    build:\n      args:\n        A: 0099\n",
	);
}

#[test]
fn leading_zero_after_interpolation_is_refused_and_quoted_placeholder_stays() {
	let mut vars = HashMap::new();
	vars.insert("N".to_string(), "0644".to_string());
	let refused_yaml = "services:\n  a:\n    image: x\n    scale: ${N}\n";
	let error = deserialize_with_merge_interp(refused_yaml, Some(&vars))
		.expect_err("the interpolated value must be refused")
		.to_string();
	assert!(error.contains("scale: 0644 starts with a zero"), "{error}");
	let kept_yaml = "services:\n  a:\n    image: x\n    scale: \"${N}\"\n";
	deserialize_with_merge_interp(kept_yaml, Some(&vars)).expect("quoted placeholder must load");
}

#[test]
fn leading_zero_in_an_extended_base_file_is_refused() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::write(
		dir.path().join("base.yaml"),
		"services:\n  web:\n    image: x\n    scale: 0644\n",
	)
	.unwrap();
	std::fs::write(
		dir.path().join("compose.yaml"),
		"services:\n  app:\n    extends:\n      file: base.yaml\n      service: web\n",
	)
	.unwrap();
	let error = crate::compose::parse_file_with_env_files(&dir.path().join("compose.yaml"), &[])
		.expect_err("the extended file must be refused")
		.to_string();
	assert!(error.contains("scale: 0644 starts with a zero"), "{error}");
}

#[test]
fn leading_zero_in_an_included_file_is_refused() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::write(
		dir.path().join("inc.yaml"),
		"services:\n  db:\n    image: x\n    pids_limit: 0644\n",
	)
	.unwrap();
	std::fs::write(
		dir.path().join("compose.yaml"),
		"include:\n  - inc.yaml\nservices:\n  app:\n    image: y\n",
	)
	.unwrap();
	let error = crate::compose::parse_file_with_env_files(&dir.path().join("compose.yaml"), &[])
		.expect_err("the included file must be refused")
		.to_string();
	assert!(
		error.contains("pids_limit: 0644 starts with a zero"),
		"{error}"
	);
}

#[test]
fn leading_zero_in_a_second_compose_file_is_refused() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::write(
		dir.path().join("a.yaml"),
		"services:\n  app:\n    image: x\n",
	)
	.unwrap();
	std::fs::write(
		dir.path().join("b.yaml"),
		"services:\n  app:\n    cpu_shares: 0644\n",
	)
	.unwrap();
	let paths = vec![dir.path().join("a.yaml"), dir.path().join("b.yaml")];
	let error = crate::compose::parse_files_with_env_files(&paths, &[])
		.expect_err("the second file must be refused")
		.to_string();
	assert!(
		error.contains("cpu_shares: 0644 starts with a zero"),
		"{error}"
	);
}

#[test]
fn local_value_overriding_a_merged_leading_zero_loads() {
	accepted(
		"x-base: &base\n  image: x\n  scale: 0644\nservices:\n  a:\n    <<: *base\n    scale: 3\n",
	);
}

#[test]
fn leading_zero_inherited_through_a_merge_is_refused() {
	let message = refused(
		"x-base: &base\n  image: x\n  scale: 0644\nservices:\n  a:\n    <<: *base\n    image: y\n",
	);
	assert!(message.contains("service 'a'"), "{message}");
	assert!(
		message.contains("scale: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn leading_zero_under_an_extension_key_is_not_checked() {
	accepted("x-tuning:\n  replicas: 0644\n  mem_limit: 1.5\nservices:\n  a:\n    image: x\n");
}

#[test]
fn float_written_byte_amount_is_refused_whatever_its_fraction() {
	for text in ["1.0", "2.00"] {
		let message = refused(&format!(
			"services:\n  a:\n    image: x\n    mem_limit: {text}\n"
		));
		assert!(
			message.contains(&format!(
				"service 'a': mem_limit: {text} is not a whole number; write whole bytes"
			)),
			"{message}"
		);
	}
}

#[test]
fn integer_and_quoted_byte_amounts_stay() {
	accepted("services:\n  a:\n    image: x\n    mem_limit: 1\n");
	accepted("services:\n  a:\n    image: x\n    mem_limit: \"1.5g\"\n");
}

#[test]
fn leading_zero_in_expose_is_refused() {
	let message = refused("services:\n  a:\n    image: x\n    expose:\n      - 0644\n");
	assert!(
		message.contains("service 'a': expose: 0644 starts with a zero"),
		"{message}"
	);
	assert!(
		message.contains("Write 644, or 420 if you meant octal"),
		"{message}"
	);
}

#[test]
fn quoted_and_plain_decimal_expose_items_stay() {
	accepted("services:\n  a:\n    image: x\n    expose:\n      - \"0644\"\n");
	accepted("services:\n  a:\n    image: x\n    expose:\n      - 644\n");
}

#[test]
fn leading_zero_reached_through_an_alias_is_refused() {
	let message = refused("x-n: &n 0644\nservices:\n  a:\n    image: x\n    scale: *n\n");
	assert!(
		message.contains("service 'a': scale: 0644 starts with a zero"),
		"{message}"
	);
	assert!(
		message.contains("Write 644, or 420 if you meant octal"),
		"{message}"
	);
}

#[test]
fn leading_zero_in_a_job_is_refused_under_the_job_subject() {
	let message = refused("jobs: {nightly: {image: x, scale: 0644, triggers: {manual: true}}}\n");
	assert!(message.contains("job 'nightly'"), "{message}");
	assert!(
		message.contains("scale: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn unquoted_float_in_a_job_byte_amount_is_refused_under_the_job_subject() {
	let message =
		refused("jobs: {nightly: {image: x, mem_limit: 1e100, triggers: {manual: true}}}\n");
	assert!(
		message.starts_with("job 'nightly': mem_limit: 1e100"),
		"{message}"
	);
}

#[test]
fn octal_and_hex_spellings_of_scale_stay() {
	accepted("services:\n  a:\n    image: x\n    scale: 0o644\n");
	accepted("services:\n  a:\n    image: x\n    scale: 0x1F\n");
}

#[test]
fn leading_zero_in_long_form_port_published_is_refused() {
	let message =
		refused("services:\n  a:\n    image: x\n    ports: [{target: 80, published: 0644}]\n");
	assert!(message.contains("ports"), "{message}");
	assert!(message.contains("published"), "{message}");
	assert!(message.contains("0644"), "{message}");
}

#[test]
fn leading_zero_from_the_first_of_two_merge_sources_is_refused() {
	let message = refused(
		"x-a: &a {scale: 0644}\nx-b: &b {scale: 3}\nservices:\n  a:\n    <<: [*a, *b]\n    image: x\n",
	);
	assert!(message.contains("service 'a'"), "{message}");
	assert!(
		message.contains("scale: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn negative_float_in_byte_amount_is_refused() {
	let message = refused("services:\n  a:\n    image: x\n    mem_limit: -1.5\n");
	assert!(message.contains("is not a whole number"), "{message}");
}

#[test]
fn leading_zero_in_service_and_deploy_cpus_is_refused() {
	let message = refused("services:\n  a:\n    image: x\n    cpus: 0644\n");
	assert!(
		message.contains("cpus: 0644 starts with a zero"),
		"{message}"
	);
	let message = refused(
		"services:\n  a:\n    image: x\n    deploy:\n      resources:\n        limits:\n          cpus: 0644\n",
	);
	assert!(
		message.contains("deploy.resources.limits.cpus: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn leading_zero_in_deploy_reservations_cpus_is_refused() {
	let message = refused(
		"services:\n  a:\n    image: x\n    deploy:\n      resources:\n        reservations:\n          cpus: 0644\n",
	);
	assert!(
		message.contains("deploy.resources.reservations.cpus: 0644 starts with a zero"),
		"{message}"
	);
}

#[test]
fn unquoted_fraction_in_build_shm_size_is_refused() {
	let message = refused("services:\n  a:\n    image: x\n    build: {shm_size: 1.5}\n");
	assert!(
		message.contains("build.shm_size: 1.5 is not a whole number"),
		"{message}"
	);
}

#[test]
fn unquoted_fraction_in_deploy_memory_is_refused() {
	let message = refused(
		"services:\n  a:\n    image: x\n    deploy:\n      resources:\n        limits:\n          memory: 1.5\n",
	);
	assert!(
		message.contains("deploy.resources.limits.memory: 1.5 is not a whole number"),
		"{message}"
	);
}

#[test]
fn unquoted_fraction_in_deploy_reservations_memory_is_refused() {
	let message = refused(
		"services:\n  a:\n    image: x\n    deploy:\n      resources:\n        reservations:\n          memory: 1.5\n",
	);
	assert!(
		message.contains("deploy.resources.reservations.memory: 1.5 is not a whole number"),
		"{message}"
	);
}

#[test]
fn tagged_fraction_in_byte_amount_is_read_as_text() {
	accepted("services:\n  a:\n    image: x\n    mem_limit: !!str 1.5\n");
}

#[test]
fn signed_plus_leading_zero_offers_decimal_and_octal() {
	let message = refused("services:\n  a:\n    image: x\n    scale: +010\n");
	assert!(
		message.contains("scale: +010 starts with a zero"),
		"{message}"
	);
	assert!(
		message.contains("Write 10, or 8 if you meant octal"),
		"{message}"
	);
}
