//! Decide how the build context reaches libpod: a remote `remote=` URL
//! (no body), or a streamed context tar.
//!
//! Split out of `service/mod.rs` so the dispatching loop there stays under
//! the source-line limit. The companion to
//! [`super::super::Engine::build_service`]: the body plan, the resolved
//! Dockerfile name and the in-tar build secret specs come back from
//! one call and feed straight into the `POST /libpod/build?` below.

use std::path::PathBuf;

use crate::compose::types::{BuildConfig, ComposeFile, Service};
use crate::error::{ComposeError, Result};

use super::super::context::{
	additional_context_kind, dockerfile_leaves_context, normalize_dockerfile_name, AdditionalKind,
	INLINE_DOCKERFILE_NAME, OUTSIDE_DOCKERFILE_NAME,
};
use super::super::is_remote_context;
use super::super::names::fold_dockerfile_folder;
use super::super::{BodyPlan, Engine};
use super::stream::ContextSource;
use crate::host_path::{dockerfile_name_in_context, PathStyle};

/// What the request body carries, plus the companion values needed
/// to build it: the resolved Dockerfile name and the in-tar build
/// secret specs.
pub(in crate::backends::engine) struct BuildPlan {
	/// Either `Empty` (remote context, no body) or `Stream { ... }`
	/// for the local-directory tar path.
	pub(in crate::backends::engine) body: BodyPlan,
	/// The remote context URL for the `remote` query parameter, when the
	/// context is remote.
	pub(in crate::backends::engine) remote: Option<String>,
	/// Dockerfile name as the libpod endpoint should see it.
	pub(in crate::backends::engine) dockerfile: String,
	/// In-tar secret specs the build endpoint should mount.
	pub(in crate::backends::engine) secrets: Vec<String>,
	/// Every additional build context, `service:` references already
	/// resolved to the image that service builds.
	pub(in crate::backends::engine) contexts: Vec<(String, String)>,
	/// The local additional build contexts, each with the name the build
	/// refers to it by.
	///
	/// The daemon reads a local context from the request body, not from
	/// the query, so each one travels in a part of its own.
	pub(in crate::backends::engine) additional: Vec<(String, PathBuf)>,
}

/// Decide the build request body and the Dockerfile name.
///
/// Remote (`git://`/`https://`/`git@`) contexts are cloned server-side
/// by Podman via the `remote` query parameter, so there is no local
/// directory to tar. Tar-only features (inline Dockerfile, in-tar
/// build secrets) do not apply and are warned about. Local contexts
/// pre-validate the directory exists so a missing context surfaces
/// here, with the resolved path, rather than as a bare `io error`
/// from the tar walk; resolve `build.secrets` to in-tar files so the
/// libpod endpoint sees the form it expects. The local additional
/// contexts are resolved here too: they are the client's to read, and
/// each one travels in a part of the request body.
pub(in crate::backends::engine) fn plan_build(
	engine: &Engine,
	service_name: &str,
	_service: &Service,
	file: &ComposeFile,
	build: &BuildConfig,
	context_str: &str,
	contexts: &[(String, String)],
) -> Result<BuildPlan> {
	let additional = local_additional_contexts(engine, contexts)?;
	if is_remote_context(context_str) {
		crate::errors::redact::remember_url(context_str);
		tracing::info!(
			"building from remote context {}",
			crate::errors::redact::redact_url(context_str)
		);
		if build.dockerfile_inline().is_some() {
			tracing::warn!("build.dockerfile_inline is ignored for a remote build context");
		}
		if !build.secrets().is_empty() {
			tracing::warn!("build.secrets are ignored for a remote build context");
		}
		let remote =
			fold_dockerfile_folder(context_str, build.dockerfile().unwrap_or("Dockerfile"));
		if let Some(folder) = &remote.moved_folder {
			tracing::warn!(
				"the daemon finds the Dockerfile of a Git context by its file name only, so the build context is the '{folder}' folder of the repository"
			);
		}
		return Ok(BuildPlan {
			body: BodyPlan::Empty,
			remote: Some(remote.context),
			dockerfile: remote.dockerfile,
			secrets: Vec::new(),
			additional,
			contexts: contexts.to_vec(),
		});
	}
	let context_path: PathBuf = engine.base_dir.join(context_str);
	if let Err(e) = std::fs::metadata(&context_path) {
		return Err(ComposeError::BuildContext {
			service: service_name.to_string(),
			path: context_path.display().to_string(),
			source: e,
		});
	}
	tracing::info!("building from {}", context_path.display());

	let (secret_files, secrets) = engine.resolve_build_secrets(build, file)?;

	// The context tar is streamed to the socket (see the POST below),
	// never buffered, so a multi-gigabyte context doesn't inflate RSS.
	// Decide the source and the dockerfile name here; the blocking tar
	// walk happens while the request body is being sent.
	let (source, dockerfile) = match build.dockerfile_inline() {
		Some(inline) => (
			ContextSource::Inline(inline.to_string()),
			INLINE_DOCKERFILE_NAME.to_string(),
		),
		None => {
			let df = match build.dockerfile() {
				Some(name) => name.to_string(),
				None if !context_path.join("Dockerfile").is_file()
					&& context_path.join("Containerfile").is_file() =>
				{
					"Containerfile".to_string()
				}
				None => "Dockerfile".to_string(),
			};
			// On Windows the name is read as a Windows path: backslash separators, `.` and
			// `..` folded, an absolute name read from the context when it lies inside.
			let windows_name = match PathStyle::host() {
				PathStyle::Windows => Some(dockerfile_name_in_context(
					&context_path.to_string_lossy(),
					&df,
				)),
				PathStyle::Posix => None,
			};
			let (df, leaves) = match windows_name {
				Some(Some(inside)) => (inside, false),
				Some(None) => (df, true),
				None => {
					let leaves = dockerfile_leaves_context(&context_path, &df);
					(df, leaves)
				}
			};
			if leaves {
				// A Dockerfile outside the context never reaches the daemon
				// on its own: the `dockerfile` parameter is resolved against
				// the extracted context, where a path that leaves it is not
				// there. Compose allows it (its illustrative example uses
				// `dockerfile: ../backend.Dockerfile` with `context:
				// backend`), so the file is read here and shipped inside the
				// tar under a name the build reserves.
				let path = context_path.join(&df);
				let bytes = crate::filesystem::read_capped(&path).map_err(|e| {
					ComposeError::BuildContext {
						service: service_name.to_string(),
						path: path.display().to_string(),
						source: e,
					}
				})?;
				(
					ContextSource::OutsideContext {
						name: OUTSIDE_DOCKERFILE_NAME.to_string(),
						bytes,
					},
					OUTSIDE_DOCKERFILE_NAME.to_string(),
				)
			} else {
				// The name is taken relative to the context, as the tar holds
				// the file, so the daemon finds the Dockerfile under that name.
				let path = context_path.join(&df);
				if !path.is_file() {
					return Err(ComposeError::BuildContext {
						service: service_name.to_string(),
						path: path.display().to_string(),
						source: std::io::Error::new(
							std::io::ErrorKind::NotFound,
							"no such Dockerfile in the build context",
						),
					});
				}
				let df = normalize_dockerfile_name(&context_path, &df);
				(ContextSource::Dockerfile(df.clone()), df)
			}
		}
	};
	Ok(BuildPlan {
		remote: None,
		body: BodyPlan::Stream {
			context: context_path,
			source,
			secrets: secret_files,
		},
		dockerfile,
		secrets,
		additional,
		contexts: contexts.to_vec(),
	})
}

/// The local additional build contexts, resolved against the project
/// directory.
///
/// A context the daemon fetches itself (an image or a URL) is left out: the
/// query carries those. A directory is the client's to read, so it is
/// resolved here and checked to exist, before the build starts.
fn local_additional_contexts(
	engine: &Engine,
	contexts: &[(String, String)],
) -> Result<Vec<(String, PathBuf)>> {
	let mut out = Vec::new();
	for (name, value) in contexts {
		let AdditionalKind::Local(path) = additional_context_kind(&engine.base_dir, value) else {
			continue;
		};
		if let Err(e) = std::fs::metadata(&path) {
			return Err(ComposeError::IoPath {
				path: path.display().to_string(),
				source: e,
			});
		}
		out.push((name.clone(), path));
	}
	Ok(out)
}
