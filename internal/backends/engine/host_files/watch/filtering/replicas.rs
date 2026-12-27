//! The running replicas of a service, read from the project listing, and the
//! entries that sync to them (#1984).

use crate::backends::engine::host_files::watch::filtering::events::ProjectListing;
use crate::backends::engine::host_files::watch::RuleEntry;

/// The running replicas of `service_name` in `listing`, as (container name,
/// container id), in replica order. `None` when the listing failed.
pub(in crate::backends::engine::host_files::watch) fn running_replicas_in(
	listing: &ProjectListing,
	service_name: &str,
) -> Option<Vec<(String, String)>> {
	let entries = listing.as_ref()?;
	let mut live: Vec<(String, String)> = entries
		.iter()
		.filter(|entry| {
			let one_off = entry
				.labels
				.get("podup.oneoff")
				.is_some_and(|v| v == "true");
			let service = entry.labels.get("podup.service").map(String::as_str);
			entry.state.eq_ignore_ascii_case("running") && !one_off && service == Some(service_name)
		})
		.filter_map(|entry| {
			let name = entry.names.first()?.trim_start_matches('/').to_string();
			Some((name, entry.id.clone()))
		})
		.collect();
	// The same replica order as `watched_replica_names`.
	live.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)));
	Some(live)
}

/// The entries of the replicas of the rule's service that run in `listing`, each
/// with its session record, except the ones the placeholder leaves to their own
/// entries. The overflow resync and a change reach the replicas this way.
pub(super) fn running_replica_entries(
	entry: &RuleEntry,
	listing: &ProjectListing,
) -> Vec<RuleEntry> {
	let Some(live) = running_replicas_in(listing, &entry.service_name) else {
		return Vec::new();
	};
	let Ok(mut records) = entry.uploads.lock() else {
		return Vec::new();
	};
	let uncovered: Vec<(String, String)> = live
		.into_iter()
		.filter(|(name, _)| !records.is_covered(name))
		.collect();
	uncovered
		.into_iter()
		.map(|(container_name, id)| RuleEntry {
			container_name,
			running: true,
			uploads: records.replica(&id),
			..entry.clone()
		})
		.collect()
}

/// True when the rule's placeholder leaves out replicas that have their own entry.
pub(super) fn template_covers_running(template: &RuleEntry) -> bool {
	template
		.uploads
		.lock()
		.is_ok_and(|uploads| uploads.covers_running())
}
