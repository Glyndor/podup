//! The generated filter: the container that stands in front of the service
//! that declared it.

use indexmap::IndexMap;

use crate::compose::types::command::Command;
use crate::compose::types::{
	IngressSpec, PortMapping, RestartPolicy, Service, ServiceConfigRef, ServiceNetworks,
};

use super::{config_name, in_net, pub_net, IMAGE, LISTEN, MARK};
use crate::compose::sidecar::ids::{SIDECAR_ID_RANGE, SIDECAR_UID};

/// The memory the filter is allowed when the declaration names none.
const DEFAULT_MEMORY: &str = "128m";

/// The share of a CPU the filter is allowed when the declaration names none.
const DEFAULT_CPUS: &str = "1.0";

/// The limit the declaration names, or `None` when it names none: a blank
/// value is unset, the same as a missing one.
pub(super) fn given_limit(value: Option<&str>) -> Option<&str> {
	value.filter(|text| !text.trim().is_empty())
}

/// Where the policy is mounted inside the filter; the filter reads it from
/// its command line.
const POLICY_PATH: &str = "/policy";

/// Build the filter of `owner`, whose declaration is `spec`.
pub(super) fn build(owner: &str, owner_svc: &Service, spec: &IngressSpec) -> Service {
	let mut networks = IndexMap::new();
	networks.insert(in_net(owner), None);
	networks.insert(pub_net(owner), None);
	let mut unknown = IndexMap::new();
	unknown.insert(
		MARK.to_string(),
		serde_yaml::Value::String(owner.to_string()),
	);
	let memory = given_limit(spec.mem_limit.as_deref())
		.unwrap_or(DEFAULT_MEMORY)
		.to_string();
	Service {
		image: Some(IMAGE.to_string()),
		command: Some(Command::Exec(vec![POLICY_PATH.to_string()])),
		configs: vec![ServiceConfigRef::Long {
			source: config_name(owner),
			target: Some(POLICY_PATH.to_string()),
			uid: Some(SIDECAR_UID.to_string()),
			gid: Some(SIDECAR_UID.to_string()),
			mode: Some(0o444),
		}],
		networks: ServiceNetworks::Map(networks),
		ports: vec![PortMapping::Short(format!("{}:{LISTEN}", spec.publish))],
		read_only: Some(true),
		cap_drop: vec!["ALL".to_string()],
		security_opt: vec!["no-new-privileges:true".to_string()],
		mem_limit: Some(memory.clone()),
		memswap_limit: Some(memory),
		user: Some(format!("{SIDECAR_UID}:{SIDECAR_UID}")),
		userns_mode: Some(format!("auto:size={SIDECAR_ID_RANGE}")),
		init: Some(true),
		cpus: Some(
			given_limit(spec.cpus.as_deref())
				.unwrap_or(DEFAULT_CPUS)
				.to_string(),
		),
		pids_limit: Some(64),
		restart: Some(RestartPolicy::UnlessStopped),
		profiles: owner_svc.profiles.clone(),
		unknown,
		..Default::default()
	}
}

#[cfg(test)]
#[path = "service/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "service/publish_tests.rs"]
mod publish_tests;
