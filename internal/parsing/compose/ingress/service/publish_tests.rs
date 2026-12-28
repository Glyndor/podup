//! The publish of a filter: the address the declaration gives becomes the
//! filter's one port entry, bracketed when it is an IPv6 address.

use super::build;
use crate::compose::types::{IngressSpec, PortMapping, Service};

#[test]
fn an_ipv6_publish_becomes_a_bracketed_port_entry_on_the_listener() {
	let spec = IngressSpec {
		policy: "./ingress.policy".to_string(),
		port: 3000,
		publish: "[::1]:8443".to_string(),
		pack: None,
		mem_limit: None,
		cpus: None,
	};
	let filter = build("app", &Service::default(), &spec);
	match filter.ports.as_slice() {
		[PortMapping::Short(entry)] => assert_eq!(entry, "[::1]:8443:8080"),
		other => panic!("one port entry expected, got {other:?}"),
	}
}
