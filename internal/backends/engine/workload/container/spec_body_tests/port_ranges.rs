use super::*;
use crate::backends::engine::workload::container::host::published_ports::tests::{
	is_bound, on_free_port, refused_pick, Attempt,
};
use crate::error::ComposeError;

/// The create body of one service publishing `ports`, against a daemon that
/// answers the inspect of `proj-web-1` with `inspect` (absent when `None`).
async fn create_body(ports: &str, inspect: Option<String>) -> serde_json::Value {
	try_create_body(ports, inspect)
		.await
		.expect("create_and_start must succeed against the fake socket")
}

/// The same create, with the error of the create returned instead of a panic.
async fn try_create_body(
	ports: &str,
	inspect: Option<String>,
) -> crate::error::Result<serde_json::Value> {
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.ends_with("/containers/proj-web-1/json") {
			match &inspect {
				Some(body) => (200, body.clone()),
				None => (404, r#"{"message":"no such container"}"#.to_string()),
			}
		} else if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
		} else if method == "POST" && target.contains("/rename") {
			(204, String::new())
		} else if method == "POST" && target.contains("/start") {
			(200, String::new())
		} else if method == "DELETE" && target.contains("/containers/") {
			(404, r#"{"message":"no such container"}"#.to_string())
		} else {
			(404, r#"{"message":"unexpected request"}"#.to_string())
		}
	});
	let engine = engine_for(&fake);
	let file = crate::compose::parse_str(&format!(
		"services:\n  web:\n    image: example/web:1\n    ports:\n      - \"{ports}\"\n"
	))
	.expect("compose must parse");
	let service = file.services.get("web").unwrap().clone();
	engine
		.create_and_start(
			"proj-web-1",
			"web",
			&service,
			&file,
			true,
			&std::collections::BTreeMap::new(),
		)
		.await?;
	let bodies = fake.bodies.lock().unwrap().clone();
	Ok(decode_create_body(&bodies))
}

/// A range that publishes one container port sends one mapping, on a port of
/// the range, and not one mapping per port of the range.
#[tokio::test]
#[cfg(unix)]
async fn a_host_range_on_one_container_port_publishes_one_port_of_it() {
	// One port of the range must be free: another test of this run may take some.
	on_free_port(|first| async move {
		let last = first + 2;
		let body = match try_create_body(&format!("127.0.0.1:{first}-{last}:80"), None).await {
			Ok(body) => body,
			Err(error) => {
				return refused_pick(error, first..=last, &[first, first + 1, last], 1).await
			}
		};
		let mappings = body["portmappings"]
			.as_array()
			.expect("portmappings must be an array");
		assert_eq!(mappings.len(), 1, "{mappings:?}");
		let host_port = mappings[0]["host_port"].as_u64().expect("a host port");
		assert!(
			(u64::from(first)..=u64::from(last)).contains(&host_port),
			"{host_port}"
		);
		assert_eq!(mappings[0]["container_port"], 80);
		assert_eq!(mappings[0]["host_ip"], "127.0.0.1");
		Attempt::Held
	})
	.await;
}

/// The port the container being replaced publishes in the range is taken again
/// when it is still free.
#[tokio::test]
#[cfg(unix)]
async fn a_range_keeps_the_port_the_replaced_container_publishes() {
	// The replaced port must be free when the create probes it: another test of
	// this run may bind it between the pick of the range and the probe.
	on_free_port(|first| async move {
		let last = first + 2;
		let inspect = format!(
			r#"{{"Config":{{"Labels":{{"podup.project":"proj"}}}},"NetworkSettings":{{"Ports":{{"80/tcp":[{{"HostIp":"127.0.0.1","HostPort":"{last}"}}]}}}}}}"#
		);
		let body = create_body(&format!("127.0.0.1:{first}-{last}:80"), Some(inspect)).await;
		let got = body["portmappings"][0]["host_port"].as_u64();
		if got == Some(u64::from(last)) {
			return Attempt::Held;
		}
		if is_bound(last).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("the replaced port was not taken again: {got:?}"))
	})
	.await;
}

/// A single host port is published as it is written.
#[tokio::test]
#[cfg(unix)]
async fn a_single_host_port_is_published_as_written() {
	let body = create_body("8080:80", None).await;
	assert_eq!(body["portmappings"].as_array().map(Vec::len), Some(1));
	assert_eq!(body["portmappings"][0]["host_port"], 8080);
}

/// Creates `web` on the range `first`..=`first + 2`, starting it when `web_start`
/// is set, and then creates `api` on the same range without starting it. Returns
/// the host ports the two create bodies published, web's first.
async fn web_then_api_on_one_range(first: u16, web_start: bool) -> (u64, u64) {
	let last = first + 2;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/json") {
			(404, r#"{"message":"no such container"}"#.to_string())
		} else if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
		} else if method == "POST" && target.contains("/start") {
			if web_start {
				(500, r#"{"message":"start refused"}"#.to_string())
			} else {
				(200, String::new())
			}
		} else {
			(404, r#"{"message":"unexpected request"}"#.to_string())
		}
	});
	let engine = engine_for(&fake);
	let file = crate::compose::parse_str(&format!(
		"services:\n  web:\n    image: example/web:1\n    ports:\n      - \"127.0.0.1:{first}-{last}:80\"\n  api:\n    image: example/api:1\n    ports:\n      - \"127.0.0.1:{first}-{last}:3000\"\n"
	))
	.expect("compose must parse");
	let web = file.services.get("web").unwrap().clone();
	let api = file.services.get("api").unwrap().clone();
	let env = std::collections::BTreeMap::new();
	let web_result = engine
		.create_and_start("proj-web-1", "web", &web, &file, web_start, &env)
		.await;
	assert_eq!(web_result.is_err(), web_start, "{web_result:?}");
	engine
		.create_and_start("proj-api-1", "api", &api, &file, false, &env)
		.await
		.expect("the create succeeds");
	let bodies = fake.bodies.lock().unwrap().clone();
	let published = |body: &Vec<u8>| -> u64 {
		let json: serde_json::Value = serde_json::from_slice(body).expect("the body must be JSON");
		json["portmappings"][0]["host_port"]
			.as_u64()
			.expect("a host port")
	};
	let web_body = bodies
		.iter()
		.find(|b| !b.is_empty())
		.expect("the create of web carries a body");
	let api_body = bodies
		.iter()
		.rev()
		.find(|b| !b.is_empty())
		.expect("the create of api carries a body");
	(published(web_body), published(api_body))
}

/// A container whose start fails gives back the port it claimed, so the next
/// container of the run whose range holds that port takes it.
#[tokio::test]
#[cfg(unix)]
async fn a_port_claimed_by_a_container_whose_start_fails_is_free_for_the_next_one() {
	// The relation between the two containers is asserted, not one number: web
	// must get the port it was offered and api the same one, once web released it.
	on_free_port(|first| async move {
		let (web, api) = web_then_api_on_one_range(first, true).await;
		if web == u64::from(first) && api == web {
			return Attempt::Held;
		}
		if is_bound(first).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("web {web}, api {api}"))
	})
	.await;
}

/// A container that was created and never started keeps its port: nothing binds
/// it yet, so the next create of the run must not take it.
#[tokio::test]
#[cfg(unix)]
async fn a_container_created_without_a_start_keeps_its_port_from_the_next_create() {
	on_free_port(|first| async move {
		let (web, api) = web_then_api_on_one_range(first, false).await;
		let range = u64::from(first)..=u64::from(first) + 2;
		if web == u64::from(first) && api != web && range.contains(&api) {
			return Attempt::Held;
		}
		if is_bound(first).await {
			return Attempt::TakenMeanwhile;
		}
		Attempt::Wrong(format!("web {web}, api {api}"))
	})
	.await;
}

/// A range whose ports are all taken is refused before the create request, and
/// the message names the range.
#[tokio::test]
#[cfg(unix)]
async fn a_range_with_every_port_taken_is_refused_before_the_create() {
	on_free_port(|first| async move {
		let last = first + 1;
		// Both ports of the range are held, so the range has no free port.
		let Ok(_a) = tokio::net::TcpListener::bind(("127.0.0.1", first)).await else {
			return Attempt::TakenMeanwhile;
		};
		let Ok(_b) = tokio::net::TcpListener::bind(("127.0.0.1", last)).await else {
			return Attempt::TakenMeanwhile;
		};
		let fake = fake_podman::start(|method, target| {
			if method == "GET" && target.contains("/json") {
				(404, r#"{"message":"no such container"}"#.to_string())
			} else if method == "GET" && target.contains("/containers/json") {
				(200, "[]".to_string())
			} else if method == "POST" && target.contains("/containers/create") {
				(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
			} else if method == "POST" && target.contains("/start") {
				(200, String::new())
			} else {
				(404, r#"{"message":"unexpected request"}"#.to_string())
			}
		});
		let engine = engine_for(&fake);
		let file = crate::compose::parse_str(&format!(
			"services:\n  web:\n    image: example/web:1\n    ports:\n      - \"127.0.0.1:{first}-{last}:80\"\n"
		))
		.expect("compose must parse");
		let web = file.services.get("web").unwrap().clone();
		let err = match engine
			.create_and_start(
				"proj-web-1",
				"web",
				&web,
				&file,
				true,
				&std::collections::BTreeMap::new(),
			)
			.await
		{
			Err(err) => err,
			Ok(_) => return Attempt::Wrong("no port of the range is free, yet the create ran".into()),
		};
		let text = err.to_string();
		if !text.contains(&format!("no free host port in {first}-{last}")) {
			return Attempt::Wrong(text);
		}
		let requests = fake.requests.lock().unwrap().clone();
		if requests.iter().any(|r| r.contains("/containers/create")) {
			return Attempt::Wrong(format!("{requests:?}"));
		}
		Attempt::Held
	})
	.await;
}

/// Creates `web` on the range `first`..=`last`, while `api` names `api_port` in
/// the same project without starting it. Gives the body of web's create, or its
/// error.
async fn web_create_beside_api(
	first: u16,
	last: u16,
	api_port: u16,
) -> crate::error::Result<serde_json::Value> {
	let fake = fake_podman::start(|method, target| {
		if method == "GET" && target.contains("/json") {
			(404, r#"{"message":"no such container"}"#.to_string())
		} else if method == "GET" && target.contains("/containers/json") {
			(200, "[]".to_string())
		} else if method == "POST" && target.contains("/containers/create") {
			(200, r#"{"Id":"abc","Warnings":[]}"#.to_string())
		} else {
			(404, r#"{"message":"unexpected request"}"#.to_string())
		}
	});
	let engine = engine_for(&fake);
	let file = crate::compose::parse_str(&format!(
		"services:\n  web:\n    image: example/web:1\n    ports:\n      - \"127.0.0.1:{first}-{last}:80\"\n  api:\n    image: example/api:1\n    ports:\n      - \"{api_port}:3000\"\n"
	))
	.expect("compose must parse");
	let web = file.services.get("web").unwrap().clone();
	engine
		.create_and_start(
			"proj-web-1",
			"web",
			&web,
			&file,
			false,
			&std::collections::BTreeMap::new(),
		)
		.await?;
	let bodies = fake.bodies.lock().unwrap().clone();
	Ok(decode_create_body(&bodies))
}

/// A range skips a single host port that another service of the project names,
/// though nothing binds that port yet: web's range never takes api's port.
#[tokio::test]
#[cfg(unix)]
async fn a_range_skips_a_single_port_another_service_names() {
	// The range needs one of its two ports after the named one to be free: another
	// test of this run may take them meanwhile.
	on_free_port(|first| async move {
		let last = first + 2;
		let body = match web_create_beside_api(first, last, first).await {
			Ok(body) => body,
			Err(error) => return refused_pick(error, first..=last, &[first + 1, last], 1).await,
		};
		let host_port = body["portmappings"][0]["host_port"]
			.as_u64()
			.expect("a host port");
		if (u64::from(first) + 1..=u64::from(last)).contains(&host_port) {
			return Attempt::Held;
		}
		Attempt::Wrong(format!("web took {host_port}, which api names: {body}"))
	})
	.await;
}

/// A range skips the middle host port of its three when another service names
/// it: web gets its first or its last port, never the named one.
#[tokio::test]
#[cfg(unix)]
async fn a_range_skips_the_middle_port_another_service_names() {
	// The range needs its first and its last port to be free: another test of this
	// run may take them meanwhile.
	on_free_port(|first| async move {
		let last = first + 2;
		let body = match web_create_beside_api(first, last, first + 1).await {
			Ok(body) => body,
			Err(error) => return refused_pick(error, first..=last, &[first, last], 1).await,
		};
		let host_port = body["portmappings"][0]["host_port"]
			.as_u64()
			.expect("a host port");
		if host_port == u64::from(first) || host_port == u64::from(last) {
			return Attempt::Held;
		}
		Attempt::Wrong(format!("web took {host_port}, which api names: {body}"))
	})
	.await;
}

/// Holds the loopback ports `first..=last`, or gives `None` when one of them is taken.
async fn hold_all(first: u16, last: u16) -> Option<Vec<tokio::net::TcpListener>> {
	let mut held = Vec::new();
	for port in first..=last {
		held.push(
			tokio::net::TcpListener::bind(("127.0.0.1", port))
				.await
				.ok()?,
		);
	}
	Some(held)
}

/// The exhaustion error that the range `first..=last` gives when no port of it is free.
fn exhausted(first: u16, last: u16) -> ComposeError {
	ComposeError::InvalidPort(format!(
		"no free host port in {first}-{last} for container port 80/tcp"
	))
}

#[tokio::test]
async fn an_unrelated_create_error_is_a_wrong_answer_even_with_every_port_held() {
	on_free_port(|first| async move {
		let Some(_held) = hold_all(first, first + 2).await else {
			return Attempt::TakenMeanwhile;
		};
		let error = ComposeError::InvalidPort("an unrelated refusal".to_string());
		match refused_pick(error, first..=first + 2, &[first, first + 1, first + 2], 1).await {
			Attempt::Wrong(_) => Attempt::Held,
			_ => Attempt::Wrong("an unrelated error was not a wrong answer".to_string()),
		}
	})
	.await;
}

#[tokio::test]
async fn an_exhaustion_error_with_every_port_held_is_taken_meanwhile() {
	on_free_port(|first| async move {
		let Some(_held) = hold_all(first, first + 2).await else {
			return Attempt::TakenMeanwhile;
		};
		match refused_pick(
			exhausted(first, first + 2),
			first..=first + 2,
			&[first, first + 1, first + 2],
			1,
		)
		.await
		{
			Attempt::TakenMeanwhile => Attempt::Held,
			_ => Attempt::Wrong(
				"an exhaustion with every port held was not taken meanwhile".to_string(),
			),
		}
	})
	.await;
}

#[tokio::test]
async fn an_exhaustion_error_with_a_port_free_is_a_wrong_answer() {
	on_free_port(|first| async move {
		let Some(_held) = hold_all(first, first + 1).await else {
			return Attempt::TakenMeanwhile;
		};
		match refused_pick(
			exhausted(first, first + 2),
			first..=first + 2,
			&[first, first + 1, first + 2],
			1,
		)
		.await
		{
			Attempt::Wrong(_) => Attempt::Held,
			Attempt::TakenMeanwhile => Attempt::TakenMeanwhile,
			Attempt::Held => Attempt::Wrong("a refusal was held".to_string()),
		}
	})
	.await;
}
