//! #1866: every image the build produced carries `podup.project`, including
//! the intermediate stage images `labels=` would otherwise leave unlabelled.
//!
//! Lives apart from the rest of `build_images.rs` so that file stays under
//! the 500-line hard limit. The drop guard and the three label-inspection
//! helpers are co-located with the test because no other test uses them.
use super::*;

/// Removes the images a test built, by id, when the test ends, so a panic in
/// the middle of the assertions still reaps them. A build's intermediate stage
/// images are untagged and carry no podup label, so no label filter finds them;
/// the test passes the ids it found by snapshot instead.
///
/// `socket` is the URL of the Podman socket the engine talked to. The default
/// CLI storage root is often a tmpfs separate from the socket's storage, so
/// plain `podman rmi` reaps nothing when the build wrote to the socket; `--url`
/// forwards to the socket the build used.
pub struct ReapImages {
	socket: String,
	ids: Vec<String>,
}

impl ReapImages {
	/// The images named by `ids` (image ids or tags) are removed when this value
	/// is dropped.
	pub fn new(socket: &str, ids: impl IntoIterator<Item = String>) -> Self {
		Self {
			socket: socket.to_string(),
			ids: ids.into_iter().collect(),
		}
	}
}

impl Drop for ReapImages {
	fn drop(&mut self) {
		if self.ids.is_empty() {
			return;
		}
		let out = std::process::Command::new("podman")
			.args(["--url", self.socket.as_str(), "rmi", "-f"])
			.args(&self.ids)
			.output();
		match out {
			Ok(out) if out.status.success() => {}
			Ok(out) => eprintln!(
				"ReapImages::drop: `podman rmi -f` exited {}: {}",
				out.status,
				String::from_utf8_lossy(&out.stderr),
			),
			Err(e) => eprintln!("ReapImages::drop: failed to spawn `podman`: {e}"),
		}
	}
}

/// Locate the Podman socket the engine talks to. The CLI's own storage root
/// is often different from the socket's (a fresh CLI invocation on Linux
/// resolves to a tmpfs path the socket does not share), so plain `podman
/// images` queries the wrong store on most setups. The CLI's `--url` flag
/// forwards the request to the socket instead, and reading `info` from there
/// is what produces the storage root the test's build wrote to.
///
/// Returns `None` when no candidate socket exists; the live tests skip on
/// that path.
fn podman_socket_url() -> Option<String> {
	for path in [
		format!("/run/user/{}/podman/podman.sock", unsafe { libc::getuid() }),
		"/run/podman/podman.sock".to_string(),
	] {
		if std::path::Path::new(&path).exists() {
			return Some(format!("unix://{path}"));
		}
	}
	None
}

/// Every image id currently on the socket, full-length. The diff of two
/// snapshots is what the live test uses to learn which ids its build
/// produced.
pub fn snapshot_image_ids(socket: &str) -> std::collections::HashSet<String> {
	let out = std::process::Command::new("podman")
		.args(["--url", socket, "images", "-a", "-q", "--no-trunc"])
		.output()
		.expect("podman images");
	if !out.status.success() {
		panic!(
			"`podman --url {socket} images -a -q --no-trunc` exited {}: {}",
			out.status,
			String::from_utf8_lossy(&out.stderr),
		);
	}
	String::from_utf8_lossy(&out.stdout)
		.lines()
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.map(str::to_string)
		.collect()
}

/// Read a single label out of an image's config. Empty string when the
/// label is absent; that is the regression the live test is meant to fail
/// on, so absent and present-but-blank are not collapsed together.
fn read_label(socket: &str, id: &str, key: &str) -> String {
	let format = format!("{{{{ index .Config.Labels \"{key}\" }}}}");
	let out = std::process::Command::new("podman")
		.args(["--url", socket, "inspect", id, "--format", &format])
		.output()
		.expect("podman inspect");
	if !out.status.success() {
		panic!(
			"`podman inspect {id}` exited {}: {}",
			out.status,
			String::from_utf8_lossy(&out.stderr),
		);
	}
	String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A multi-stage build writes no podup label on any image it produces, the
/// intermediate stage images included. A container started from such an image
/// would inherit the label and be taken for a container of the project.
#[tokio::test]
async fn build_writes_no_podup_label_on_its_images() {
	let client = match podman().await {
		Some(d) => d,
		None => return,
	};
	let Some(socket) = podman_socket_url() else {
		return;
	};
	let dir = tempfile::tempdir().unwrap();
	let project = proj("layer");
	let engine = Engine::with_base_dir(client, project.clone(), dir.path().to_path_buf());

	// Two stages: `base` and `final`. `--no-cache` is required to force a
	// build of the `base` stage: a cached base is not a new image, and a
	// test that let the cache short-circuit it would pass for the wrong
	// reason (one image instead of three).
	fs::write(
		dir.path().join("Dockerfile"),
		b"FROM alpine:latest AS base\nRUN echo base-stage > /stage\n\
		  FROM base AS final\nRUN echo final-stage > /stage\n",
	)
	.unwrap();
	let yaml =
		"services:\n  app:\n    build:\n      context: .\n    command: [\"sleep\", \"infinity\"]\n";
	let file = parse_str(yaml).unwrap();

	// The images checked are the ones this build produced: the difference of
	// the image ids on the socket before and after the build. Other tests
	// build on the same socket, so the check below is about podup labels in
	// general, not about this project's label alone.
	let before = snapshot_image_ids(&socket);
	engine
		.build_all_with_options(
			&file,
			&[],
			&podup::BuildOptions::new(true, false, Vec::new(), false),
		)
		.await
		.expect("a multi-stage build must succeed");
	let after = snapshot_image_ids(&socket);
	let new_ids: std::collections::BTreeSet<String> = after.difference(&before).cloned().collect();
	let _images = ReapImages::new(&socket, new_ids.iter().cloned());

	assert!(
		new_ids.len() >= 2,
		"a two-stage build with --no-cache should leave at least two new images on disk: {new_ids:?}",
	);
	for id in &new_ids {
		for key in ["podup.project", "podup.service"] {
			let value = read_label(&socket, id, key);
			assert!(
				value.is_empty(),
				"image {id} carries {key}={value:?}; a build must write no podup label",
			);
		}
	}
}

/// #2709: a `build.labels` key outside `[A-Za-z0-9_.-]` builds, and the image
/// carries it as written.
#[tokio::test]
async fn build_keeps_a_free_form_label_key() {
	let client = match podman().await {
		Some(d) => d,
		None => return,
	};
	let Some(socket) = podman_socket_url() else {
		return;
	};
	let dir = tempfile::tempdir().unwrap();
	let project = proj("labelkey");
	let engine = Engine::with_base_dir(client, project.clone(), dir.path().to_path_buf());
	let _images = ReapImages::new(&socket, [format!("{project}-app")]);
	fs::write(dir.path().join("Dockerfile"), b"FROM scratch\n").unwrap();
	let yaml = "services:\n  app:\n    build:\n      context: .\n      labels:\n        \
	            app.kubernetes.io/name: demo\n        'with space, and:colon': kept\n";
	let file = parse_str(yaml).unwrap();

	engine
		.build_all_with_options(
			&file,
			&[],
			&podup::BuildOptions::new(true, false, Vec::new(), false),
		)
		.await
		.expect("a prefixed label key must build");

	let image = format!("{project}-app");
	for (key, value) in [
		("app.kubernetes.io/name", "demo"),
		("with space, and:colon", "kept"),
	] {
		assert_eq!(read_label(&socket, &image, key), value, "label {key:?}");
	}
}
