//! What a range refuses before it probes a port, what an inspect answer of a
//! container yields as its published ports, and what an SCTP entry is given.

use super::tests::{no_claims, parsed};
use super::*;

/// A host address that is not an IP address is refused for the range, with the
/// address named, before any port of the range is claimed or probed.
#[tokio::test]
async fn a_range_whose_host_address_is_not_an_ip_address_is_refused() {
	let ports = parsed("not-an-ip:8000-8010:80");
	let err = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.expect_err("an address that is not an IP address is refused");
	match err {
		ComposeError::InvalidPort(message) => assert!(
			message.contains("host address 'not-an-ip' is not an IP address"),
			"{message}"
		),
		other => panic!("the refusal must be an invalid port: {other}"),
	}
}

/// An empty host address is the wildcard, and an address that does not parse is
/// refused by name.
#[test]
fn host_address_reads_an_empty_address_as_the_wildcard_and_refuses_a_bad_one() {
	assert_eq!(host_address("").unwrap(), IpAddr::V4(Ipv4Addr::UNSPECIFIED));
	match host_address("999.1.1.1").expect_err("999 is not an IPv4 octet") {
		ComposeError::InvalidPort(message) => assert!(
			message.contains("host address '999.1.1.1' is not an IP address"),
			"{message}"
		),
		other => panic!("the refusal must be an invalid port: {other}"),
	}
}

/// A host binding of an inspect answer, with the address left out.
fn host(host_port: &str) -> HostBinding {
	HostBinding {
		host_ip: None,
		host_port: Some(host_port.to_string()),
	}
}

/// A host binding whose port is empty or not a number, and a container port that is
/// not a number, publish nothing; the valid entry beside them is kept.
#[test]
fn bindings_of_leaves_out_the_ports_that_do_not_read_as_numbers() {
	let answer = std::collections::HashMap::from([
		("80/tcp".to_string(), Some(vec![host(""), host("abc")])),
		("x/tcp".to_string(), Some(vec![host("9000")])),
		("81/tcp".to_string(), Some(vec![host("9001")])),
	]);
	let bindings = bindings_of(&answer, true);
	assert_eq!(bindings.len(), 1, "only the valid entry is kept");
	assert_eq!(bindings[0].host_port, 9001);
	assert_eq!(bindings[0].container_port, 81);
	assert_eq!(bindings[0].protocol, "tcp");
}

/// A key with no protocol is TCP, and a binding with no address is on every
/// interface.
#[test]
fn a_key_without_a_protocol_is_tcp_and_an_absent_address_is_empty() {
	let answer = std::collections::HashMap::from([("80".to_string(), Some(vec![host("8080")]))]);
	let bindings = bindings_of(&answer, true);
	assert_eq!(bindings.len(), 1, "one binding");
	assert_eq!(bindings[0].host_port, 8080);
	assert_eq!(bindings[0].container_port, 80);
	assert_eq!(bindings[0].protocol, "tcp");
	assert_eq!(bindings[0].host_ip, "");
	assert!(bindings[0].running);
}

/// The published ports of a container as its inspect answers them, in a state.
#[cfg(unix)]
async fn host_bindings_in_state(status: &str) -> Vec<Binding> {
	let answer = format!(
		r#"{{"State":{{"Status":"{status}"}},"NetworkSettings":{{"Ports":{{"80/tcp":[{{"HostIp":"127.0.0.1","HostPort":"8080"}}]}}}}}}"#
	);
	let fake = crate::engine::fake_podman::start(move |method, target| {
		if method == "GET" && target.ends_with("/containers/proj-web-1/json") {
			(200, answer.clone())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	engine
		.host_bindings("proj-web-1")
		.await
		.expect("an inspect that answers is read")
}

/// A running container's published port is kept as running; a stopped one's is
/// marked as not running, so it is probed like a free port.
#[tokio::test]
#[cfg(unix)]
async fn a_running_container_keeps_its_ports_and_a_stopped_one_does_not() {
	let running = host_bindings_in_state("running").await;
	let stopped = host_bindings_in_state("exited").await;
	assert_eq!(running.len(), 1, "one binding");
	assert_eq!(running[0].host_port, 8080);
	assert_eq!(running[0].container_port, 80);
	assert_eq!(running[0].protocol, "tcp");
	assert_eq!(running[0].host_ip, "127.0.0.1");
	assert!(running[0].running, "a running container is marked running");
	assert_eq!(stopped.len(), 1, "one binding");
	assert!(
		!stopped[0].running,
		"a stopped container is not marked running"
	);
}

/// An SCTP entry is not probed: the first port of its range is taken even while a
/// TCP socket holds that port on the wildcard address.
#[tokio::test]
async fn an_sctp_range_is_not_probed_so_its_first_port_is_taken_while_tcp_holds_it() {
	let held = tokio::net::TcpListener::bind("0.0.0.0:0")
		.await
		.expect("a wildcard port");
	let first = held.local_addr().expect("address").port();
	let ports = parsed(&format!("{first}-{}:80/sctp", first + 2));
	let chosen = choose_range_ports(
		&no_claims(),
		"proj-web-1",
		ports,
		&[],
		&std::collections::HashSet::new(),
	)
	.await
	.expect("an SCTP range is chosen");
	assert_eq!(chosen.len(), 1, "{chosen:?}");
	assert_eq!(chosen[0].host_port, Some(first), "{chosen:?}");
}
