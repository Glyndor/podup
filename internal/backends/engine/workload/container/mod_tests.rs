/// The `x-podman-autoupdate` extension reaches the container spec as
/// `io.containers.autoupdate=<value>` so `podman auto-update` can see the
/// container (#1656).
#[cfg(unix)]
#[tokio::test]
async fn x_podman_autoupdate_puts_the_label_on_the_container_spec() {
	use crate::engine::Engine;
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else if method == "POST" && target.contains("/images/pull") {
			(200, String::new())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, "{}".to_string())
		} else if method == "POST" && target.contains("/start") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let client = fake.client();
	let e = Engine::with_base_dir(client, "proj".into(), std::env::temp_dir());
	let file =
		crate::parse_str("services:\n  web:\n    image: img\n    x-podman-autoupdate: registry\n")
			.unwrap();
	e.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await
		.expect("a healthy up must succeed");

	let reqs = fake.requests.lock().unwrap();
	let bodies = fake.bodies.lock().unwrap();
	let create_body = reqs
		.iter()
		.zip(bodies.iter())
		.find(|(r, _)| r.contains("/containers/create"))
		.map(|(_, b)| b)
		.expect("POST /containers/create must appear with a body");
	let create_body = std::str::from_utf8(create_body).expect("body is utf-8");
	assert!(
		create_body.contains("\"io.containers.autoupdate\":\"registry\""),
		"the autoupdate label must appear on the spec: {create_body}"
	);
}

/// A bogus `x-podman-autoupdate` value is rejected at create time, the same
/// way `x-podman-on-failure` is, the operator wrote `always`, not `registry`
/// or `local`, and `podman auto-update` would never have honoured it.
#[cfg(unix)]
#[tokio::test]
async fn x_podman_autoupdate_rejects_a_bogus_value_at_create_time() {
	use crate::engine::Engine;
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else if method == "POST" && target.contains("/images/pull") {
			(200, String::new())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, "{}".to_string())
		} else if method == "POST" && target.contains("/start") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let client = fake.client();
	let e = Engine::with_base_dir(client, "proj".into(), std::env::temp_dir());
	let file =
		crate::parse_str("services:\n  web:\n    image: img\n    x-podman-autoupdate: always\n")
			.unwrap();
	let err = e
		.up_with_options(&file, false, &[], &[], false, false, false, false)
		.await
		.expect_err("a bogus autoupdate value must be rejected at create time");
	let msg = err.to_string();
	assert!(
		msg.contains("always") && msg.contains("registry") && msg.contains("local"),
		"the rejection must name the offending value and the two allowed spellings: {msg}"
	);
}

/// The daemon of a replacement: `proj-web-1` is a container of this project, the
/// create answers with `create`, and the stop, start, rename and removal succeed.
#[cfg(unix)]
fn replacement_daemon(create: (u16, &'static str)) -> crate::engine::fake_podman::FakePodman {
	crate::engine::fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			(
				200,
				r#"{"Mounts":[],"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string(),
			)
		} else if method == "POST" && target.contains("/containers/create") {
			(create.0, create.1.to_string())
		} else if method == "DELETE"
			|| target.contains("/stop")
			|| target.contains("/start")
			|| target.contains("/rename")
		{
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// The position of the first request that contains `needle`, in arrival order.
#[cfg(unix)]
pub(super) fn request_position(requests: &[String], needle: &str) -> usize {
	requests
		.iter()
		.position(|r| r.contains(needle))
		.unwrap_or_else(|| panic!("no request contains {needle:?}: {requests:?}"))
}

/// A replacement is created under the staging name, so a create the engine
/// refuses leaves the container it replaces where it was: nothing is deleted
/// before the new container exists.
#[cfg(unix)]
#[tokio::test]
async fn a_failed_replacement_create_leaves_the_old_container_in_place() {
	use crate::engine::Engine;
	let fake = replacement_daemon((500, r#"{"message":"create refused"}"#));
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	e.create_and_start(
		"proj-web-1",
		"web",
		&file.services["web"],
		&file,
		true,
		&std::collections::BTreeMap::new(),
	)
	.await
	.expect_err("a refused create must fail the replacement");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.starts_with("DELETE ")),
		"the old container must not be removed before its replacement exists: {requests:?}"
	);
}

/// The order of a replacement: the replacement is created under the staging
/// name, the old container is stopped with the grace period of the service and
/// removed, the replacement takes the name, and only then is it started.
#[cfg(unix)]
#[tokio::test]
async fn a_replacement_takes_the_name_after_the_old_container_is_removed() {
	use crate::engine::Engine;
	let fake = replacement_daemon((200, r#"{"Id":"new1","Warnings":[]}"#));
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	e.create_and_start(
		"proj-web-1",
		"web",
		&file.services["web"],
		&file,
		true,
		&std::collections::BTreeMap::new(),
	)
	.await
	.expect("a replacement must succeed against the fake socket");
	let requests = fake.requests.lock().unwrap().clone();
	let bodies = fake.bodies.lock().unwrap().clone();
	let create = request_position(&requests, "/containers/create");
	let body: serde_json::Value =
		serde_json::from_slice(&bodies[create]).expect("the create carries a JSON body");
	assert_eq!(
		body["name"], "proj-web-1-podup-new",
		"the replacement must be created under the staging name"
	);
	let stop = request_position(&requests, "/containers/proj-web-1/stop?timeout=10");
	let remove = request_position(&requests, "DELETE ");
	let rename = request_position(
		&requests,
		"/containers/proj-web-1-podup-new/rename?name=proj-web-1",
	);
	let start = request_position(&requests, "/containers/proj-web-1/start");
	assert!(
		create < stop && stop < remove && remove < rename && rename < start,
		"the order must be create, stop, remove, rename, start: {requests:?}"
	);
}

/// The grace period `up -t` asks for is the one the old container is stopped with,
/// since the forced removal that follows sends no timeout of its own.
#[cfg(unix)]
#[tokio::test]
async fn an_up_timeout_is_the_grace_the_replaced_container_is_stopped_with() {
	use crate::engine::Engine;
	let fake = replacement_daemon((200, r#"{"Id":"new1","Warnings":[]}"#));
	let mut e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	e.stop_timeout = Some(120);
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	e.create_and_start(
		"proj-web-1",
		"web",
		&file.services["web"],
		&file,
		true,
		&std::collections::BTreeMap::new(),
	)
	.await
	.expect("a replacement must succeed against the fake socket");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests
			.iter()
			.any(|r| r.contains("/containers/proj-web-1/stop?timeout=120")),
		"the old container must be stopped with the -t grace: {requests:?}"
	);
	assert!(
		!requests.iter().any(|r| r.contains("timeout=10")),
		"the service's own grace must not be used under -t: {requests:?}"
	);
}

/// The control: a container created under a name nothing holds is created under
/// that name, with no stop, removal or rename.
#[cfg(unix)]
#[tokio::test]
async fn a_new_container_is_created_under_its_own_name() {
	use crate::engine::Engine;
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"new1","Warnings":[]}"#.to_string())
		} else if method == "POST" && target.contains("/start") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	e.create_and_start(
		"proj-web-1",
		"web",
		&file.services["web"],
		&file,
		true,
		&std::collections::BTreeMap::new(),
	)
	.await
	.expect("a new container must be created");
	let requests = fake.requests.lock().unwrap().clone();
	let bodies = fake.bodies.lock().unwrap().clone();
	let body: serde_json::Value =
		serde_json::from_slice(&bodies[request_position(&requests, "/containers/create")])
			.expect("the create carries a JSON body");
	assert_eq!(body["name"], "proj-web-1");
	assert!(
		!requests
			.iter()
			.any(|r| r.contains("/stop") || r.starts_with("DELETE ") || r.contains("/rename")),
		"a container that replaces nothing is not stopped, removed or renamed: {requests:?}"
	);
}

/// A removal the daemon refuses leaves the old container where it was: the stopped
/// container is started again, the refused removal is what `up` returns, and the
/// name is not handed to the replacement.
#[cfg(unix)]
#[tokio::test]
async fn a_refused_removal_starts_the_old_container_again() {
	use crate::engine::Engine;
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			(
				200,
				r#"{"Mounts":[],"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string(),
			)
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"new1","Warnings":[]}"#.to_string())
		} else if method == "DELETE" {
			(500, r#"{"message":"delete refused"}"#.to_string())
		} else if method == "POST" && (target.contains("/stop") || target.contains("/start")) {
			(204, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	let err = e
		.create_and_start(
			"proj-web-1",
			"web",
			&file.services["web"],
			&file,
			true,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect_err("a refused removal must fail the replacement");
	assert!(
		matches!(err, crate::error::ComposeError::Podman(_)),
		"the refused removal is the error reported: {err}"
	);
	let requests = fake.requests.lock().unwrap().clone();
	let stop = request_position(&requests, "/containers/proj-web-1/stop");
	let remove = request_position(&requests, "DELETE ");
	let start = request_position(&requests, "/containers/proj-web-1/start");
	assert!(
		stop < remove && remove < start,
		"the old container is stopped, the removal refused, then started again: {requests:?}"
	);
	assert!(
		!requests.iter().any(|r| r.contains("/rename")),
		"the name stays with the old container: {requests:?}"
	);
}

/// The staged replacement is gone when it is renamed, because another run removed
/// it. The name is read again after the failed rename, and the error tells the
/// operator to run `up` again.
#[cfg(unix)]
#[tokio::test]
async fn a_replacement_gone_at_its_rename_is_reported_after_the_name_is_read_again() {
	use crate::engine::Engine;
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			(
				200,
				r#"{"Mounts":[],"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string(),
			)
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"new1","Warnings":[]}"#.to_string())
		} else if method == "POST" && target.contains("/rename") {
			(404, r#"{"message":"no such container"}"#.to_string())
		} else if method == "DELETE" || target.contains("/stop") || target.contains("/start") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	let err = e
		.create_and_start(
			"proj-web-1",
			"web",
			&file.services["web"],
			&file,
			true,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect_err("a replacement gone at its rename must fail");
	let message = err.to_string();
	assert!(
		message.contains("proj-web-1 was replaced by another run")
			&& message.contains("run up again"),
		"the error must say the run has to be repeated: {message}"
	);
	let requests = fake.requests.lock().unwrap().clone();
	let rename = request_position(&requests, "/rename");
	assert!(
		requests
			.iter()
			.skip(rename)
			.any(|r| r.starts_with("GET ") && r.contains("/containers/proj-web-1/json")),
		"the name is read again after the rename failed: {requests:?}"
	);
}

/// A stop of the replaced container that the daemon refuses is not fatal: the
/// container is removed anyway and the replacement takes its name and starts.
#[cfg(unix)]
#[tokio::test]
async fn a_refused_stop_of_the_replaced_container_does_not_stop_the_replacement() {
	use crate::engine::Engine;
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			(
				200,
				r#"{"Mounts":[],"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string(),
			)
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
		} else if method == "POST" && target.contains("/stop") {
			(500, r#"{"message":"stop refused"}"#.to_string())
		} else if method == "DELETE" || target.contains("/start") || target.contains("/rename") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	e.create_and_start(
		"proj-web-1",
		"web",
		&file.services["web"],
		&file,
		true,
		&std::collections::BTreeMap::new(),
	)
	.await
	.expect("the replacement is created, the name is handed over and it starts");
	let requests = fake.requests.lock().unwrap().clone();
	let remove = request_position(&requests, "DELETE ");
	let rename = request_position(&requests, "/rename?");
	assert!(remove < rename, "{requests:?}");
}

/// A staged container of this project left beside the container it replaces is
/// removed before the replacement is created, and the replaced container is not
/// removed before that create.
#[cfg(unix)]
#[tokio::test]
async fn a_leftover_staged_container_is_removed_before_the_replacement_is_created() {
	use crate::engine::Engine;
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET"
			&& (target.contains("/containers/proj-web-1/json")
				|| target.contains("/containers/proj-web-1-podup-new/json"))
		{
			(
				200,
				r#"{"Mounts":[],"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string(),
			)
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
		} else if method == "DELETE" || target.contains("/stop") || target.contains("/rename") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	e.create_and_start(
		"proj-web-1",
		"web",
		&file.services["web"],
		&file,
		false,
		&std::collections::BTreeMap::new(),
	)
	.await
	.expect("the replacement is created");
	let requests = fake.requests.lock().unwrap().clone();
	let create = request_position(&requests, "/containers/create");
	let leftover = request_position(&requests, "DELETE ");
	assert!(leftover < create, "{requests:?}");
	assert!(
		requests[leftover].contains("/containers/proj-web-1-podup-new"),
		"{requests:?}"
	);
	assert!(
		!requests[..create]
			.iter()
			.any(|r| r.starts_with("DELETE ") && r.contains("/containers/proj-web-1?")),
		"{requests:?}"
	);
}

/// A one-off whose create the daemon refuses gives back the port its range
/// claimed, so the replica of the same run takes the first port of the range.
#[cfg(unix)]
#[tokio::test]
async fn a_refused_one_off_create_gives_back_the_port_it_claimed() {
	use crate::backends::engine::workload::container::host::published_ports::tests::{
		is_bound, on_free_port, refused_pick, Attempt,
	};
	use crate::engine::Engine;
	on_free_port(|first| async move {
		let creates = std::sync::atomic::AtomicUsize::new(0);
		let fake = crate::engine::fake_podman::start(move |method, target| {
			if method == "GET" && target.contains("/json") {
				(404, r#"{"message":"not found"}"#.to_string())
			} else if method == "POST" && target.contains("/containers/create") {
				if creates.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
					(500, r#"{"message":"create refused"}"#.to_string())
				} else {
					(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
				}
			} else {
				(200, String::new())
			}
		});
		let e = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
		let file = crate::parse_str(&format!(
			"services:\n  web:\n    image: img\n    ports:\n      - \"127.0.0.1:{first}-{}:80\"\n",
			first + 2
		))
		.unwrap();
		let web = file.services["web"].clone();
		let env = std::collections::BTreeMap::new();
		if e.create_container("proj-run-1", "web", &web, &file, &env, true)
			.await
			.is_ok()
		{
			return Attempt::Wrong("the one-off create was not refused".to_string());
		}
		let range = first..=first + 2;
		let eligible = [first, first + 1, first + 2];
		if let Err(error) = e
			.create_and_start("proj-web-1", "web", &web, &file, false, &env)
			.await
		{
			return refused_pick(error, range, &eligible, 1).await;
		}
		let bodies = fake.bodies.lock().unwrap().clone();
		let body = bodies
			.iter()
			.rev()
			.find(|b| !b.is_empty())
			.expect("the replica's create carries a body");
		let body: serde_json::Value = serde_json::from_slice(body).expect("the body must be JSON");
		if body["portmappings"][0]["host_port"] == u64::from(first) {
			return Attempt::Held;
		}
		if is_bound(first).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("{body}"))
	})
	.await;
}
