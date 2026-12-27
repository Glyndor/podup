//! The anonymous volumes of the container a recreate replaces.
//!
//! A volume declared without a source (`volumes: [/data]`) and a path the
//! image declares a `VOLUME` directive for both end up as an anonymous
//! volume the runtime names. The replacement container inherits them by
//! destination, so the data they hold survives the recreate.

use crate::engine::Engine;

/// Drive a `create_and_start` against a fake daemon and return the `volumes`
/// array of the spec it POSTed to `/containers/create`.
///
/// `mounts` is what the container being replaced has, as the runtime reports
/// it; `image_volumes` is the set of paths the image declares a `VOLUME`
/// directive for.
#[cfg(unix)]
async fn created_volumes(
	mounts: &str,
	image_volumes: &str,
	compose: &str,
	renew: bool,
) -> Vec<serde_json::Value> {
	use crate::engine::fake_podman;

	// The container being replaced was created by this project, so it carries
	// the project label; a container without it is refused, not replaced.
	let inspect =
		format!(r#"{{"Mounts":{mounts},"Config":{{"Labels":{{"podup.project":"proj"}}}}}}"#);
	let image = format!(r#"{{"Id":"sha256:abc","Config":{{"Volumes":{image_volumes}}}}}"#);
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			(200, inspect.clone())
		} else if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			(200, image.clone())
		} else if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
		} else if (method == "POST"
			&& (target.contains("/start")
				|| target.contains("/rename")
				|| target.contains("/stop")))
			|| (method == "DELETE" && target.contains("/containers/"))
		{
			(200, String::new())
		} else {
			(404, r#"{"message":"unexpected request"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".to_string(), std::env::temp_dir());
	let engine = if renew {
		engine.with_renew_anon_volumes(true)
	} else {
		engine
	};
	let file = crate::parse_str(compose).expect("the compose file must parse");
	let service = file
		.services
		.get("web")
		.expect("the compose file must declare a `web` service")
		.clone();

	engine
		.create_and_start(
			"proj-web-1",
			"web",
			&service,
			&file,
			true,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect("create_and_start must succeed against the fake socket");

	let bodies = fake.bodies.lock().unwrap().clone();
	let body = bodies
		.iter()
		.find(|b| !b.is_empty())
		.expect("the create call must carry a body");
	let body: serde_json::Value = serde_json::from_slice(body).expect("the body must be JSON");
	// The spec omits the whole array when it carries no volume, so an absent
	// `volumes` key means "no volume at all".
	body["volumes"].as_array().cloned().unwrap_or_default()
}

/// The volume a compose `volumes:` entry declares without a source must be
/// the one the previous container had at the same destination.
///
/// Without this the replacement's spec went out with an empty name, the
/// runtime minted a fresh volume, and the data the previous container had
/// written stayed behind in a volume nothing pointed at any more.
#[cfg(unix)]
#[tokio::test]
async fn a_recreate_inherits_the_anonymous_volume_of_the_container_it_replaces() {
	let volumes = created_volumes(
		r#"[{"Type":"volume","Name":"anonvol123","Destination":"/data","RW":true}]"#,
		"{}",
		"services:\n  web:\n    image: img\n    volumes:\n      - /data\n",
		false,
	)
	.await;
	let entry = volumes
		.iter()
		.find(|v| v["Dest"] == "/data")
		.expect("the /data volume must appear under volumes");
	assert_eq!(
		entry["Name"], "anonvol123",
		"the replacement must mount the volume the previous container had: {volumes:?}"
	);
}

/// A path the image declares a `VOLUME` directive for is mounted by the
/// runtime even when the compose file says nothing about it, so the
/// replacement inherits the volume the previous container had there too.
#[cfg(unix)]
#[tokio::test]
async fn a_recreate_inherits_the_volume_the_image_declares() {
	let volumes = created_volumes(
		r#"[{"Type":"volume","Name":"anonimg456","Destination":"/var/lib/data","RW":true}]"#,
		r#"{"/var/lib/data":{}}"#,
		"services:\n  web:\n    image: img\n",
		false,
	)
	.await;
	let entry = volumes
		.iter()
		.find(|v| v["Dest"] == "/var/lib/data")
		.expect("the image volume must appear under volumes");
	assert_eq!(
		entry["Name"], "anonimg456",
		"the replacement must mount the volume the image's VOLUME directive produced: {volumes:?}"
	);
}

/// A mount the compose file dropped is not brought back: the image says
/// nothing about that path, so the previous volume was the compose file's
/// own and the file no longer asks for it.
#[cfg(unix)]
#[tokio::test]
async fn a_dropped_mount_is_not_brought_back() {
	let volumes = created_volumes(
		r#"[{"Type":"volume","Name":"anonvol123","Destination":"/data","RW":true}]"#,
		"{}",
		"services:\n  web:\n    image: img\n",
		false,
	)
	.await;
	assert!(
		!volumes.iter().any(|v| v["Dest"] == "/data"),
		"a mount the compose file dropped must not come back: {volumes:?}"
	);
}

/// `-V/--renew-anon-volumes` asks for fresh volumes, so nothing is
/// inherited: that is the whole point of the flag.
#[cfg(unix)]
#[tokio::test]
async fn renew_anon_volumes_inherits_nothing() {
	let volumes = created_volumes(
		r#"[{"Type":"volume","Name":"anonvol123","Destination":"/data","RW":true}]"#,
		"{}",
		"services:\n  web:\n    image: img\n    volumes:\n      - /data\n",
		true,
	)
	.await;
	let entry = volumes
		.iter()
		.find(|v| v["Dest"] == "/data")
		.expect("the /data volume must appear under volumes");
	assert_eq!(
		entry["Name"], "",
		"`--renew-anon-volumes` must ask for a fresh volume: {volumes:?}"
	);
}

/// A container that does not exist yet has no volume to inherit, and the
/// create must go out with the plain anonymous entry.
#[cfg(unix)]
#[tokio::test]
async fn a_new_container_inherits_nothing() {
	let volumes = created_volumes(
		"[]",
		"{}",
		"services:\n  web:\n    image: img\n    volumes:\n      - /data\n",
		false,
	)
	.await;
	let entry = volumes
		.iter()
		.find(|v| v["Dest"] == "/data")
		.expect("the /data volume must appear under volumes");
	assert_eq!(
		entry["Name"], "",
		"a brand new container must ask for a fresh anonymous volume: {volumes:?}"
	);
}

/// The `DELETE` target a recreate sends for the container it replaces.
#[cfg(unix)]
async fn replaced_container_delete(renew: bool) -> String {
	use crate::engine::fake_podman;

	let inspect = r#"{"Mounts":[],"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string();
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			(200, inspect.clone())
		} else if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			(200, r#"{"Id":"sha256:abc","Config":{}}"#.to_string())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
		} else if method == "GET" && target.contains("/containers/proj-web-1-podup-new/json") {
			(404, r#"{"message":"not found"}"#.to_string())
		} else if (method == "POST"
			&& (target.contains("/start")
				|| target.contains("/rename")
				|| target.contains("/stop")))
			|| (method == "DELETE" && target.contains("/containers/"))
		{
			(200, String::new())
		} else {
			(200, "[]".to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".to_string(), std::env::temp_dir())
		.with_renew_anon_volumes(renew);
	let file = crate::parse_str("services:\n  web:\n    image: img\n")
		.expect("the compose file must parse");
	let service = file.services.get("web").expect("web service").clone();
	engine
		.create_and_start(
			"proj-web-1",
			"web",
			&service,
			&file,
			true,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect("create_and_start must succeed against the fake socket");
	let seen = fake.requests.lock().unwrap().clone();
	seen.into_iter()
		.find(|r| r.contains("DELETE"))
		.expect("a recreate must delete the container it replaces")
}

/// `up -V` has to drop the old container's anonymous volumes. libpod reads
/// `volumes=true` for that: the docker spelling `v=true` is ignored there and
/// the volume stays behind, which measured against a real Podman 6.2.0 (2026-11-22).
#[cfg(unix)]
#[tokio::test]
async fn renew_anon_volumes_asks_libpod_to_remove_the_volumes() {
	let renewed = replaced_container_delete(true).await;
	assert!(renewed.contains("volumes=true"), "{renewed}");
	assert!(!renewed.contains("v=true"), "{renewed}");
}

/// Without `-V` the old container's volumes are inherited, not removed.
#[cfg(unix)]
#[tokio::test]
async fn a_plain_recreate_does_not_ask_for_the_volumes_to_go() {
	let plain = replaced_container_delete(false).await;
	assert!(!plain.contains("volumes="), "{plain}");
	assert!(!plain.contains("v=true"), "{plain}");
}

/// A replacement cut short after its predecessor was removed leaves the
/// volumes on the staged container, and no container holds the name. The next
/// run takes those volumes over instead of starting on fresh ones.
#[cfg(unix)]
#[tokio::test]
async fn a_recreate_inherits_the_volumes_of_a_staged_container_left_by_a_cut_run() {
	use crate::engine::fake_podman;
	let staged = r#"{"Mounts":[{"Type":"volume","Name":"anonstaged789","Destination":"/data","RW":true}],"Config":{"Labels":{"podup.project":"proj"}}}"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1-podup-new/json") {
			(200, staged.to_string())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
		} else if method == "DELETE" && target.contains("/containers/") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".to_string(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n    volumes:\n      - /data\n")
		.expect("the compose file must parse");
	let service = file.services.get("web").expect("web service").clone();
	engine
		.create_and_start(
			"proj-web-1",
			"web",
			&service,
			&file,
			false,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect("create_and_start must succeed against the fake socket");
	let bodies = fake.bodies.lock().unwrap().clone();
	let body = bodies
		.iter()
		.find(|b| !b.is_empty())
		.expect("the create call must carry a body");
	let body: serde_json::Value = serde_json::from_slice(body).expect("the body must be JSON");
	let volumes = body["volumes"].as_array().cloned().unwrap_or_default();
	let entry = volumes
		.iter()
		.find(|v| v["Dest"] == "/data")
		.expect("the /data volume must appear under volumes");
	assert_eq!(
		entry["Name"], "anonstaged789",
		"the replacement must mount the volume the staged container had: {volumes:?}"
	);
}

/// The volume a container being replaced had at `/data`, as its inspect reports it.
#[cfg(unix)]
pub(super) fn mount_named(name: &str) -> crate::libpod::types::container::ContainerMount {
	serde_json::from_str(&format!(
		r#"{{"Type":"volume","Name":"{name}","Destination":"/data","RW":true}}"#
	))
	.expect("a volume mount")
}

/// An engine that talks to `fake`.
#[cfg(unix)]
pub(super) fn engine_answering_not_found(fake: &crate::engine::fake_podman::FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".to_string(), std::env::temp_dir())
}

/// The pending notice names the service, the container, the path and the volume,
/// with how to read its data, and disappears once no volume is pending.
#[cfg(unix)]
#[tokio::test]
async fn the_notice_names_each_pending_volume_and_how_to_read_it() {
	let fake =
		crate::engine::fake_podman::start(|_, _| (404, r#"{"message":"not used"}"#.to_string()));
	let engine = engine_answering_not_found(&fake);
	assert_eq!(engine.pending_volumes_notice(), None);
	engine.pod_handover.lock().unwrap().insert(
		"proj-web-1".to_string(),
		(
			"web".to_string(),
			std::collections::HashMap::from([("/data".to_string(), mount_named("abc"))]),
		),
	);
	let notice = engine
		.pending_volumes_notice()
		.expect("a pending volume is named");
	assert!(
		notice.contains(
			"  web (proj-web-1): /data is in volume abc; `podman volume inspect abc` shows its data"
		),
		"{notice}"
	);
	engine.pod_handover.lock().unwrap().clear();
	assert_eq!(engine.pending_volumes_notice(), None);
}

/// Once a container still holds its volume, its handover is forgotten; the one
/// of a container that is gone stays, so the interrupt notice still names it.
#[cfg(unix)]
#[tokio::test]
async fn a_handover_of_a_container_that_is_gone_is_kept_for_the_notice() {
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			(
				200,
				r#"{"Mounts":[{"Type":"volume","Name":"abc","Destination":"/data","RW":true}]}"#
					.to_string(),
			)
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = engine_answering_not_found(&fake);
	{
		let mut pending = engine.pod_handover.lock().unwrap();
		pending.insert(
			"proj-web-1".to_string(),
			(
				"web".to_string(),
				std::collections::HashMap::from([("/data".to_string(), mount_named("abc"))]),
			),
		);
		pending.insert(
			"proj-db-1".to_string(),
			(
				"db".to_string(),
				std::collections::HashMap::from([("/data".to_string(), mount_named("xyz"))]),
			),
		);
	}
	engine.prune_pod_handover().await;
	let left: Vec<String> = engine
		.pod_handover
		.lock()
		.unwrap()
		.keys()
		.cloned()
		.collect();
	assert_eq!(left, vec!["proj-db-1".to_string()]);
}

/// A volume handed over by a pod replacement is the one the replacement gets,
/// even when the predecessor is no longer there to be inspected.
#[cfg(unix)]
#[tokio::test]
async fn a_handed_over_volume_is_inherited_without_inspecting_the_predecessor() {
	let fake =
		crate::engine::fake_podman::start(|_, _| (404, r#"{"message":"not found"}"#.to_string()));
	let engine = engine_answering_not_found(&fake);
	engine.pod_handover.lock().unwrap().insert(
		"proj-web-1".to_string(),
		(
			"web".to_string(),
			std::collections::HashMap::from([("/data".to_string(), mount_named("abc"))]),
		),
	);
	let mut named = vec![crate::libpod::types::container::NamedVolume {
		name: String::new(),
		dest: "/data".to_string(),
		options: Vec::new(),
		sub_path: None,
	}];
	engine
		.inherit_anonymous_volumes("proj-web-1", "proj-web-1", "img", &mut named, &[])
		.await
		.expect("the handed-over volume is inherited");
	assert_eq!(named[0].name, "abc");
}

/// A fake daemon with a staged container under `proj-web-1-podup-new` carrying
/// the project label `owner`, and no container under `proj-web-1`.
#[cfg(unix)]
fn fake_with_a_staged_container(owner: &str) -> crate::engine::fake_podman::FakePodman {
	use crate::engine::fake_podman;
	let staged = format!(
		r#"{{"Mounts":[{{"Type":"volume","Name":"anonstaged789","Destination":"/data","RW":true}}],"Config":{{"Labels":{{"podup.project":"{owner}"}}}}}}"#
	);
	fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1-podup-new/json") {
			(200, staged.clone())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
		} else if method == "DELETE" && target.contains("/containers/") {
			(200, String::new())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	})
}

/// A staged container of this project that holds no name any more is removed
/// after the create, and its anonymous volumes stay with it: `volumes=true` is
/// not sent without `-V`.
#[cfg(unix)]
#[tokio::test]
async fn a_leftover_staged_container_of_the_project_is_removed_after_the_create_keeping_its_volumes(
) {
	let fake = fake_with_a_staged_container("proj");
	let engine = Engine::with_base_dir(fake.client(), "proj".to_string(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n")
		.expect("the compose file must parse");
	let service = file.services.get("web").expect("web service").clone();
	engine
		.create_and_start(
			"proj-web-1",
			"web",
			&service,
			&file,
			false,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect("create_and_start must succeed against the fake socket");
	let requests = fake.requests.lock().unwrap().clone();
	let create = requests
		.iter()
		.position(|r| r.starts_with("POST ") && r.contains("/containers/create"))
		.expect("the create is sent");
	let remove = requests
		.iter()
		.position(|r| r.starts_with("DELETE ") && r.contains("/containers/proj-web-1-podup-new"))
		.expect("the leftover is removed");
	assert!(remove > create, "{requests:?}");
	assert!(!requests[remove].contains("volumes=true"), "{requests:?}");
}

/// A staged container that another project owns is not removed, and the
/// replacement is created under the name `proj-web-1` rather than the staging one.
#[cfg(unix)]
#[tokio::test]
async fn a_staged_container_of_another_project_is_left_alone() {
	let fake = fake_with_a_staged_container("other");
	let engine = Engine::with_base_dir(fake.client(), "proj".to_string(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n")
		.expect("the compose file must parse");
	let service = file.services.get("web").expect("web service").clone();
	engine
		.create_and_start(
			"proj-web-1",
			"web",
			&service,
			&file,
			false,
			&std::collections::BTreeMap::new(),
		)
		.await
		.expect("create_and_start must succeed against the fake socket");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests
			.iter()
			.any(|r| r.starts_with("DELETE ") && r.contains("proj-web-1-podup-new")),
		"{requests:?}"
	);
	let bodies = fake.bodies.lock().unwrap().clone();
	let body = bodies
		.iter()
		.find(|b| !b.is_empty())
		.expect("the create call must carry a body");
	let body: serde_json::Value = serde_json::from_slice(body).expect("the body must be JSON");
	assert_eq!(body["name"], "proj-web-1");
}

/// A volume handed over for the member wins over the volume its predecessor still
/// holds at the same path: the predecessor is not read at all.
#[cfg(unix)]
#[tokio::test]
async fn a_handed_over_volume_wins_over_the_one_the_predecessor_holds() {
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1-old/json") {
			(
				200,
				r#"{"Mounts":[{"Type":"volume","Name":"anon2","Destination":"/data","RW":true}],"Config":{"Labels":{}}}"#
					.to_string(),
			)
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = engine_answering_not_found(&fake);
	engine.pod_handover.lock().unwrap().insert(
		"proj-web-1".to_string(),
		(
			"web".to_string(),
			std::collections::HashMap::from([("/data".to_string(), mount_named("anon1"))]),
		),
	);
	let mut named = vec![crate::libpod::types::container::NamedVolume {
		name: String::new(),
		dest: "/data".to_string(),
		options: Vec::new(),
		sub_path: None,
	}];
	engine
		.inherit_anonymous_volumes("proj-web-1", "proj-web-1-old", "img", &mut named, &[])
		.await
		.expect("the handed-over volume is inherited");
	assert_eq!(named[0].name, "anon1");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.contains("proj-web-1-old")),
		"the predecessor is not inspected: {requests:?}"
	);
}
