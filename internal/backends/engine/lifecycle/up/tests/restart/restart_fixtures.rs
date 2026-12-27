//! Helpers shared by the `up` restart tests: a recording fake host, the
//! listing of its containers, and the first `up` that records the config hashes
//! the later tests compare against. Used by `up_restart_dependents` (the cascade
//! through `up`) and `up_restart_outcomes` (the outcome of `up_one_service`).

use crate::compose::types::ComposeFile;
use crate::engine::fake_podman::{self, FakePodman};
use crate::engine::Engine;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub(super) const CURRENT: &str = "1111111111111111111111111111111111111111111111111111111111111111";
pub(super) const STALE: &str = "stale";
pub(super) const COMPOSE: &str = "services:\n  fpm:\n    image: alpine:latest\n    pull_policy: never\n  web:\n    image: alpine:latest\n    pull_policy: never\n    scale: 2\n    depends_on:\n      fpm:\n        condition: service_started\n        restart: true\n";

pub(super) type Listing = Arc<Mutex<String>>;

/// A host that reports `listing` as the project's containers, the image as
/// present, and accepts every other write.
pub(super) fn host(listing: Listing) -> FakePodman {
	host_with(listing, false)
}

/// [`host`], optionally refusing every create, so the error of one replica can
/// be provoked without refusing the setup `up`.
pub(super) fn host_with(listing: Listing, refuse_creates: bool) -> FakePodman {
	fake_podman::start(move |method, target| {
		if let Some((status, body)) = listed_inspect(&listing, method, target) {
			return (status, body);
		}
		if method == "GET" && target.contains("/containers/json") {
			return (200, listing.lock().unwrap().clone());
		}
		if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			return (200, format!(r#"{{"Id":"{CURRENT}"}}"#));
		}
		match method {
			"POST" if refuse_creates && target.contains("/containers/create") => {
				(500, r#"{"message":"create refused"}"#.to_string())
			}
			"POST" => (200, "{}".to_string()),
			"DELETE" => {
				drop_deleted(&listing, target);
				(200, String::new())
			}
			_ => (404, r#"{"message":"not found"}"#.to_string()),
		}
	})
}

/// One container as the engine lists it. `hash` is the config hash label.
pub(super) fn entry(
	name: &str,
	service: &str,
	hash: &str,
	state: &str,
	oneoff: bool,
) -> serde_json::Value {
	serde_json::json!({
		"Id": format!("id-{name}"),
		"Names": [format!("/{name}")],
		"ImageID": CURRENT,
		"State": state,
		"Labels": {
			"podup.project": "proj",
			"podup.service": service,
			"podup.config-hash": hash,
			"podup.oneoff": if oneoff { "true" } else { "false" },
		},
	})
}

pub(super) fn set(listing: &Listing, entries: Vec<serde_json::Value>) {
	*listing.lock().unwrap() = serde_json::Value::Array(entries).to_string();
}

/// The config hash each container was created with on a first `up` over an
/// empty listing, read off the create payloads.
pub(super) fn created_hashes(fake: &FakePodman) -> HashMap<String, String> {
	let requests = fake.requests.lock().unwrap();
	let bodies = fake.bodies.lock().unwrap();
	requests
		.iter()
		.enumerate()
		.filter(|(_, r)| r.contains("/containers/create"))
		.map(|(i, _)| {
			let body: serde_json::Value =
				serde_json::from_slice(&bodies[i]).expect("the create payload is JSON");
			(
				body["name"].as_str().expect("named create").to_string(),
				body["labels"]["podup.config-hash"]
					.as_str()
					.expect("hash label")
					.to_string(),
			)
		})
		.collect()
}

/// The non-read requests the fake answered.
pub(super) fn writes(fake: &FakePodman) -> Vec<String> {
	fake.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| !r.starts_with("GET") && !r.starts_with("HEAD"))
		.cloned()
		.collect()
}

/// The restart requests the fake answered, for one container.
pub(super) fn restarts_of(fake: &FakePodman, container: &str) -> Vec<String> {
	writes(fake)
		.into_iter()
		.filter(|r| r.contains(&format!("/containers/{container}/restart")))
		.collect()
}

/// A first `up` over an empty host, returning the hashes it recorded.
pub(super) async fn first_up(
	file: &ComposeFile,
	base: &std::path::Path,
) -> HashMap<String, String> {
	let listing = Listing::new(Mutex::new("[]".to_string()));
	let fake = host(listing);
	Engine::with_base_dir(fake.client(), "proj".into(), base.to_path_buf())
		.up_with_options(file, false, &[], &[], false, false, false, false)
		.await
		.expect("the first up must succeed");
	created_hashes(&fake)
}

pub(super) fn compose() -> ComposeFile {
	crate::parse_str(COMPOSE).expect("the compose file parses")
}

/// fpm is replaced (stale hash); web-1 and web-2 carry the hashes the file
/// gives them, unless `web_1` or `web_2` overrides it.
pub(super) fn fpm_replaced_web(
	hashes: &HashMap<String, String>,
	web_1: Option<&str>,
	web_2: Option<&str>,
) -> Vec<serde_json::Value> {
	let h1 = web_1.map_or_else(|| hashes["proj-web-1"].clone(), str::to_string);
	let h2 = web_2.map_or_else(|| hashes["proj-web-2"].clone(), str::to_string);
	vec![
		entry("proj-fpm-1", "fpm", STALE, "running", false),
		entry("proj-web-1", "web", &h1, "running", false),
		entry("proj-web-2", "web", &h2, "running", false),
	]
}

/// A host like [`host`] that refuses every restart of `container` with a 500.
pub(super) fn host_refusing_restart_of(listing: Listing, container: &'static str) -> FakePodman {
	fake_podman::start(move |method, target| {
		if let Some((status, body)) = listed_inspect(&listing, method, target) {
			return (status, body);
		}
		if method == "GET" && target.contains("/containers/json") {
			return (200, listing.lock().unwrap().clone());
		}
		if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			return (200, format!(r#"{{"Id":"{CURRENT}"}}"#));
		}
		if method == "POST" && target.contains(&format!("/containers/{container}/restart")) {
			return (500, r#"{"message":"restart refused"}"#.to_string());
		}
		match method {
			"POST" => (200, "{}".to_string()),
			"DELETE" => {
				drop_deleted(&listing, target);
				(200, String::new())
			}
			_ => (404, r#"{"message":"not found"}"#.to_string()),
		}
	})
}

/// Drops the container a successful DELETE names from the listing, as the daemon
/// does: a replaced container is gone from the next listing.
pub(super) fn drop_deleted(listing: &Listing, target: &str) {
	let Some(rest) = target.split("/containers/").nth(1) else {
		return;
	};
	let name = rest.split(['?', '/']).next().unwrap_or("");
	let mut listed: Vec<serde_json::Value> =
		serde_json::from_str(&listing.lock().unwrap()).unwrap_or_default();
	listed.retain(|entry| {
		!entry["Names"]
			.as_array()
			.is_some_and(|names| names.iter().any(|n| n == &format!("/{name}")))
	});
	*listing.lock().unwrap() = serde_json::Value::Array(listed).to_string();
}

/// Whether the listing holds the container the request `target` names: an inspect
/// of a name nothing holds answers 404, as the daemon does, so no removal is tried.
pub(super) fn holds_target(listing: &str, target: &str) -> bool {
	let Some(rest) = target.split("/containers/").nth(1) else {
		return false;
	};
	let name = rest.split(['?', '/']).next().unwrap_or("");
	let listed: Vec<serde_json::Value> = serde_json::from_str(listing).unwrap_or_default();
	listed.iter().any(|entry| {
		entry["Names"]
			.as_array()
			.is_some_and(|names| names.iter().any(|n| n == &format!("/{name}")))
	})
}

/// The inspect of a container the listing holds: it answers with the project label,
/// as the daemon does, so the engine treats it as this project's to remove.
pub(super) fn listed_inspect(
	listing: &Listing,
	method: &str,
	target: &str,
) -> Option<(u16, String)> {
	if method != "GET" || !target.ends_with("/json") || target.contains("/containers/json") {
		return None;
	}
	holds_target(&listing.lock().unwrap(), target).then(|| {
		(
			200,
			r#"{"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string(),
		)
	})
}

/// Whether a listed container carries the name `name`.
pub(super) fn listed_as(entry: &serde_json::Value, name: &str) -> bool {
	entry["Names"]
		.as_array()
		.is_some_and(|names| names.iter().any(|n| n == &format!("/{name}")))
}

/// The listing change a rename makes: `POST /containers/{from}/rename?name={to}`
/// gives the listed container `from` the name `to`, as a replacement does when it
/// takes the name of the container it replaced. Any other request changes nothing.
pub(super) fn apply_rename(listed: &mut [serde_json::Value], method: &str, target: &str) {
	if method != "POST" || !target.contains("/rename?name=") {
		return;
	}
	let from = target
		.split("/containers/")
		.nth(1)
		.and_then(|rest| rest.split('/').next())
		.unwrap_or_default();
	let to = target.split("name=").nth(1).unwrap_or_default();
	for entry in listed.iter_mut() {
		if listed_as(entry, from) {
			entry["Names"] = serde_json::json!([format!("/{to}")]);
		}
	}
}

/// What a rejected request is answered with.
pub(super) enum Reply {
	/// A status and a body, verbatim.
	Status(u16, &'static str),
	/// No answer at all: the connection closes once the request is read.
	Silent,
	/// The change is applied and the answer is never sent: the connection stays
	/// open until the client drops it.
	Held,
}

/// A request the daemon refuses or answers oddly: its method, a text its target
/// contains, and a text its body contains (empty matches any body). `applied` says
/// whether the daemon still makes the change the request asks for before it
/// answers: a removal that takes effect, or a container created under the name.
pub(super) struct Rejection {
	pub(super) method: &'static str,
	pub(super) target: &'static str,
	pub(super) body_needle: &'static str,
	pub(super) reply: Reply,
	pub(super) applied: bool,
}

impl Rejection {
	pub(super) fn new(
		method: &'static str,
		target: &'static str,
		body_needle: &'static str,
		reply: Reply,
		applied: bool,
	) -> Self {
		Self {
			method,
			target,
			body_needle,
			reply,
			applied,
		}
	}
}
