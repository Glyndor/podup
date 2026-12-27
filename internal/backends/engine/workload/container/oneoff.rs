//! What a `run` one-off does not inherit from its service.

use std::collections::HashMap;

use crate::libpod::types::container::PerNetworkOptions;

/// A one-off does not answer to the service's network aliases or to its name.
/// `docker compose run` adds them only with `--use-aliases`; without it a lookup
/// of the service reached the maintenance container as well as the real ones.
/// The container stays reachable by its own name and id.
pub(super) fn drop_service_aliases(
	oneoff: bool,
	networks: &mut HashMap<String, PerNetworkOptions>,
) {
	if !oneoff {
		return;
	}
	for options in networks.values_mut() {
		options.aliases.clear();
	}
}

#[cfg(test)]
#[path = "oneoff_tests.rs"]
mod tests;
