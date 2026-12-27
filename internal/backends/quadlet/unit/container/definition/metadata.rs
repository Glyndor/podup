//! The metadata a container carries: its labels, its auto-update policy, its
//! annotations and its sysctls.

use std::collections::HashMap;
use std::path::Path;

use crate::compose::types::{ComposeFile, Service};
use crate::engine::container::{config_hash, effective_env};
use crate::engine::{
	read_label_file_labels, resolve_container_labels, LabelFileIssue, LabelFileLabels,
};

use super::super::{sorted_label_pairs, Section};

/// Emit the service's own and label-file `Label=` lines, the ownership labels
/// with the config hash, and the `AutoUpdate=` line the `x-podman-autoupdate`
/// extension maps to.
pub(in super::super) fn emit_labels(
	name: &str,
	project: &str,
	service: &Service,
	base_dir: &Path,
	file: &ComposeFile,
	container: &mut Section,
	warnings: &mut Vec<String>,
) {
	let LabelFileLabels {
		labels: file_labels,
		issues,
	} = read_label_file_labels(service, base_dir);
	for issue in issues {
		match issue {
			LabelFileIssue::Unreadable { path, error } => warnings.push(format!(
				"{name}: label_file: cannot read {}: {error}",
				path.display()
			)),
			LabelFileIssue::Rejected { path, line, reason } => warnings.push(format!(
				"{name}: label_file {} line {line}: rejected ({reason}); the label is omitted",
				path.display()
			)),
		}
	}
	let labels = resolve_container_labels(service, file_labels);
	for (key, val) in sorted_label_pairs(labels) {
		container.add("Label", format!("{key}={val}"));
	}
	// Ownership labels, mirroring the live engine: tag every generated container
	// with its project and service so it is traceable/removable by label the same
	// way a running one is.
	container.add("Label", format!("podup.project={project}"));
	container.add("Label", format!("podup.service={name}"));
	// The config hash the create path writes on this service's container. podup
	// recognises a container as its own by this label, so a unit without it would
	// leave `up`, `down` and `scale` treating the container as foreign.
	match unit_config_hash(service, file, project, base_dir) {
		Ok(hash) => container.add("Label", format!("podup.config-hash={hash}")),
		Err(e) => warnings.push(format!(
			"{name}: cannot compute podup.config-hash ({e}); its container is not recognised as podup's own"
		)),
	}
	// The `x-podman-autoupdate` extension. Quadlet's `AutoUpdate=` key sets
	// the `io.containers.autoupdate` label itself at daemon-reload, so the
	// `Label=` line is intentionally NOT emitted here, that would duplicate
	// it. An invalid value is warned about rather than refused: generation has
	// no error channel here, and writing an unrecognised `AutoUpdate=` would
	// make Quadlet drop the whole unit at daemon-reload, a far worse failure
	// than the key being absent. The live `up` path rejects the same value
	// outright, where it can.
	match service.podman_autoupdate() {
		Ok(Some(policy)) => container.add("AutoUpdate", policy.as_str().to_string()),
		Ok(None) => {}
		Err(e) => warnings.push(format!("{name}: {e}")),
	}
}

/// The config hash the create path computes for a container of `service`. A
/// unit is generated without a running engine, so no secret is uploaded: each
/// `file:` secret is read from disk, the same bytes an `up` that uploads it
/// reads. The environment is the one the service declares, without the global
/// `--env-file` files.
fn unit_config_hash(
	service: &Service,
	file: &ComposeFile,
	project: &str,
	base_dir: &Path,
) -> crate::error::Result<String> {
	let env = effective_env(service, base_dir, &[])?;
	config_hash(service, file, project, base_dir, &HashMap::new(), &env)
}

/// Emit one `Annotation=` line per entry in `annotations:`.
pub(in super::super) fn emit_annotations(service: &Service, container: &mut Section) {
	for ann in sorted_label_pairs(service.annotations.to_map()) {
		container.add("Annotation", format!("{}={}", ann.0, ann.1));
	}
}

/// Emit one `Sysctl=` line per entry in `sysctls:`.
pub(in super::super) fn emit_sysctls(service: &Service, container: &mut Section) {
	for (key, val) in sorted_label_pairs(service.sysctls.to_map()) {
		container.add("Sysctl", format!("{key}={val}"));
	}
}
