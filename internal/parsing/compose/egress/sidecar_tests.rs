//! The egress proxy keeps the shape it had before the shared helpers moved:
//! the service waits for the proxy and is restarted with it.

use crate::compose::types::{ComposeFile, DependsOn, ServiceCondition};
use crate::parse_str;

use super::add_proxies;

/// A project with one service that declares the egress list.
const ONE_SERVICE: &str = "services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
networks:
  inside:
    internal: true
";

#[test]
fn the_proxy_is_a_dependency_that_starts_first_and_restarts_the_service() {
	let mut file: ComposeFile = parse_str(ONE_SERVICE).expect("the project parses");
	crate::compose::normalize_default_network(&mut file);
	add_proxies(&mut file).expect("the proxy is generated");

	let owner = &file.services["app"];
	let DependsOn::Map(map) = &owner.depends_on else {
		panic!("the dependency is a map");
	};
	let entry = map.get("app-egress").expect("the proxy is a dependency");
	assert_eq!(entry.condition, ServiceCondition::ServiceStarted);
	assert_eq!(entry.restart, Some(true));
	assert!(entry.required.is_none());
}

#[test]
fn the_owner_joins_the_internal_network_of_the_proxy() {
	let mut file: ComposeFile = parse_str(ONE_SERVICE).expect("the project parses");
	crate::compose::normalize_default_network(&mut file);
	add_proxies(&mut file).expect("the proxy is generated");

	assert_eq!(
		file.services["app"].networks.names(),
		["inside".to_string(), "egress-in-app".to_string()]
	);
}
