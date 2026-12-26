//! Per-container input computation, split out of [`super::mod`] so the
//! orchestrator stays under the 400-line ceiling while the helpers stay
//! close to the libpod types they build.

use std::collections::{HashMap, HashSet};

use crate::compose::types::{ComposeFile, Service};
use crate::error::{ComposeError, Result};
use crate::libpod::types::container::{LinuxDevice, LinuxDeviceCgroup, PortMapping};
use crate::ports;

use super::effective_env;
use super::fields::{build_label_file_labels, encode_path_for_label, resolve_container_labels};
use super::host::published_ports::choose_range_ports;
use super::resolve::{config_hash, resolve_volume_name};
use super::security::parse_device_cgroup_rule;
use crate::engine::container::fields::parse_device;
use crate::engine::container::security::cdi_device;
use crate::engine::container_config::cdi_devices;
use crate::engine::Engine;

impl Engine {
	/// The environment a service's container will run with: its own
	/// `environment:` entries, the values its `env_file:` files carry, and the
	/// project environment's value for every bare passthrough key.
	///
	/// Resolved once per service and then shared by the create payload and the
	/// config hash, so the two cannot describe different snapshots of the same
	/// environment.
	pub(in crate::backends::engine) fn effective_env(
		&self,
		service: &Service,
	) -> Result<std::collections::BTreeMap<String, String>> {
		effective_env(service, &self.base_dir, &self.run_env_files)
	}

	/// Resolve a service's named-volume reference to the actual volume name
	/// that `create_volumes` produced: a custom `name:`, the raw name for an
	/// external volume, or the `{project}_{name}` form. An empty reference is an
	/// anonymous volume and is left unchanged; a non-empty reference that is not
	/// declared under the top-level `volumes:` map is rejected (compose-spec).
	pub(super) fn resolved_volume_name(
		&self,
		reference: &str,
		file: &ComposeFile,
	) -> Result<String> {
		resolve_volume_name(reference, &self.project, file)
	}

	/// Compute the final `labels:` map for a container, merging the
	/// compose-file labels, the `x-podman-autoupdate` extension, the
	/// `podup.*` ownership labels, and the `podup.config-files` path list.
	///
	/// `env` is the environment the container is created with; it is folded
	/// into the config hash so a changed `env_file:` (or a changed host value
	/// of a passthrough variable) replaces the container instead of leaving it
	/// running with the environment it had before. `oneoff` is written as the
	/// `podup.oneoff` label.
	pub(super) fn compute_container_labels(
		&self,
		service: &Service,
		file: &ComposeFile,
		service_name: &str,
		env: &std::collections::BTreeMap<String, String>,
		oneoff: bool,
	) -> Result<HashMap<String, String>> {
		let label_file_labels = build_label_file_labels(service, &self.base_dir)?;
		// Per the Compose Specification, deploy.labels are set on the service
		// only and must NOT be applied to containers, so they are not merged here.
		let mut labels = resolve_container_labels(service, label_file_labels);
		// The `x-podman-autoupdate` extension. Rejected at create time when the
		// value is not one of Podman's two policies, so a typo cannot silently
		// leave a container invisible to `podman auto-update`. Mirrors how
		// `x-podman-on-failure` is rejected above (`health_check_on_failure_action`).
		match service.podman_autoupdate() {
			Ok(Some(policy)) => {
				labels.insert(
					"io.containers.autoupdate".to_string(),
					policy.as_str().to_string(),
				);
			}
			Ok(None) => {}
			Err(e) => {
				return Err(ComposeError::Unsupported(format!("{service_name}: {e}")));
			}
		}
		labels.insert("podup.project".to_string(), self.project.clone());
		labels.insert("podup.service".to_string(), service_name.to_string());
		// Written on every container from the caller's flag, never read from the
		// labels: a `podup.oneoff` the file or the image carries cannot make a
		// replica look like a one-off.
		labels.insert("podup.oneoff".to_string(), oneoff.to_string());
		labels.insert(
			crate::engine::objects::working_dir::WORKING_DIR_LABEL.to_string(),
			self.working_dir_label(),
		);
		// `create_project_secrets` runs before this is reached, so any
		// `file:` source in the project already has a recorded digest; pass
		// the snapshot through so the hash describes the bytes that were
		// actually uploaded, not the bytes on disk at label time.
		let digests = self
			.uploaded_file_digests
			.lock()
			.expect("uploaded_file_digests mutex poisoned");
		labels.insert(
			"podup.config-hash".to_string(),
			config_hash(service, file, &self.project, &self.base_dir, &digests, env)?,
		);
		drop(digests);
		// Where this project's compose file lives. `ls` discovers projects purely
		// by label and keeps no other record, so without this its `ConfigFiles`
		// column can only ever be blank. Omitted rather than written empty when the
		// caller did not supply the paths, so a reader can tell "not recorded" from
		// "recorded as nothing".
		if !self.compose_files.is_empty() {
			let joined = self
				.compose_files
				.iter()
				// URL-encode any `,` so a path containing one cannot visually merge
				// with the next entry when the joined label is split back on `,`.
				.map(|p| encode_path_for_label(&p.display().to_string()))
				.collect::<Vec<_>>()
				.join(",");
			labels.insert("podup.config-files".to_string(), joined);
		}
		Ok(labels)
	}

	/// Compute the libpod `portmappings` and `expose` maps for one service.
	/// In pod mode the pod publishes every service's ports, so the per-container
	/// `portmappings` is empty; `expose` is built either way so the
	/// image-side `EXPOSE` shape stays visible to the engine.
	///
	/// A host range that publishes one container port gets one host port of the
	/// range here, chosen against the container named `container_name`, which
	/// the create replaces (see [`choose_range_ports`]).
	pub(super) async fn compute_portmappings_and_expose(
		&self,
		container_name: &str,
		service: &Service,
		in_pod: bool,
		named: &HashSet<(String, u16)>,
	) -> Result<(Vec<PortMapping>, HashMap<u16, String>)> {
		let parsed_ports = ports::parse_ports(&service.ports)?;
		let mut expose: HashMap<u16, String> = parsed_ports
			.iter()
			.map(|p| (p.container_port, p.protocol.clone()))
			.collect();
		let portmappings = if in_pod {
			Vec::new()
		} else {
			let previous = if parsed_ports.iter().any(|p| p.host_range.is_some()) {
				self.host_bindings(container_name).await?
			} else {
				Vec::new()
			};
			let chosen = choose_range_ports(
				&self.host_port_claims,
				container_name,
				parsed_ports,
				&previous,
				named,
			)
			.await?;
			ports::to_libpod(&chosen)
		};
		for raw in &service.expose {
			let (port_str, proto) = if let Some(idx) = raw.rfind('/') {
				(&raw[..idx], raw[idx + 1..].to_string())
			} else {
				(raw.as_str(), "tcp".to_string())
			};
			if let Ok(p) = port_str.parse::<u16>() {
				expose.entry(p).or_insert(proto);
			}
		}
		Ok((portmappings, expose))
	}

	/// Compute the device list and the device cgroup rules for one service:
	/// the per-device OCI nodes (each carrying its whole `devices:` entry as
	/// the path, so Podman reads the permissions from it), the CDI device
	/// names, and the structured `device_cgroup_rules:` entries (malformed
	/// entries are warned and dropped).
	pub(super) fn compute_devices_and_rules(
		&self,
		service: &Service,
	) -> (Vec<LinuxDevice>, Vec<LinuxDeviceCgroup>) {
		let mut devices: Vec<LinuxDevice> = service
			.devices
			.iter()
			.map(|raw| parse_device(raw))
			.collect();
		// CDI device names ride in the same array; Podman pulls them out by path.
		devices.extend(cdi_devices(service).into_iter().map(cdi_device));
		let device_cgroup_rule: Vec<LinuxDeviceCgroup> = service
			.device_cgroup_rules
			.iter()
			.filter_map(|r| {
				parse_device_cgroup_rule(r).or_else(|| {
					tracing::warn!("device_cgroup_rules entry '{r}' is malformed and is ignored");
					None
				})
			})
			.collect();
		(devices, device_cgroup_rule)
	}
}
