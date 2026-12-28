//! The generated filter: every field the declaration and the plan name.

use crate::compose::types::command::Command;
use crate::compose::types::{
	IngressSpec, PortMapping, RestartPolicy, Service, ServiceConfigRef, ServiceNetworks,
};

use super::{build, IMAGE};

/// The declaration of a service that asks for a filter.
fn spec() -> IngressSpec {
	IngressSpec {
		policy: "./ingress.policy".to_string(),
		port: 3000,
		publish: "127.0.0.1:8080".to_string(),
		pack: None,
		mem_limit: None,
		cpus: None,
	}
}

/// The service the filter stands in front of.
fn owner() -> Service {
	Service {
		image: Some("example/app".to_string()),
		profiles: vec!["web".to_string()],
		..Default::default()
	}
}

#[test]
fn the_filter_carries_every_field_of_the_generated_service() {
	let filter = build("app", &owner(), &spec());

	assert_eq!(filter.image.as_deref(), Some(IMAGE));
	assert!(matches!(&filter.command, Some(Command::Exec(args)) if args == &["/policy"]));
	// The config reference has no `PartialEq`, so each field is matched.
	assert!(matches!(
		filter.configs.as_slice(),
		[ServiceConfigRef::Long {
			source,
			target,
			uid,
			gid,
			mode,
		}] if source.as_str() == "ingress-app"
			&& target.as_deref() == Some("/policy")
			&& uid.as_deref() == Some("1000")
			&& gid.as_deref() == Some("1000")
			&& *mode == Some(0o444)
	));
	assert_eq!(
		filter.networks.names(),
		["ingress-in-app".to_string(), "ingress-pub-app".to_string()]
	);
	assert!(matches!(filter.networks, ServiceNetworks::Map(_)));
	assert!(matches!(
		filter.ports.as_slice(),
		[PortMapping::Short(address)] if address.as_str() == "127.0.0.1:8080:8080"
	));
	assert_eq!(filter.read_only, Some(true));
	assert_eq!(filter.cap_drop, ["ALL"]);
	assert_eq!(filter.security_opt, ["no-new-privileges:true"]);
	assert_eq!(filter.mem_limit.as_deref(), Some("128m"));
	assert_eq!(filter.memswap_limit.as_deref(), Some("128m"));
	assert_eq!(filter.user.as_deref(), Some("1000:1000"));
	assert_eq!(filter.userns_mode.as_deref(), Some("auto:size=1024"));
	assert_eq!(filter.init, Some(true));
	assert_eq!(filter.cpus.as_deref(), Some("1.0"));
	assert_eq!(filter.pids_limit, Some(64));
	assert_eq!(filter.restart, Some(RestartPolicy::UnlessStopped));
	assert_eq!(filter.profiles, ["web"]);
	assert_eq!(
		filter
			.unknown
			.get("x-podup-ingress-proxy")
			.and_then(serde_yaml::Value::as_str),
		Some("app")
	);
}

#[test]
fn the_filter_without_the_two_keys_uses_the_starting_values() {
	let filter = build("app", &owner(), &spec());
	assert_eq!(filter.mem_limit.as_deref(), Some("128m"));
	assert_eq!(filter.memswap_limit.as_deref(), Some("128m"));
	assert_eq!(filter.cpus.as_deref(), Some("1.0"));
}

#[test]
fn the_filter_with_the_two_keys_uses_them() {
	let mut spec = spec();
	spec.mem_limit = Some("256m".to_string());
	spec.cpus = Some("2.0".to_string());
	let filter = build("app", &owner(), &spec);
	assert_eq!(filter.mem_limit.as_deref(), Some("256m"));
	assert_eq!(filter.memswap_limit.as_deref(), Some("256m"));
	assert_eq!(filter.cpus.as_deref(), Some("2.0"));
}

#[test]
fn the_image_is_named_by_digest() {
	let digest = IMAGE
		.strip_prefix("ghcr.io/glyndor/podup-ingress@sha256:")
		.expect("the filter image is named by its sha256 digest");
	assert_eq!(digest.len(), 64);
	assert!(digest
		.bytes()
		.all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')));
	assert_eq!(IMAGE.matches(':').count(), 1);
}

#[test]
fn a_blank_memory_limit_is_the_default_not_the_blank_text() {
	let mut spec = spec();
	spec.mem_limit = Some("  ".to_string());
	let filter = build("app", &owner(), &spec);
	assert_eq!(filter.mem_limit.as_deref(), Some("128m"));
	assert_eq!(filter.memswap_limit.as_deref(), Some("128m"));
}

#[test]
fn a_blank_cpu_count_is_the_default_not_the_blank_text() {
	let mut spec = spec();
	spec.cpus = Some(String::new());
	assert_eq!(build("app", &owner(), &spec).cpus.as_deref(), Some("1.0"));
	spec.cpus = Some("  ".to_string());
	assert_eq!(build("app", &owner(), &spec).cpus.as_deref(), Some("1.0"));
}

#[test]
fn the_filter_takes_none_of_the_owners_runtime_settings_but_its_profiles() {
	let file = crate::parse_str(
		"services:\n  app:\n    image: x\n    profiles: [web]\n    restart: always\n    user: \"1000:1000\"\n    environment: {A: b}\n    labels: {x: y}\n    volumes: [\"/a:/b\"]\n    depends_on: [db]\n",
	)
	.expect("the project parses");
	let parsed = &file.services["app"];
	let filter = build("app", parsed, &spec());
	let baseline = build("app", &owner(), &spec());

	// `Service` has no `PartialEq`, so the settings are compared by their debug text.
	assert_eq!(
		format!("{:?}", filter.restart),
		format!("{:?}", baseline.restart)
	);
	assert_eq!(format!("{:?}", filter.user), format!("{:?}", baseline.user));
	assert_eq!(
		format!("{:?}", filter.environment),
		format!("{:?}", baseline.environment)
	);
	assert_eq!(
		format!("{:?}", filter.labels),
		format!("{:?}", baseline.labels)
	);
	assert_eq!(
		format!("{:?}", filter.volumes),
		format!("{:?}", baseline.volumes)
	);
	assert_eq!(
		format!("{:?}", filter.depends_on),
		format!("{:?}", baseline.depends_on)
	);
	assert_eq!(filter.profiles, parsed.profiles);
}

#[test]
fn the_filter_takes_none_of_the_owners_privilege_devices_secrets_or_ports() {
	let file = crate::parse_str(
		"services:\n  app:\n    image: x\n    profiles: [web]\n    privileged: true\n    cap_add: [NET_ADMIN]\n    network_mode: host\n    read_only: false\n    devices: [\"/dev/fuse:/dev/fuse\"]\n    command: [\"sh\", \"-c\", \"run\"]\n    entrypoint: [\"/entry\"]\n    env_file: [.env]\n    secrets: [tok]\n    security_opt: [\"seccomp=unconfined\"]\n    ports: [\"8080:80\"]\nsecrets:\n  tok:\n    file: ./tok\n",
	)
	.expect("the project parses");
	let parsed = &file.services["app"];
	let filter = build("app", parsed, &spec());
	let baseline = build("app", &owner(), &spec());

	assert_eq!(filter.privileged, None);
	assert!(filter.cap_add.is_empty());
	assert_eq!(filter.network_mode, None);
	assert!(filter.devices.is_empty());
	assert!(filter.entrypoint.is_none());
	assert!(filter.secrets.is_empty());
	assert_eq!(
		format!("{:?}", filter.env_file),
		format!("{:?}", baseline.env_file)
	);
	assert!(matches!(
		&filter.command,
		Some(Command::Exec(args)) if args == &["/policy"]
	));
	// The owner's only published port is not carried: the filter publishes its own.
	assert!(matches!(
		filter.ports.as_slice(),
		[PortMapping::Short(address)] if address.as_str() == "127.0.0.1:8080:8080"
	));
	// The owner's `read_only: false` and `seccomp=unconfined` do not reach the filter.
	assert_eq!(filter.read_only, Some(true));
	assert_eq!(filter.security_opt, ["no-new-privileges:true"]);
	assert_eq!(filter.cap_drop, ["ALL"]);
}
