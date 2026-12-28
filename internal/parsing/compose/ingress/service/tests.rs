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
