use super::*;
use crate::{parse_str, parse_str_raw};

fn file(yaml: &str) -> ComposeFile {
	parse_str_raw(yaml).unwrap()
}

fn validate_str(yaml: &str) -> crate::error::Result<()> {
	let mut file: ComposeFile = parse_str(yaml).unwrap();
	// Mirror the CLI: synthesize the implicit default network before validating
	// so a bare service is not flagged as referencing an undefined network.
	crate::compose::normalize_default_network(&mut file);
	super::validate(&file)
}

// validate_config (the `config` subcommand)

#[test]
fn empty_services_is_rejected() {
	let err = validate_config(&file("services: {}\n")).unwrap_err();
	assert!(format!("{err}").contains("no services"));
	// A file with no `services:` key at all is equally rejected.
	assert!(validate_config(&ComposeFile::default()).is_err());
}

#[test]
fn missing_image_and_build_is_rejected() {
	let err = validate_config(&file("services:\n  web:\n    ports: ['80:80']\n")).unwrap_err();
	assert!(matches!(err, ComposeError::NoImageOrBuild(_)));
}

#[test]
fn valid_minimal_file_passes() {
	validate_config(&file("services:\n  web:\n    image: nginx\n")).unwrap();
}

#[test]
fn uninterpolated_placeholders_in_ports_networks_and_volumes_are_not_checked() {
	// `--no-interpolate` keeps `${VAR}` literal, so a value that holds one can
	// be neither range- nor reference-checked yet. The resolved check still
	// refuses the same file.
	let yaml = "services:\n  web:\n    image: nginx\n    ports: ['${PORT}:80']\n    networks: ['${NET}']\n    volumes: ['${VOL}:/data']\n";
	assert!(validate_config(&file(yaml)).is_err());
	validate_config_uninterpolated(&file(yaml)).unwrap();
}

#[test]
fn uninterpolated_values_without_a_placeholder_are_still_checked() {
	// A `$$` pair is an escaped dollar, not a placeholder, and a value with
	// no `$` keeps every check it has.
	for yaml in [
		"services:\n  web:\n    image: nginx\n    ports: ['0:80']\n",
		"services:\n  web:\n    image: nginx\n    ports: ['$$5:80']\n",
		"services:\n  web:\n    image: nginx\n    networks: [nope]\n",
		"services:\n  web:\n    image: nginx\n    volumes: ['data:/data']\n",
	] {
		assert!(
			validate_config_uninterpolated(&file(yaml)).is_err(),
			"{yaml}"
		);
	}
}

/// A number written out with a space around it is still a number: the literal
/// `0` is refused as it is without the space.
#[test]
fn a_padded_literal_port_number_is_checked_like_the_bare_one() {
	for yaml in [
		"services:\n  web:\n    image: nginx\n    ports: ['${APP_PORT}: 0']\n",
		"services:\n  web:\n    image: nginx\n    ports: [' 0 :${APP_PORT}']\n",
	] {
		assert!(
			validate_config_uninterpolated(&file(yaml)).is_err(),
			"{yaml}"
		);
	}
}

#[test]
fn uninterpolated_port_entry_with_a_placeholder_still_checks_its_literal_numbers() {
	// The host port `0` is written out, so it is refused whatever the
	// placeholder resolves to. The same holds for a container port of `0`, a
	// number above 65535, and a long-form target of `0`.
	for yaml in [
		"services:\n  web:\n    image: nginx\n    ports: ['0:${APP_PORT}']\n",
		"services:\n  web:\n    image: nginx\n    ports: ['${APP_PORT}:0']\n",
		"services:\n  web:\n    image: nginx\n    ports: ['70000:${APP_PORT}']\n",
		"services:\n  web:\n    image: nginx\n    ports: ['${APP_PORT}:8000-0']\n",
		"services:\n  web:\n    image: nginx\n    ports: [{target: 0, published: '${APP_PORT}'}]\n",
	] {
		assert!(
			validate_config_uninterpolated(&file(yaml)).is_err(),
			"{yaml}"
		);
	}
	// A placeholder in the host address and written-out ports in range pass.
	validate_config_uninterpolated(&file(
		"services:\n  web:\n    image: nginx\n    ports: ['127.0.0.1:${APP_PORT}:8080']\n",
	))
	.unwrap();
}

#[test]
fn uninterpolated_pull_policy_with_a_placeholder_is_accepted() {
	// The variable of a placeholder resolves only when the file is interpolated,
	// so `--no-interpolate` leaves the pull policy unjudged, as it leaves the
	// other values. The interpolated check still refuses the same value.
	for value in ["${PULL}", "every_${INTERVAL}", "${PULL:-always}"] {
		let yaml = format!("services:\n  web:\n    image: nginx\n    pull_policy: '{value}'\n");
		validate_config_uninterpolated(&file(&yaml)).unwrap();
		assert!(validate_config(&file(&yaml)).is_err(), "{yaml}");
	}
}

#[test]
fn uninterpolated_pull_policy_without_a_placeholder_is_still_checked() {
	let yaml = "services:\n  web:\n    image: nginx\n    pull_policy: alaways\n";
	assert!(validate_config_uninterpolated(&file(yaml)).is_err());
}

#[test]
fn out_of_range_port_is_rejected() {
	let err = validate_config(&file(
		"services:\n  web:\n    image: nginx\n    ports: ['99999:80']\n",
	))
	.unwrap_err();
	assert!(matches!(err, ComposeError::InvalidPort(_)));
}

#[test]
fn zero_port_is_rejected() {
	let err = validate_config(&file(
		"services:\n  web:\n    image: nginx\n    ports: ['0:80']\n",
	))
	.unwrap_err();
	assert!(matches!(err, ComposeError::InvalidPort(_)));
}

#[test]
fn undefined_named_volume_is_rejected() {
	let err = validate_config(&file(
		"services:\n  web:\n    image: nginx\n    volumes: ['data:/x']\n",
	))
	.unwrap_err();
	assert!(format!("{err}").contains("undefined volume 'data'"));
}

#[test]
fn declared_named_volume_passes() {
	validate_config(&file(
		"services:\n  web:\n    image: nginx\n    volumes: ['data:/x']\nvolumes:\n  data:\n",
	))
	.unwrap();
}

#[test]
fn bind_and_anonymous_volumes_are_not_flagged() {
	// Host-path binds and anonymous volumes carry no top-level declaration.
	validate_config(&file(
		"services:\n  web:\n    image: nginx\n    volumes:\n      - ./host:/x\n      - /abs:/y\n      - /data\n",
	))
	.unwrap();
}

#[test]
fn undefined_network_is_rejected() {
	let err = validate_config(&file(
		"services:\n  web:\n    image: nginx\n    networks: [backend]\n",
	))
	.unwrap_err();
	assert!(format!("{err}").contains("undefined network 'backend'"));
}

#[test]
fn declared_network_passes() {
	validate_config(&file(
		"services:\n  web:\n    image: nginx\n    networks: [backend]\nnetworks:\n  backend:\n",
	))
	.unwrap();
}

// The init steps of a service, which are containers of their own.

// An init step is a container of its own: the ports it publishes, the
// networks it joins and the volumes it mounts are checked like the
// service's own, and the error names the step.
#[test]
fn init_step_with_an_undefined_volume_is_rejected() {
	let err = validate_config(&file(
		"services:\n  web:\n    image: nginx\n    pre_start:\n      - volumes: ['missing:/x']\n",
	))
	.unwrap_err();
	assert!(format!("{err}").contains("undefined volume 'missing'"));
	assert!(format!("{err}").contains("web/pre_start[1]"));
}

#[test]
fn init_step_with_an_undefined_network_is_rejected() {
	let err = validate_config(&file(
		"services:\n  web:\n    image: nginx\n    pre_start:\n      - networks: [backend]\n",
	))
	.unwrap_err();
	assert!(format!("{err}").contains("undefined network 'backend'"));
	assert!(format!("{err}").contains("web/pre_start[1]"));
}

#[test]
fn init_step_with_an_out_of_range_port_is_rejected() {
	// The service declares no port at all, so the rejection can only come
	// from the step.
	let err = validate_config(&file(
		"services:\n  web:\n    image: nginx\n    pre_start:\n      - ports: ['99999:80']\n",
	))
	.unwrap_err();
	assert!(matches!(err, ComposeError::InvalidPort(_)));
}

#[test]
fn init_step_with_declared_references_passes() {
	validate_config(&file(
		"services:\n  web:\n    image: nginx\n    pre_start:\n      - volumes: ['data:/x']\n        networks: [backend]\nvolumes:\n  data:\nnetworks:\n  backend:\n",
	))
	.unwrap();
}

#[test]
fn invalid_service_name_is_rejected() {
	let err = validate_config(&file("services:\n  'bad name':\n    image: nginx\n")).unwrap_err();
	assert!(format!("{err}").contains("service name"));
}

#[test]
fn dependency_cycle_is_rejected() {
	let err = validate_config(&file(
		"services:\n  a:\n    image: x\n    depends_on: [b]\n  b:\n    image: y\n    depends_on: [a]\n",
	))
	.unwrap_err();
	assert!(matches!(err, ComposeError::CircularDependency(_)));
}

#[test]
fn dangling_required_dependency_is_rejected() {
	let err = validate_config(&file(
		"services:\n  web:\n    image: nginx\n    depends_on: [ghost]\n",
	))
	.unwrap_err();
	assert!(matches!(err, ComposeError::ServiceNotFound(_)));
}

// validate (the post-parse semantic pass)

#[test]
fn network_mode_with_networks_is_rejected() {
	let yaml = "services:\n  web:\n    image: x\n    network_mode: host\n    networks: [front]\nnetworks:\n  front:\n";
	let err = validate_str(yaml).unwrap_err();
	assert!(err.to_string().contains("mutually exclusive"), "got: {err}");
}

#[test]
fn network_mode_alone_is_accepted() {
	let yaml = "services:\n  web:\n    image: x\n    network_mode: host\n";
	assert!(validate_str(yaml).is_ok());
}

#[test]
fn undefined_network_reference_is_rejected() {
	let yaml = "services:\n  web:\n    image: x\n    networks: [missing]\n";
	let err = validate_str(yaml).unwrap_err();
	assert!(
		err.to_string().contains("undefined network 'missing'"),
		"got: {err}"
	);
}

#[test]
fn declared_network_reference_is_accepted() {
	let yaml = "services:\n  web:\n    image: x\n    networks: [front]\nnetworks:\n  front:\n";
	assert!(validate_str(yaml).is_ok());
}

#[test]
fn bare_service_default_network_is_accepted() {
	// No networks declared at all: the synthesized `default` must satisfy the
	// reference check, not trip it.
	let yaml = "services:\n  web:\n    image: x\n";
	assert!(validate_str(yaml).is_ok());
}

#[test]
fn explicit_default_network_reference_is_accepted() {
	// `default` is the implicit project network; referencing it without a
	// top-level entry must not be flagged as undefined.
	let yaml = "services:\n  web:\n    image: x\n    networks: [default]\n";
	assert!(validate_str(yaml).is_ok());
}

#[test]
fn external_network_with_internal_is_rejected() {
	let yaml = "services:\n  web:\n    image: x\n    networks: [ext]\nnetworks:\n  ext:\n    external: true\n    internal: true\n";
	let err = validate_str(yaml).unwrap_err();
	let msg = err.to_string();
	assert!(msg.contains("external"), "got: {msg}");
	assert!(msg.contains("internal"), "got: {msg}");
}

#[test]
fn external_network_with_ipam_is_rejected() {
	let yaml = "services:\n  web:\n    image: x\n    networks: [ext]\nnetworks:\n  ext:\n    external: true\n    ipam:\n      config:\n        - subnet: 10.0.0.0/24\n";
	let err = validate_str(yaml).unwrap_err();
	assert!(err.to_string().contains("ipam"), "got: {err}");
}

#[test]
fn plain_external_network_is_accepted() {
	let yaml = "services:\n  web:\n    image: x\n    networks: [ext]\nnetworks:\n  ext:\n    external: true\n";
	assert!(validate_str(yaml).is_ok());
}

#[test]
fn external_network_with_name_only_is_accepted() {
	let yaml = "services:\n  web:\n    image: x\n    networks: [ext]\nnetworks:\n  ext:\n    external: true\n    name: shared_net\n";
	assert!(validate_str(yaml).is_ok());
}

#[test]
fn out_of_range_short_port_is_rejected() {
	let yaml = "services:\n  web:\n    image: x\n    ports: ['99999:80']\n";
	assert!(validate_str(yaml).is_err());
}

#[test]
fn invalid_port_protocol_is_rejected() {
	let yaml = "services:\n  web:\n    image: x\n    ports: ['80/banana']\n";
	assert!(validate_str(yaml).is_err());
}

#[test]
fn an_empty_file_and_a_bad_service_name_are_invalid_not_unsupported() {
	for yaml in ["services: {}\n", "services:\n  'a b':\n    image: x\n"] {
		let error = validate_config(&file(yaml)).expect_err(yaml);
		assert!(
			matches!(error, ComposeError::Invalid(_)),
			"{yaml}: {error:?}"
		);
		assert!(
			!error.to_string().contains("unsupported feature"),
			"{error}"
		);
	}
}

// `service:<name>` in network_mode, pid and ipc

#[test]
fn a_service_namespace_naming_a_service_the_file_does_not_define_is_refused() {
	for field in ["network_mode", "pid", "ipc"] {
		let yaml = format!("services:\n  web:\n    image: x\n    {field}: \"service:ghost\"\n");
		let text = validate_str(&yaml).expect_err(field).to_string();
		assert!(
			text.contains("'web'") && text.contains("service:ghost") && text.contains(field),
			"{field}: {text}"
		);
	}
}

#[test]
fn a_control_character_in_a_service_name_does_not_reach_the_message() {
	let error = validate_config(&file("services:\n  \"a\\e[31mb\":\n    image: x\n"))
		.expect_err("the name is invalid");
	assert!(
		!error.to_string().contains('\u{1b}'),
		"{:?}",
		error.to_string()
	);
}

#[test]
fn a_service_namespace_naming_a_defined_service_passes() {
	for field in ["network_mode", "pid", "ipc"] {
		let yaml = format!(
			"services:\n  web:\n    image: x\n    {field}: \"service:other\"\n  other:\n    image: x\n"
		);
		validate_str(&yaml).unwrap_or_else(|e| panic!("{field}: {e}"));
	}
}

#[test]
fn a_control_character_in_a_service_namespace_name_does_not_reach_the_message() {
	let text = validate_str("services:\n  web:\n    image: x\n    pid: \"service:gh\\e[31most\"\n")
		.expect_err("undefined")
		.to_string();
	assert!(!text.contains('\u{1b}'), "{text:?}");
}

#[test]
fn explicit_default_network_next_to_others_is_accepted() {
	let yaml = "services:\n  a:\n    image: x\n    networks: [back, default]\nnetworks:\n  back:\n    internal: true\n";
	assert!(validate_str(yaml).is_ok());
}

#[test]
fn explicit_default_network_alone_is_accepted() {
	assert!(validate_str("services:\n  a:\n    image: x\n    networks: [default]\n").is_ok());
	let map =
		"services:\n  a:\n    image: x\n    networks:\n      default:\n        aliases: [web]\n";
	assert!(validate_str(map).is_ok());
}

#[test]
fn undefined_network_next_to_default_is_still_rejected() {
	let yaml = "services:\n  a:\n    image: x\n    networks: [default, nope]\n";
	assert!(validate_str(yaml).is_err());
}

#[test]
fn a_host_range_on_one_container_port_is_refused_in_a_pod() {
	// A pod publishes every port of such a range, so the entry is named in the refusal.
	let yaml = "x-podman-pod: true\nservices:\n  web:\n    image: x\n    ports:\n      - \"8000-9000:80\"\n";
	let err = validate_str(yaml).expect_err("a range in a pod");
	let text = err.to_string();
	assert!(text.contains("service 'web'"), "{text}");
	assert!(text.contains("8000-9000:80"), "{text}");
}

#[test]
fn a_host_range_on_one_container_port_is_accepted_outside_a_pod() {
	let yaml = "services:\n  web:\n    image: x\n    ports:\n      - \"8000-9000:80\"\n";
	assert!(validate_str(yaml).is_ok());
}

// x-podup-egress: the outbound destinations a service may reach.

// A secret or config a service mounts must be declared at the top level, as a
// volume must be. Without the declaration the object was left out and the
// container started without it.

#[test]
fn undeclared_secret_is_refused_by_the_validation_and_names_the_service() {
	let yaml = "services:\n  a:\n    image: x\n    secrets: [nope]\n";
	let err = validate_str(yaml).expect_err("the validation must refuse the undeclared secret");
	let msg = err.to_string();
	assert!(
		msg.contains("'a'") && msg.contains("undefined secret 'nope'"),
		"{msg}"
	);
	let err = validate_config(&file(yaml)).expect_err("config must refuse it too");
	assert!(format!("{err}").contains("undefined secret 'nope'"));
}

#[test]
fn undeclared_config_is_refused_by_the_validation_and_names_the_service() {
	let yaml = "services:\n  a:\n    image: x\n    configs: [nope]\n";
	let err = validate_str(yaml).expect_err("the validation must refuse the undeclared config");
	let msg = err.to_string();
	assert!(
		msg.contains("'a'") && msg.contains("undefined config 'nope'"),
		"{msg}"
	);
	let err = validate_config(&file(yaml)).expect_err("config must refuse it too");
	assert!(format!("{err}").contains("undefined config 'nope'"));
}

#[test]
fn undeclared_secret_of_an_init_step_is_refused_and_names_the_step() {
	let err = validate_config(&file(
		"services:\n  web:\n    image: nginx\n    pre_start:\n      - command: migrate\n        secrets: [nope]\n",
	))
	.expect_err("an init step's undeclared secret must be refused");
	assert!(format!("{err}").contains("undefined secret 'nope'"));
	assert!(format!("{err}").contains("web/pre_start[1]"));
}

#[test]
fn declared_secret_and_config_pass_validation() {
	let yaml = "services:\n  a:\n    image: x\n    secrets: [tok]\n    configs: [cfg]\nsecrets:\n  tok:\n    content: v\nconfigs:\n  cfg:\n    content: c\n";
	parse_str(yaml).unwrap();
	validate_config(&file(yaml)).unwrap();
}

#[test]
fn a_long_form_host_range_is_refused_in_a_pod() {
	let yaml = "x-podman-pod: true\nservices:\n  web:\n    image: x\n    ports:\n      - target: 80\n        published: \"8000-8001\"\n";
	let err = validate_str(yaml).expect_err("a long-form range in a pod");
	assert!(err.to_string().contains("the long form"), "{err}");
}

/// A range paired with a range publishes no chosen host port, so a pod can honour it.
#[test]
fn a_range_paired_with_a_range_is_accepted_in_a_pod() {
	let yaml = "x-podman-pod: true\nservices:\n  web:\n    image: x\n    ports:\n      - \"8080-8082:80-82\"\n";
	assert!(validate_str(yaml).is_ok());
}

/// A placeholder in a secret or config name is not a reference yet, so the
/// uninterpolated check accepts it, and the resolved check refuses it as undefined.
#[test]
fn a_placeholder_secret_is_checked_only_once_resolved() {
	let yaml = "services:\n  web:\n    image: nginx\n    secrets: ['${SECRET}']\n    configs: ['${CFG}']\n";
	let err = validate_config(&file(yaml)).expect_err("the resolved check refuses it");
	assert!(
		err.to_string().contains("undefined secret '${SECRET}'"),
		"{err}"
	);
	validate_config_uninterpolated(&file(yaml)).unwrap();
}

#[test]
fn a_host_range_of_a_job_is_refused_in_a_pod() {
	// A job runs in the project pod, so its range is refused as a service's is.
	let yaml = "x-podman-pod: true\nservices:\n  web:\n    image: x\njobs:\n  migrate:\n    image: x\n    ports:\n      - \"8000-8010:80\"\n    triggers:\n      manual: true\n";
	let err = validate_str(yaml).expect_err("a job range in a pod");
	assert!(err.to_string().contains("migrate"), "{err}");
}

#[test]
fn a_host_range_of_an_init_step_is_refused_in_a_pod() {
	// An init step runs in the project pod, so its range is refused as a service's is.
	let yaml = "x-podman-pod: true\nservices:\n  web:\n    image: x\n    pre_start:\n      - command: init\n        ports:\n          - \"8000-8010:80\"\n";
	let err = validate_str(yaml).expect_err("a step range in a pod");
	assert!(err.to_string().contains("web/pre_start[1]"), "{err}");
}

/// A secret or a config a service names without declaring it is refused even
/// when the file is read with `--no-interpolate`.
#[test]
fn an_undeclared_secret_or_config_is_refused_uninterpolated() {
	for (yaml, expected) in [
		(
			"services:\n  a:\n    image: x\n    secrets: [nope]\n",
			"undefined secret 'nope'",
		),
		(
			"services:\n  a:\n    image: x\n    configs: [nope]\n",
			"undefined config 'nope'",
		),
	] {
		let err = validate_config_uninterpolated(&file(yaml))
			.expect_err("an undeclared object is refused");
		assert!(err.to_string().contains(expected), "{err}");
	}
}

/// An escaped dollar is not a placeholder: a network written `$${NET}` is still
/// reference-checked, and it is named as written.
#[test]
fn an_escaped_dollar_network_is_still_reference_checked() {
	let err = validate_config_uninterpolated(&file(
		"services:\n  a:\n    image: x\n    networks: ['$${NET}']\n",
	))
	.expect_err("an escaped dollar is not a placeholder");
	assert!(
		err.to_string().contains("undefined network '$${NET}'"),
		"{err}"
	);
}

/// A volume source that holds a placeholder is not reference-checked when the
/// file is read uninterpolated: it may name a volume the value will resolve to.
#[test]
fn a_volume_source_with_a_placeholder_is_not_reference_checked() {
	validate_config_uninterpolated(&file(
		"services:\n  a:\n    image: x\n    volumes:\n      - type: volume\n        source: \"${VOL}\"\n        target: /x\n",
	))
	.expect("a placeholder source is not checked against the top-level volumes");
}

/// A pod is refused only for a host range: one host port, and a range with the
/// pod flag off, both pass.
#[test]
fn a_pod_is_refused_only_for_a_host_range() {
	for (yaml, what) in [
		(
			"x-podman-pod: true\nservices:\n  web:\n    image: x\n    ports: [\"8000:80\"]\n",
			"one host port in a pod",
		),
		(
			"x-podman-pod: false\nservices:\n  web:\n    image: x\n    ports: [\"8000-9000:80\"]\n",
			"a host range with the pod flag off",
		),
	] {
		validate_str(yaml).unwrap_or_else(|e| panic!("{what} must pass: {e}"));
	}
}

/// A job in a pod publishes a host range, as a service does, and is refused.
#[test]
fn a_job_with_a_host_range_is_refused_in_a_pod() {
	let err = validate_str(
		"x-podman-pod: true\nservices:\n  web:\n    image: nginx\njobs:\n  migrate:\n    image: migrate\n    ports: [\"8000-8010:80\"]\n    triggers:\n      manual: true\n",
	)
	.expect_err("a job's host range is refused in a pod");
	let text = err.to_string();
	assert!(
		text.contains("publishes the host range") && text.contains("migrate"),
		"{text}"
	);
}

/// A long-form bind with an empty source is refused: an empty bind source is not
/// an anonymous volume.
#[test]
fn a_bind_with_an_empty_source_is_refused() {
	let err = validate_str(
		"services:\n  web:\n    image: x\n    volumes:\n      - type: bind\n        source: \"\"\n        target: /app\n",
	)
	.expect_err("an empty bind source is refused");
	assert!(err.to_string().contains("empty source"), "{err}");
}
