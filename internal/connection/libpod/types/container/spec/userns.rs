//! I encode the storage options required for automatic and explicit user namespaces.

use serde::Serialize;

use super::Namespace;

/// I mirror the untagged Go IDMappingOptions fields used by user namespace mappings.
#[derive(Serialize)]
pub struct IdMappingOptions {
	#[serde(rename = "HostUIDMapping")]
	host_uid_mapping: bool,
	#[serde(rename = "HostGIDMapping")]
	host_gid_mapping: bool,
	#[serde(rename = "AutoUserNs")]
	auto_user_ns: bool,
	#[serde(rename = "AutoUserNsOpts")]
	auto_user_ns_opts: AutoUserNsOptions,
	#[serde(rename = "UIDMap", skip_serializing_if = "Vec::is_empty")]
	uid_map: Vec<IdMap>,
	#[serde(rename = "GIDMap", skip_serializing_if = "Vec::is_empty")]
	gid_map: Vec<IdMap>,
}

#[derive(Default, Serialize)]
struct AutoUserNsOptions {
	#[serde(rename = "Size")]
	size: u32,
}

/// I map `size` IDs starting at `container_id` inside the container onto `host_id` outside it.
#[derive(Serialize)]
struct IdMap {
	container_id: u32,
	host_id: u32,
	size: u32,
}

impl IdMappingOptions {
	/// I map the container's IDs 0..`size` onto the host IDs `base`..`base + size` for both
	/// user and group, with no automatic allocation.
	pub fn explicit(base: u32, size: u32) -> Self {
		let map = || {
			vec![IdMap {
				container_id: 0,
				host_id: base,
				size,
			}]
		};
		Self {
			host_uid_mapping: false,
			host_gid_mapping: false,
			auto_user_ns: false,
			auto_user_ns_opts: AutoUserNsOptions::default(),
			uid_map: map(),
			gid_map: map(),
		}
	}
}

impl Namespace {
	/// I supply auto allocation options; Podman computes keep-id and nomap maps.
	pub fn id_mappings(&self) -> Result<Option<IdMappingOptions>, String> {
		if self.nsmode != "auto" {
			return Ok(None);
		}
		let mut options = AutoUserNsOptions::default();
		if let Some(value) = &self.value {
			for option in value.split(',') {
				let Some(size) = option.strip_prefix("size=") else {
					return Err(format!(
						"unsupported auto user namespace option {option:?}; expected size=<uint32>"
					));
				};
				options.size = size
					.parse()
					.ok()
					.filter(|_| size.bytes().all(|byte| byte.is_ascii_digit()))
					.ok_or_else(|| {
						format!("invalid auto user namespace size {size:?}; expected uint32")
					})?;
			}
		}
		Ok(Some(IdMappingOptions {
			host_uid_mapping: false,
			host_gid_mapping: false,
			auto_user_ns: true,
			auto_user_ns_opts: options,
			uid_map: Vec::new(),
			gid_map: Vec::new(),
		}))
	}
}

#[cfg(test)]
#[path = "userns_tests.rs"]
mod tests;
