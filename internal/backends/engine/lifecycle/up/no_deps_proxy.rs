//! `up --no-deps` of a service that declares `x-podup-egress`. This run does not
//! start the service's proxy, so the proxy must already be running with the
//! configuration the declaration gives. Otherwise the service would start with
//! proxy variables that point at nothing, and its outbound traffic would be lost
//! without an error.

use std::collections::{HashMap, HashSet};

use crate::compose::types::ComposeFile;
use crate::engine::container::config_hash;
use crate::engine::Engine;
use crate::error::{ComposeError, Result};

impl Engine {
	/// Refuse `up --no-deps` for a declaring service in `started` whose generated
	/// proxy is not in `started` and is not running with the current configuration.
	pub(super) async fn refuse_no_deps_without_proxy(
		&self,
		file: &ComposeFile,
		started: &HashSet<String>,
	) -> Result<()> {
		let mut owners: Vec<&String> = started
			.iter()
			.filter(|name| {
				file.services
					.get(*name)
					.is_some_and(|svc| svc.egress.is_some())
			})
			.collect();
		owners.sort();
		if owners.is_empty() {
			return Ok(());
		}
		let containers = self.project_container_entries().await?;
		for owner in owners {
			let proxy = crate::compose::egress::proxy_name(owner);
			if started.contains(&proxy) {
				continue;
			}
			// A file that was not loaded through `add_proxies` can declare a service
			// with no generated proxy in it. No proxy is then running, so the check
			// refuses, the same as for a proxy that is not running.
			let running = match file.services.get(&proxy) {
				None => false,
				// Only a generated proxy is the proxy: an author's service with the same
				// name carries no mark, and is not counted.
				Some(proxy_svc)
					if proxy_svc.unknown.get(crate::compose::egress::MARK)
						== Some(&serde_yaml::Value::String(owner.to_string())) =>
				{
					let env = self.effective_env(proxy_svc)?;
					let expected = config_hash(
						proxy_svc,
						file,
						&self.project,
						&self.base_dir,
						&HashMap::new(),
						&env,
					)?;
					containers.iter().any(|entry| {
						entry.state == "running"
							&& entry.labels.get("podup.project") == Some(&self.project)
							&& entry.labels.get("podup.service") == Some(&proxy)
							&& entry.labels.get("podup.config-hash") == Some(&expected)
					})
				}
				Some(_) => false,
			};
			if !running {
				return Err(ComposeError::Unsupported(format!(
					"service '{}' declares x-podup-egress, and --no-deps does not start its egress \
					 proxy '{}'; the proxy must already be running with the current configuration, \
					 or run up without --no-deps",
					crate::error::sanitize_name(owner),
					crate::error::sanitize_name(&proxy)
				)));
			}
		}
		Ok(())
	}
}
