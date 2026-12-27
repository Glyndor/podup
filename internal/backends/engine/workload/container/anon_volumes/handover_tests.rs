//! The anonymous volumes a pod handover leaves for the interrupt notice, and
//! what the notice says once several of them are settled.

use super::super::anon_volumes_tests::{engine_answering_not_found, mount_named};

/// A container that holds other volumes but not the one handed over to it keeps
/// the handover, so the notice still names the volume that is not attached.
#[cfg(unix)]
#[tokio::test]
async fn a_container_with_other_volumes_keeps_the_handover_of_its_missing_one() {
	let fake = crate::engine::fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			(
				200,
				r#"{"Mounts":[{"Type":"volume","Name":"zzz","Destination":"/cache","RW":true}]}"#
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
			std::collections::HashMap::from([("/data".to_string(), mount_named("abc"))]),
		),
	);
	engine.prune_pod_handover().await;
	let left: Vec<String> = engine
		.pod_handover
		.lock()
		.unwrap()
		.keys()
		.cloned()
		.collect();
	assert_eq!(left, vec!["proj-web-1".to_string()]);
}

/// Two settlements leave the notice naming only the volume still pending, and
/// the same notice whichever of the two settles first.
#[cfg(unix)]
#[tokio::test]
async fn the_notice_after_two_settlements_is_the_same_in_either_order() {
	let fake =
		crate::engine::fake_podman::start(|_, _| (404, r#"{"message":"not used"}"#.to_string()));
	let mut notices = Vec::new();
	for order in [["proj-web-1", "proj-db-1"], ["proj-db-1", "proj-web-1"]] {
		let engine = engine_answering_not_found(&fake);
		{
			let mut pending = engine.pod_handover.lock().unwrap();
			for (name, service, volume) in [
				("proj-web-1", "web", "abc"),
				("proj-db-1", "db", "xyz"),
				("proj-cache-1", "cache", "keep"),
			] {
				pending.insert(
					name.to_string(),
					(
						service.to_string(),
						std::collections::HashMap::from([(
							"/data".to_string(),
							mount_named(volume),
						)]),
					),
				);
			}
		}
		for name in order {
			engine.settle_pod_handover(name);
		}
		let notice = engine
			.pending_volumes_notice()
			.expect("the cache volume is still pending");
		assert!(
			notice.contains("cache (proj-cache-1)") && !notice.contains("proj-web-1"),
			"{notice}"
		);
		notices.push(notice);
	}
	assert_eq!(notices[0], notices[1]);
}

/// An entry written while the volumes of its container are being read is kept:
/// the prune settles only the entry it read, so the notice still names the newer
/// volume that no replacement has attached.
// The fake daemon answers on this runtime, and its answer waits for the test to
// write the entry, so the answer blocks one worker while the test drives the
// request from the other: a current-thread runtime would block on itself.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_entry_written_while_the_volumes_are_read_is_kept() {
	let (reached_tx, reached_rx) = std::sync::mpsc::channel::<()>();
	let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
	let reached_tx = std::sync::Mutex::new(reached_tx);
	let go_rx = std::sync::Mutex::new(go_rx);
	let fake = crate::engine::fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/proj-web-1/json") {
			let _ = reached_tx.lock().unwrap().send(());
			let _ = go_rx.lock().unwrap().recv();
			(
				200,
				r#"{"Mounts":[{"Type":"volume","Name":"V1","Destination":"/data","RW":true}]}"#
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
			std::collections::HashMap::from([("/data".to_string(), mount_named("V1"))]),
		),
	);
	let read = engine.prune_pod_handover();
	let newer = async {
		tokio::task::spawn_blocking(move || reached_rx.recv())
			.await
			.expect("the wait for the read")
			.expect("the read reached the fake");
		engine.pod_handover.lock().unwrap().insert(
			"proj-web-1".to_string(),
			(
				"web".to_string(),
				std::collections::HashMap::from([("/data".to_string(), mount_named("V2"))]),
			),
		);
		go_tx.send(()).expect("the read is answered");
	};
	tokio::join!(read, newer);
	let notice = engine
		.pending_volumes_notice()
		.expect("the newer volume is still pending");
	assert!(notice.contains("V2"), "{notice}");
}
