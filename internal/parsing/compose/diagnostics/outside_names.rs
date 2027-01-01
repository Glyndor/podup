//! Warnings for the `volumes_from` and `links` entries that name something this
//! file does not declare. Podman takes a `volumes_from` name as a container
//! name, so that container is the one mounted; a `links` name gets no link at
//! all, because Podman has no link option and a name that is no service of the
//! file has no network alias to give. Each name is said once per list.

use std::collections::HashSet;

use crate::compose::dependencies::{parse_volumes_from_entry, VolumesFromRef};
use crate::compose::types::{ComposeFile, Service};

use super::ContainerUnits;

pub(super) fn outside_names(file: &ComposeFile, units: &ContainerUnits<'_>, out: &mut Vec<String>) {
	for (name, def) in units {
		volumes_from_names(file, name, def, out);
		links_names(file, name, def, out);
	}
}

/// Whether `target` is a container the file declares, a service or a job.
fn declared(file: &ComposeFile, target: &str) -> bool {
	file.services.contains_key(target) || file.jobs.contains_key(target)
}

fn volumes_from_names(file: &ComposeFile, name: &str, def: &Service, out: &mut Vec<String>) {
	let mut warned = HashSet::new();
	for entry in &def.volumes_from {
		let (reference, _mode) = parse_volumes_from_entry(entry);
		let VolumesFromRef::Service(target) = reference else {
			continue;
		};
		if declared(file, target) || !warned.insert(target) {
			continue;
		}
		out.push(format!(
			"service '{name}': volumes_from names '{target}', which is not a service of this \
			 file; a container with that name is used"
		));
	}
}

fn links_names(file: &ComposeFile, name: &str, def: &Service, out: &mut Vec<String>) {
	let mut warned = HashSet::new();
	for link in &def.links {
		let target = link
			.split_once(':')
			.map_or(link.as_str(), |(head, _alias)| head);
		if declared(file, target) || !warned.insert(target) {
			continue;
		}
		out.push(format!(
			"service '{name}': links names '{target}', which is not a service of this file; \
			 the link is ignored"
		));
	}
}
