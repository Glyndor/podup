//! Unit tests on the query string the build request sends to libpod.
//!
//! The build query carries no ownership label of podup's own: a container
//! started from the image would inherit it, and podup would read that
//! container as one of its own. These tests pin that contract on the wire
//! shape: `labels=` carries only the user's `build.labels`, and no
//! `layerLabel=` parameter is sent.
//!
//! Each test stands up a fake Podman, runs a single build through it,
//! and inspects the captured request line.

#[cfg(unix)]
mod tests {
	use std::sync::{Arc, Mutex};

	use crate::engine::fake_podman::{self, FakeReply};
	use crate::engine::Engine;

	/// A fake libpod that records every request line and answers `/build`
	/// with a one-line stream that satisfies `build_service`'s success
	/// path, plus `/images/{tag}/tag` for any extra tag the compose file
	/// declares. The returned `TempDir` keeps the build-context directory
	/// alive until the test drops it: cloning the path and discarding the
	/// directory drops the directory.
	///
	/// Each call returns a fresh `Arc<Mutex<Vec<String>>>` for request
	/// capture. The closure pushed into the fake captures the same Arc,
	/// so a test can read only its own request log without races against
	/// any other test in the binary.
	fn start_capture(
		project: &str,
	) -> (
		tempfile::TempDir,
		fake_podman::FakePodman,
		Engine,
		std::path::PathBuf,
		Arc<Mutex<Vec<String>>>,
	) {
		let dir = tempfile::tempdir().expect("tempdir");
		let ctx_path = dir.path().to_path_buf();
		std::fs::write(
			ctx_path.join("Dockerfile"),
			b"FROM alpine:latest\nRUN echo hi\n",
		)
		.expect("Dockerfile");
		let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
		let closure_requests = requests.clone();
		let fake = fake_podman::start_replying(move |method, target| {
			closure_requests
				.lock()
				.unwrap()
				.push(format!("{method} {target}"));
			if method == "POST" && target.contains("/build?") {
				FakeReply::ChunkedEnd(vec![
					"{\"stream\":\"--> sha256:1111111111111111111111111111111111111111111111111111111111111111\\n\"}\n".to_string(),
					"{\"stream\":\"Successfully tagged proj/img:1\\n\"}\n".to_string(),
				])
			} else if method == "POST" && target.contains("/images/") && target.contains("/tag") {
				FakeReply::Body(200, String::new())
			} else {
				FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
			}
		});
		let engine = Engine::with_base_dir(fake.client(), project.into(), ctx_path.clone());
		(dir, fake, engine, ctx_path, requests)
	}

	/// The single `POST /libpod/build` line the captured requests contain.
	/// Other calls may precede it (`/info` or similar); only the build call
	/// is under test here.
	fn build_target(requests: &[String]) -> &str {
		requests
			.iter()
			.find(|r| r.starts_with("POST ") && r.contains("/build?"))
			.expect("a /build request was issued")
			.split_whitespace()
			.nth(1)
			.expect("a request line has at least two tokens")
	}

	/// The `labels=...` JSON value, once percent-decoded. Empty when the
	/// build did not send a `labels=` parameter at all.
	fn labels_json(query: &str) -> String {
		let raw = extract(query, "labels=").expect("labels= is sent");
		percent_decode(raw)
	}

	/// All `layerLabel=...` parameter values in arrival order, each
	/// percent-decoded. Empty when the build sent none.
	fn layer_labels(query: &str) -> Vec<String> {
		let mut out = Vec::new();
		for pair in query.split('&') {
			if let Some(value) = pair.strip_prefix("layerLabel=") {
				out.push(percent_decode(value));
			}
		}
		out
	}

	fn extract<'a>(query: &'a str, key: &str) -> Option<&'a str> {
		for pair in query.split('&') {
			if let Some(value) = pair.strip_prefix(key) {
				return Some(value);
			}
		}
		None
	}

	/// How many whole query parameters equal `key`. A plain substring
	/// search is wrong: `query.1.matches("rm=true")` would also fire on
	/// `forcerm=true`, which is the very distinction this test pins.
	fn exact_param_count(query: &str, key: &str) -> usize {
		query.split('&').filter(|pair| *pair == key).count()
	}

	fn percent_decode(input: &str) -> String {
		let bytes = input.as_bytes();
		let mut out = Vec::with_capacity(bytes.len());
		let mut i = 0;
		while i < bytes.len() {
			match bytes[i] {
				b'%' if i + 2 < bytes.len() => {
					let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
						.expect("percent escape is ASCII hex");
					out.push(u8::from_str_radix(hex, 16).expect("percent escape hex"));
					i += 3;
				}
				b'+' => {
					out.push(b' ');
					i += 1;
				}
				other => {
					out.push(other);
					i += 1;
				}
			}
		}
		String::from_utf8(out).expect("query is UTF-8")
	}

	#[tokio::test]
	async fn build_query_carries_no_podup_label() {
		let (_dir, _fake, engine, _ctx, requests) = start_capture("proj");

		let file = crate::parse_str(
			"services:\n  app:\n    image: proj/img:1\n    build:\n      context: .\n",
		)
		.unwrap();
		engine
			.build_all_with_options(&file, &[], &crate::engine::BuildOptions::default())
			.await
			.expect("a build the fake accepts succeeds");

		let requests = requests.lock().unwrap().clone();
		let target = build_target(&requests);
		let query = target
			.split_once('?')
			.expect("the build target carries a query string");

		// No build.labels were written, so podup adds no labels= either.
		assert!(
			extract(query.1, "labels=").is_none(),
			"a build with no build.labels sent labels=: {}",
			query.1
		);
		// Neither podup key goes out as a layer label on the intermediate images.
		let layers = layer_labels(query.1);
		assert!(
			layers.is_empty(),
			"the build sent layerLabel= parameters: {layers:?}"
		);
	}

	#[tokio::test]
	async fn a_user_build_label_named_podup_project_is_sent_as_written() {
		let (_dir, _fake, engine, _ctx, requests) = start_capture("proj");

		// The compose file supplies a `build.labels: {podup.project: other}`
		// entry as a forgery attempt, plus an unrelated label the user
		// actually wants to keep.
		let file = crate::parse_str(
			"services:\n  app:\n    image: proj/img:1\n    build:\n      context: .\n      labels:\n        podup.project: other\n        user.keep: yes\n",
		)
		.unwrap();
		engine
			.build_all_with_options(&file, &[], &crate::engine::BuildOptions::default())
			.await
			.expect("a build the fake accepts succeeds");

		let requests = requests.lock().unwrap().clone();
		let target = build_target(&requests);
		let query = target.split_once('?').unwrap();

		let labels_value: serde_json::Value =
			serde_json::from_str(&labels_json(query.1)).expect("labels= is JSON");
		let labels_map = labels_value.as_object().expect("labels= JSON is an object");

		// The user's label reaches the image as the user wrote it.
		assert_eq!(
			labels_map.get("podup.project").and_then(|v| v.as_str()),
			Some("other"),
			"a user `podup.project` label must be sent as written: {labels_map:?}"
		);
		// podup adds no label of its own, so the service name is absent.
		assert!(
			!labels_map.contains_key("podup.service"),
			"podup stamped podup.service on the image: {labels_map:?}"
		);

		// The unrelated user label is still carried through.
		assert_eq!(
			labels_map.get("user.keep").and_then(|v| v.as_str()),
			Some("yes"),
			"unrelated user labels must still arrive: {labels_map:?}"
		);

		// No layer label goes out, whatever the user's labels are.
		let layers = layer_labels(query.1);
		assert!(
			layers.is_empty(),
			"the build sent layerLabel= parameters: {layers:?}"
		);
	}

	/// `forcerm=true` and `rm=true` must both be present on the build
	/// query, and each must appear exactly once. `rm=true` removes
	/// intermediate containers only after a successful build;
	/// `forcerm=true` removes them after a failure too. Without
	/// `forcerm`, Podman keeps a buildah working container for
	/// a failed build (measured on 6.2.0, 2026-11-22: 1 of 1 leaked
	/// without, 0 of 1 with). The exact-once count pins the wire shape so a
	/// future change cannot accidentally send the parameter twice and
	/// have Podman reject the request.
	#[tokio::test]
	async fn build_query_carries_rm_and_forcerm() {
		let (_dir, _fake, engine, _ctx, requests) = start_capture("proj");

		let file = crate::parse_str(
			"services:\n  app:\n    image: proj/img:1\n    build:\n      context: .\n",
		)
		.unwrap();
		engine
			.build_all_with_options(&file, &[], &crate::engine::BuildOptions::default())
			.await
			.expect("a build the fake accepts succeeds");

		let requests = requests.lock().unwrap().clone();
		let target = build_target(&requests);
		let query = target
			.split_once('?')
			.expect("the build target carries a query string");

		let rm_count = exact_param_count(query.1, "rm=true");
		assert_eq!(
			rm_count, 1,
			"the build query must carry `rm=true` exactly once, found {rm_count}: {query:?}"
		);
		let forcerm_count = exact_param_count(query.1, "forcerm=true");
		assert_eq!(
			forcerm_count, 1,
			"the build query must carry `forcerm=true` exactly once, found {forcerm_count}: {query:?}"
		);
	}

	/// `layers=true` must be present on the build query. The Docker
	/// compat handler used to default `layers` to true; the libpod
	/// handler defaults it to false. podup's user-facing behaviour
	/// is "the second build of the same Containerfile reuses the
	/// cache", which requires `layers=true`. Sent once, not twice
	/// (Podman rejects a duplicate param).
	#[tokio::test]
	async fn build_query_carries_layers_true() {
		let (_dir, _fake, engine, _ctx, requests) = start_capture("proj");

		let file = crate::parse_str(
			"services:\n  app:\n    image: proj/img:1\n    build:\n      context: .\n",
		)
		.unwrap();
		engine
			.build_all_with_options(&file, &[], &crate::engine::BuildOptions::default())
			.await
			.expect("a build the fake accepts succeeds");

		let requests = requests.lock().unwrap().clone();
		let target = build_target(&requests);
		let query = target
			.split_once('?')
			.expect("the build target carries a query string");

		let layers_count = exact_param_count(query.1, "layers=true");
		assert_eq!(
			layers_count, 1,
			"the build query must carry `layers=true` exactly once, found {layers_count}: {query:?}"
		);
	}

	/// `outputformat=application/vnd.docker.distribution.manifest.v2+json`
	/// must be present on the build query. The libpod handler defaults
	/// the manifest format to OCI, which does not reuse the layer cache
	/// on a subsequent build of the same Containerfile and drops
	/// `HEALTHCHECK` from the image config. Measured on 2026-11-22
	/// against Podman 6.2.0 by building the same Containerfile twice
	/// through `/v6.2.0/libpod/build`: `layers=true` alone prints zero
	/// `Using cache` lines on the second build; the same query with
	/// `outputformat=application/vnd.docker.distribution.manifest.v2+json`
	/// appended prints one for its one `RUN`. Sent once, not twice (Podman rejects a
	/// duplicate param).
	#[tokio::test]
	async fn build_query_carries_docker_distribution_outputformat() {
		let (_dir, _fake, engine, _ctx, requests) = start_capture("proj");

		let file = crate::parse_str(
			"services:\n  app:\n    image: proj/img:1\n    build:\n      context: .\n",
		)
		.unwrap();
		engine
			.build_all_with_options(&file, &[], &crate::engine::BuildOptions::default())
			.await
			.expect("a build the fake accepts succeeds");

		let requests = requests.lock().unwrap().clone();
		let target = build_target(&requests);
		let query = target
			.split_once('?')
			.expect("the build target carries a query string");

		// The exact-once count pins the wire shape so a future change
		// cannot accidentally send the parameter twice and have Podman
		// reject the request.
		let outputformat_count = exact_param_count(
			query.1,
			"outputformat=application%2Fvnd.docker.distribution.manifest.v2%2Bjson",
		);
		assert_eq!(
			outputformat_count, 1,
			"the build query must carry the docker-distribution outputformat exactly once, \
			 found {outputformat_count}: {query:?}"
		);
	}
}

#[cfg(not(unix))]
mod tests {}
