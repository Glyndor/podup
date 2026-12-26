//! The pre_start step containers an interrupted `up` can leave behind, and the
//! service that owns each one.
//!
//! A step is created with the label `<service>-pre-start-<n>` in place of the
//! service name, so the teardown, which looks containers up by service, would
//! never find it. The owner is the name before that suffix.

use std::collections::{HashMap, HashSet};

/// The service a step label belongs to: the name before the last
/// `-pre-start-<n>` suffix, or `None` for a label that is not a step label.
fn owner_of_step(label: &str) -> Option<&str> {
	let (owner, index) = label.rsplit_once("-pre-start-")?;
	let digits = !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit());
	(!owner.is_empty() && digits && index.parse::<u32>().is_ok()).then_some(owner)
}

/// Moves the containers grouped under a step label of a declared service into
/// the group of that service, so `down` of the service removes them too. A
/// step of a service the file does not declare stays where it is, and so does
/// a label the file declares itself: that is a service of its own, even when
/// its name has the shape of a step.
pub(super) fn adopt_pre_start_steps(
	by_service: &mut HashMap<String, Vec<String>>,
	declared: &HashSet<&str>,
) {
	let moves: Vec<(String, String)> = by_service
		.keys()
		.filter_map(|label| {
			if declared.contains(label.as_str()) {
				return None;
			}
			let owner = owner_of_step(label)?;
			declared
				.contains(owner)
				.then(|| (label.clone(), owner.to_string()))
		})
		.collect();
	for (label, owner) in moves {
		if let Some(names) = by_service.remove(&label) {
			by_service.entry(owner).or_default().extend(names);
		}
	}
}

#[cfg(test)]
#[path = "pre_start_steps_tests.rs"]
mod tests;
