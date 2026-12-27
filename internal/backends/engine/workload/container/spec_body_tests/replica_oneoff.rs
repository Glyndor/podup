use super::*;

/// The create call of a service named `web`, with `labels` as its own labels.
/// `one_off` creates it the way `run` does; otherwise it is created as a replica.
async fn create_labels(labels: crate::compose::types::Labels, one_off: bool) -> serde_json::Value {
	let fake = fake_routing();
	let engine = engine_for(&fake);
	let file = crate::compose::parse_str("services:\n  web:\n    image: example/web:1\n")
		.expect("compose must parse");
	let mut service = file.services.get("web").unwrap().clone();
	service.labels = labels;
	let env = std::collections::BTreeMap::new();
	if one_off {
		engine
			.create_container("proj-web-run-1", "web", &service, &file, &env, true)
			.await
			.expect("create_container must succeed against the fake socket");
	} else {
		engine
			.create_and_start("proj-web-1", "web", &service, &file, true, &env)
			.await
			.expect("create_and_start must succeed against the fake socket");
	}
	let bodies = fake.bodies.lock().unwrap().clone();
	decode_create_body(&bodies)
}

/// An ordinary replica is created with `podup.oneoff=false` written on it, so a
/// label its image carries cannot make it a one-off.
#[tokio::test]
#[cfg(unix)]
async fn an_ordinary_replica_carries_the_one_off_label_as_false() {
	let body = create_labels(crate::compose::types::Labels::List(vec![]), false).await;
	assert_eq!(
		body["labels"]["podup.oneoff"],
		serde_json::json!("false"),
		"a replica did not state that it is not a one-off: {body}"
	);
}

/// A replica whose own file sets `podup.oneoff=true` is still not a one-off:
/// the label comes from the caller's flag, never from the labels it is merged
/// with.
#[tokio::test]
#[cfg(unix)]
async fn a_replica_with_a_one_off_label_in_its_file_is_not_a_one_off() {
	let body = create_labels(
		crate::compose::types::Labels::List(vec!["podup.oneoff=true".to_string()]),
		false,
	)
	.await;
	assert_eq!(
		body["labels"]["podup.oneoff"],
		serde_json::json!("false"),
		"a replica took a one-off label from its file: {body}"
	);
}

/// Control: a container `run` makes is still written as a one-off.
#[tokio::test]
#[cfg(unix)]
async fn a_one_off_carries_the_one_off_label_as_true() {
	let body = create_labels(crate::compose::types::Labels::List(vec![]), true).await;
	assert_eq!(
		body["labels"]["podup.oneoff"],
		serde_json::json!("true"),
		"a one-off did not carry the label: {body}"
	);
}

/// A container `run` makes is a one-off whatever its service's file says: a
/// `podup.oneoff=false` in the file does not turn it into a replica.
#[tokio::test]
#[cfg(unix)]
async fn a_one_off_whose_file_says_false_still_carries_the_one_off_label_as_true() {
	let body = create_labels(
		crate::compose::types::Labels::List(vec!["podup.oneoff=false".to_string()]),
		true,
	)
	.await;
	assert_eq!(
		body["labels"]["podup.oneoff"],
		serde_json::json!("true"),
		"a one-off took a false label from its file: {body}"
	);
}
