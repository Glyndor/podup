//! The services whose `tcp:` names `up` resolves before it writes any rules
//! file. A proxy's rules file is written from its owner's declaration, so a run
//! that starts the proxy resolves the owner's names as well, even when the owner
//! is not one of the services it starts.

use std::collections::HashSet;

use crate::compose::types::ComposeFile;

/// The services `up` resolves: the enabled services it starts, and the owner of
/// every generated proxy it starts. With no target list every enabled service is
/// started, so the owners of the proxies are already among them.
pub(super) fn resolution_scope(
	file: &ComposeFile,
	enabled: &HashSet<String>,
	started: Option<&HashSet<String>>,
) -> HashSet<String> {
	let is_started = |name: &str| started.is_none_or(|set| set.contains(name));
	let mut scope: HashSet<String> = enabled
		.iter()
		.filter(|name| is_started(name.as_str()))
		.cloned()
		.collect();
	for (name, svc) in &file.services {
		if !is_started(name.as_str()) {
			continue;
		}
		if let Some(owner) = svc
			.unknown
			.get(crate::compose::egress::MARK)
			.and_then(serde_yaml::Value::as_str)
		{
			scope.insert(owner.to_string());
		}
	}
	scope
}

#[cfg(test)]
#[path = "egress_scope_tests.rs"]
mod tests;
