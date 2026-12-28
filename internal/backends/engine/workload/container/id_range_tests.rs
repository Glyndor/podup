//! The ID-range retry: where the block sits, when the retry happens, and that
//! it happens at most once. The fake libpod socket answers `/info` with a
//! rootless host of a given size and the create with a 500 for the first
//! requests asked of it.

use super::{block_for, KEEP_ID_ADVICE as ADVICE};
use crate::backends::engine::Engine;
use crate::compose::egress::MARK as EGRESS_MARK;
use crate::compose::ingress::MARK as INGRESS_MARK;
use crate::engine::fake_podman;
use crate::libpod::PodmanError;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const NO_UNUSED: &str = "not enough unused IDs in user namespace";

/// `/info` for a host whose unused UID range is `uid` IDs and unused GID range
/// is `gid` IDs, as Podman reports it: the root entry first, then the range.
fn info_body(rootless: bool, uid: u64, gid: u64) -> String {
	let map = |unused: u64| {
		format!(
			r#"[{{"container_id":0,"host_id":1000,"size":1}},{{"container_id":1,"host_id":100000,"size":{unused}}}]"#
		)
	};
	format!(
		r#"{{"host":{{"security":{{"rootless":{rootless}}},"idMappings":{{"uidmap":{},"gidmap":{}}}}}}}"#,
		map(uid),
		map(gid)
	)
}

#[derive(Debug)]
struct Run {
	result: Result<serde_json::Value, PodmanError>,
	creates: usize,
	bodies: Vec<Vec<u8>>,
}

/// One `create_with_id_range` call against the fake. The first `fail_creates`
/// creates answer 500 with `message`; the rest succeed.
async fn run(
	mark: Option<&str>,
	userns: Option<&str>,
	rootless: bool,
	unused: u64,
	fail_creates: usize,
	message: &str,
) -> Run {
	run_with_info(
		200,
		mark,
		userns,
		rootless,
		(unused, unused),
		fail_creates,
		message,
	)
	.await
}

/// As `run`, with `/info` answering `info_status` and the UID and GID ranges
/// given separately as `(uid, gid)`.
async fn run_with_info(
	info_status: u16,
	mark: Option<&str>,
	userns: Option<&str>,
	rootless: bool,
	(uid, gid): (u64, u64),
	fail_creates: usize,
	message: &str,
) -> Run {
	let creates = Arc::new(AtomicUsize::new(0));
	let counter = creates.clone();
	let info = info_body(rootless, uid, gid);
	let message = message.to_string();
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/libpod/info") {
			(info_status, info.clone())
		} else if method == "POST" && target.contains("/containers/create") {
			let n = counter.fetch_add(1, Ordering::SeqCst);
			if n < fail_creates {
				(500, serde_json::json!({ "message": message }).to_string())
			} else {
				(200, "{}".to_string())
			}
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let file = crate::parse_str("services:\n  web:\n    image: img\n").unwrap();
	let mut service = file.services.get("web").unwrap().clone();
	if let Some(mark) = mark {
		service
			.unknown
			.insert(mark.to_string(), serde_yaml::Value::Null);
	}
	service.userns_mode = userns.map(str::to_string);
	let spec = serde_json::json!({ "name": "proj-web-1", "image": "img" });
	let result = engine
		.create_with_id_range("web", &service, "proj-web-1", &spec, None, "img")
		.await;
	// Keep the body of each create only: the fake records every request, and
	// the `/libpod/info` reads that precede a retry carry no body.
	let requests = fake.requests.lock().unwrap().clone();
	let bodies = fake
		.bodies
		.lock()
		.unwrap()
		.clone()
		.into_iter()
		.zip(requests)
		.filter(|(_, request)| request.contains("/containers/create"))
		.map(|(body, _)| body)
		.collect();
	Run {
		result,
		creates: creates.load(Ordering::SeqCst),
		bodies,
	}
}

#[test]
fn block_stays_inside_the_range_and_is_stable_per_name() {
	for total in [1024u64, 65_536, 268_435_456] {
		for name in ["proj-egress-1", "proj-other-1"] {
			let (first, last) = block_for(name, total).expect("the range holds blocks");
			assert_eq!(
				first % 1024,
				1,
				"{name} in {total}: block must start on a boundary"
			);
			assert_eq!(last - first, 1023, "{name} in {total}: block is 1024 IDs");
			assert!(
				first >= 1 && u64::from(last) <= total,
				"{name} in {total}: {first}-{last}"
			);
			assert_eq!(
				block_for(name, total),
				Some((first, last)),
				"{name}: stable"
			);
		}
	}
}

#[test]
fn zero_blocks_gives_no_block() {
	assert_eq!(block_for("proj-egress-1", 1023), None);
}

#[tokio::test]
async fn zero_blocks_keeps_the_original_error() {
	let run = run(Some(EGRESS_MARK), None, true, 1023, 1, NO_UNUSED).await;
	assert!(run.result.is_err(), "{run:?}");
	assert_eq!(run.creates, 1, "no retry when the range has no block");
}

#[tokio::test]
async fn not_rootless_never_retries() {
	let run = run(Some(EGRESS_MARK), None, false, 65_536, 1, NO_UNUSED).await;
	assert!(run.result.is_err());
	assert_eq!(run.creates, 1);
}

#[tokio::test]
async fn user_service_never_retries_and_gets_the_advice() {
	let run = run(None, Some("auto"), true, 65_536, 1, NO_UNUSED).await;
	assert_eq!(run.creates, 1, "a user's own service is not retried");
	match run.result {
		Err(PodmanError::Api { message, .. }) => {
			assert!(message.contains(NO_UNUSED), "{message}");
			assert!(message.contains(ADVICE), "{message}");
		}
		other => panic!("expected the API error, got {other:?}"),
	}
}

#[tokio::test]
async fn a_different_500_is_not_retried() {
	let run = run(Some(EGRESS_MARK), None, true, 65_536, 1, "boom").await;
	assert!(run.result.is_err());
	assert_eq!(run.creates, 1);
}

#[tokio::test]
async fn retries_exactly_once() {
	let run = run(Some(EGRESS_MARK), None, true, 65_536, usize::MAX, NO_UNUSED).await;
	assert!(run.result.is_err(), "a second failure is returned");
	assert_eq!(run.creates, 2, "one retry, no more");
}

#[tokio::test]
async fn retry_creates_with_a_private_namespace_and_the_block() {
	let run = run(Some(EGRESS_MARK), None, true, 65_536, 1, NO_UNUSED).await;
	assert!(run.result.is_ok(), "{:?}", run.result);
	assert_eq!(run.creates, 2);
	// The fake also records the info GET, which has no body: keep the creates only.
	let creates: Vec<&Vec<u8>> = run.bodies.iter().filter(|b| !b.is_empty()).collect();
	assert_eq!(creates.len(), 2);
	let first: serde_json::Value = serde_json::from_slice(creates[0]).unwrap();
	assert!(
		first.get("idmappings").is_none(),
		"the first create is the plain spec"
	);
	let retry: serde_json::Value = serde_json::from_slice(creates[1]).unwrap();
	assert_eq!(retry["userns"]["nsmode"], "private");
	let map = &retry["idmappings"]["UIDMap"][0];
	assert_eq!(map["container_id"], 0);
	assert_eq!(map["size"], 1024);
	let base = map["host_id"].as_u64().unwrap();
	assert_eq!(base % 1024, 1);
	assert!(base >= 1 && base + 1023 <= 65_536);
	let gid = &retry["idmappings"]["GIDMap"][0];
	assert_eq!(gid["container_id"], 0);
	assert_eq!(gid["host_id"], map["host_id"]);
	assert_eq!(gid["size"], 1024);
}

/// When `/info` cannot be read, the retry is not known to be safe: the original
/// 500 is returned after one create, with no second attempt.
#[tokio::test]
async fn an_unreadable_info_keeps_the_original_error_and_does_not_retry() {
	let run = run_with_info(
		500,
		Some(EGRESS_MARK),
		None,
		true,
		(65_536, 65_536),
		1,
		NO_UNUSED,
	)
	.await;
	assert_eq!(run.creates, 1, "no retry without the host's facts");
	match run.result {
		Err(PodmanError::Api { message, .. }) => assert!(message.contains(NO_UNUSED), "{message}"),
		other => panic!("expected the original API error, got {other:?}"),
	}
}

/// A generated filter is created with `userns_mode: auto:size=1024`; when the
/// first create hits the missing-IDs error, it is retried once with a block.
#[tokio::test]
async fn ingress_filter_retries_once_with_the_explicit_map() {
	let run = run(
		Some(INGRESS_MARK),
		Some("auto:size=1024"),
		true,
		65_536,
		1,
		NO_UNUSED,
	)
	.await;
	assert!(run.result.is_ok(), "{:?}", run.result);
	assert_eq!(run.creates, 2, "one retry for the filter");
	let retry: serde_json::Value = serde_json::from_slice(&run.bodies[1]).unwrap();
	assert_eq!(retry["userns"]["nsmode"], "private");
	assert_eq!(retry["idmappings"]["UIDMap"][0]["size"], 1024);
}

/// A user's service that is not generated and has no `userns_mode` is not
/// retried either: one create, and the Podman error comes back unchanged.
#[tokio::test]
async fn a_user_service_without_userns_is_created_once_with_the_original_error() {
	let run = run(None, None, true, 65_536, 1, NO_UNUSED).await;
	assert_eq!(run.creates, 1, "no retry for a user's own service");
	match run.result {
		Err(PodmanError::Api { status, message }) => {
			assert_eq!(status, 500);
			assert_eq!(message, NO_UNUSED);
		}
		other => panic!("expected the original API error, got {other:?}"),
	}
}

/// The block comes from the smaller of the UID and GID ranges: 65536 unused
/// UIDs with only 1023 unused GIDs hold no whole block, so there is no retry.
#[tokio::test]
async fn a_small_gid_range_gives_no_block_and_no_retry() {
	let run = run_with_info(
		200,
		Some(EGRESS_MARK),
		None,
		true,
		(65_536, 1023),
		1,
		NO_UNUSED,
	)
	.await;
	assert_eq!(run.creates, 1, "no retry when the GID range has no block");
	match run.result {
		Err(PodmanError::Api { message, .. }) => assert_eq!(message, NO_UNUSED),
		other => panic!("expected the original API error, got {other:?}"),
	}
}
