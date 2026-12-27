//! Unit tests for the build-context tar assembly and `.dockerignore`
//! matching in [`super`] (split out to keep the module under the source
//! line limit).

use super::{
	build_context_tar, build_context_tar_with_inline, map_additional_context, stream_directory_tar,
};
use crate::engine::context::ignore_patterns::read_patterns;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

mod additional_context;
mod anchored;
mod build_secrets;
mod context_tar;
mod docker_rules;
mod dockerfile_ignore;
mod dockerfile_path;
#[cfg(unix)]
mod hostile;
#[cfg(unix)]
mod ignore_links;
mod inline_tar;
mod read_patterns;

/// The entries of a gzipped build context, as `(name, type, body)`.
fn tar_entries(gz: &[u8]) -> Vec<(String, tar::EntryType, Vec<u8>)> {
	use flate2::read::GzDecoder;
	use std::io::Read;

	let mut raw = Vec::new();
	GzDecoder::new(gz).read_to_end(&mut raw).unwrap();
	let mut archive = tar::Archive::new(raw.as_slice());
	archive
		.entries()
		.unwrap()
		.map(|entry| {
			let mut entry = entry.unwrap();
			let name = entry.path().unwrap().to_string_lossy().into_owned();
			let kind = entry.header().entry_type();
			let mut body = Vec::new();
			entry.read_to_end(&mut body).unwrap();
			(name, kind, body)
		})
		.collect()
}
