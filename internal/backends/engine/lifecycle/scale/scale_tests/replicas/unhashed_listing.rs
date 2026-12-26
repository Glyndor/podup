//! Which containers of a service count as its replicas in the scale listings.
//!
//! A container podup did not create carries no `podup.config-hash`, and one-off
//! containers and stopped replicas are not replicas to act on. The listings
//! below must leave all of them out.

use crate::engine::fake_podman;
use crate::engine::Engine;

/// A listing with a hashed replica, a container of the service without the
/// hash, which podup did not create, and a second hashed replica.
const UNHASHED: &str = r#"[
	{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.project":"proj","podup.config-hash":"h"}},
	{"Names":["/keepme"],"State":"running","Labels":{"podup.service":"web","podup.project":"proj"}},
	{"Names":["/proj-web-2"],"State":"running","Labels":{"podup.service":"web","podup.project":"proj","podup.config-hash":"h"}}
]"#;

/// A listing with running replicas in every spelling of the state, a stopped
/// replica, and a one-off container of the service.
const MIXED: &str = r#"[
	{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.project":"proj","podup.config-hash":"h"}},
	{"Names":["/proj-web-2"],"State":"exited","Labels":{"podup.service":"web","podup.project":"proj","podup.config-hash":"h"}},
	{"Names":["/proj-web-run-7"],"State":"running","Labels":{"podup.service":"web","podup.project":"proj","podup.config-hash":"h","podup.oneoff":"true"}},
	{"Names":["/proj-web-3"],"State":"Running","Labels":{"podup.service":"web","podup.project":"proj","podup.config-hash":"h"}}
]"#;

fn engine(listing: &'static str) -> (fake_podman::FakePodman, Engine) {
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, listing.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	(fake, engine)
}

/// A container of the service that podup did not create is in none of the
/// replica listings and none of the name lists.
#[tokio::test]
async fn a_container_without_the_config_hash_is_not_a_replica() {
	let (_fake, engine) = engine(UNHASHED);
	let expected = vec!["proj-web-1".to_string(), "proj-web-2".to_string()];

	let all = engine.live_project_replicas().await.unwrap();
	assert_eq!(all.get("web"), Some(&expected), "live_project_replicas");

	let sorted = engine.live_project_running_replicas_sorted().await.unwrap();
	assert_eq!(sorted.get("web"), Some(&expected), "running replicas");

	let by_name = engine
		.list_project_container_names(Some("web"))
		.await
		.unwrap();
	assert_eq!(by_name, expected, "names of the web service");
	let every = engine.list_project_container_names(None).await.unwrap();
	assert_eq!(every, expected, "names of the project");
}

/// Only running, non-one-off replicas are the ones a watch action acts on, and
/// a state spelled with a capital letter still counts as running.
#[tokio::test]
async fn running_replicas_leave_out_stopped_and_one_off_containers() {
	let (_fake, engine) = engine(MIXED);
	let running = engine.live_running_service_replicas().await.unwrap();
	assert_eq!(
		running.get("web"),
		Some(&vec!["proj-web-1".to_string(), "proj-web-3".to_string()])
	);
}

/// A container in the listing as `(name, service, project)`.
type Row = (&'static str, &'static str, &'static str);

/// A listing that answers the way the daemon does: a project or service label in
/// the query keeps only the rows that carry it, and a query without one keeps
/// every row.
fn filtered_engine(rows: &'static [Row]) -> (fake_podman::FakePodman, Engine) {
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			let kept: Vec<String> = rows
				.iter()
				.filter(|(_, service, project)| {
					let project_ok = !target.contains(&crate::libpod::urlencoded("podup.project="))
						|| target.contains(&crate::libpod::urlencoded(&format!(
							"podup.project={project}"
						)));
					let service_ok = !target.contains(&crate::libpod::urlencoded("podup.service="))
						|| target.contains(&crate::libpod::urlencoded(&format!(
							"podup.service={service}"
						)));
					project_ok && service_ok
				})
				.map(|(name, service, project)| {
					format!(
						r#"{{"Names":["/{name}"],"State":"running","Labels":{{"podup.service":"{service}","podup.project":"{project}","podup.config-hash":"h"}}}}"#
					)
				})
				.collect();
			(200, format!("[{}]", kept.join(",")))
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	(fake, engine)
}

/// A container of another project that runs the same service is in no listing of
/// this project, whichever of them is asked for.
#[tokio::test]
async fn a_container_of_another_project_is_in_no_listing_of_this_one() {
	let (_fake, engine) = filtered_engine(&[
		("proj-web-1", "web", "proj"),
		("other-web-1", "web", "other"),
	]);
	let expected = Some(&vec!["proj-web-1".to_string()]);

	let all = engine.live_project_replicas().await.unwrap();
	assert_eq!(all.get("web"), expected, "live_project_replicas");
	let sorted = engine.live_project_running_replicas_sorted().await.unwrap();
	assert_eq!(sorted.get("web"), expected, "running replicas");
	let running = engine.live_running_service_replicas().await.unwrap();
	assert_eq!(running.get("web"), expected, "live running replicas");
	let every = engine.list_project_container_names(None).await.unwrap();
	assert_eq!(
		every,
		vec!["proj-web-1".to_string()],
		"names of the project"
	);
	let web = engine
		.list_project_container_names(Some("web"))
		.await
		.unwrap();
	assert_eq!(web, vec!["proj-web-1".to_string()], "names of web");
}

/// Two services of one project are listed under their own names: the listing of
/// one service holds only its containers.
#[tokio::test]
async fn the_containers_of_two_services_are_listed_apart() {
	let (_fake, engine) =
		filtered_engine(&[("proj-web-1", "web", "proj"), ("proj-db-1", "db", "proj")]);
	let all = engine.live_project_replicas().await.unwrap();
	assert_eq!(all.get("web"), Some(&vec!["proj-web-1".to_string()]));
	assert_eq!(all.get("db"), Some(&vec!["proj-db-1".to_string()]));
	let db = engine
		.list_project_container_names(Some("db"))
		.await
		.unwrap();
	assert_eq!(db, vec!["proj-db-1".to_string()]);
}

/// The teardown listing keeps a one-off container of a service, which the
/// replica listings leave out.
#[tokio::test]
async fn the_teardown_listing_keeps_a_one_off_container() {
	let (_fake, engine) = engine(MIXED);
	let all = engine.live_project_replicas().await.unwrap();
	let web = all.get("web").expect("web is listed");
	assert!(web.contains(&"proj-web-run-7".to_string()), "{web:?}");
}
