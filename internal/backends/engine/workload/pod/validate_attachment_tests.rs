//! The pre-flight refusals for the attachment of a pod network: services that
//! give one network different addresses, aliases or MAC addresses cannot all
//! be honoured by the one attachment the pod has.

use crate::compose::parse_str;
use crate::engine::pod::validate_pod_or_refuse;

fn check(yaml: &str) -> Result<(), String> {
	let file = parse_str(yaml).expect("compose file must parse");
	validate_pod_or_refuse(&file)
}

/// Two services asking one network for two different static addresses are
/// refused, and the message names the key and both services.
#[test]
fn pod_refuses_services_that_give_one_network_different_addresses() {
	let yaml = r#"
services:
  a:
    image: nginx
    networks:
      front:
        ipv4_address: 10.5.0.7
  b:
    image: nginx
    networks:
      front:
        ipv4_address: 10.5.0.8
networks:
  front: {}
"#;
	let err = check(yaml).expect_err("different addresses must be refused");
	assert!(
		err.contains("networks.front.ipv4_address") && err.contains("a, b"),
		"expected the key, the field and the services in the message: {err}"
	);
}

/// Services that agree on the address of a network are accepted.
#[test]
fn pod_accepts_services_that_give_one_network_the_same_address() {
	let yaml = r#"
services:
  a:
    image: nginx
    networks:
      front:
        ipv4_address: 10.5.0.7
  b:
    image: nginx
    networks:
      front:
        ipv4_address: 10.5.0.7
networks:
  front: {}
"#;
	check(yaml).expect("services that agree must be accepted");
}

/// Two services giving one network different IPv6 addresses are refused, and
/// the message names the key, the field and both services.
#[test]
fn pod_refuses_services_that_give_one_network_different_ipv6_addresses() {
	let yaml = r#"
services:
  a:
    image: nginx
    networks:
      front:
        ipv6_address: "fd00::7"
  b:
    image: nginx
    networks:
      front:
        ipv6_address: "fd00::8"
networks:
  front: {}
"#;
	let err = check(yaml).expect_err("different IPv6 addresses must be refused");
	assert!(
		err.contains("networks.front.ipv6_address") && err.contains("a, b"),
		"{err}"
	);
}

/// Two services giving one network different MAC addresses are refused.
#[test]
fn pod_refuses_services_that_give_one_network_different_mac_addresses() {
	let yaml = r#"
services:
  a:
    image: nginx
    networks:
      front:
        mac_address: "02:42:ac:11:00:02"
  b:
    image: nginx
    networks:
      front:
        mac_address: "02:42:ac:11:00:03"
networks:
  front: {}
"#;
	let err = check(yaml).expect_err("different MAC addresses must be refused");
	assert!(
		err.contains("networks.front.mac_address") && err.contains("a, b"),
		"{err}"
	);
}

/// Two services giving one network different aliases are refused.
#[test]
fn pod_refuses_services_that_give_one_network_different_aliases() {
	let yaml = r#"
services:
  a:
    image: nginx
    networks:
      front:
        aliases: [api]
  b:
    image: nginx
    networks:
      front:
        aliases: [web]
networks:
  front: {}
"#;
	let err = check(yaml).expect_err("different aliases must be refused");
	assert!(
		err.contains("networks.front.aliases") && err.contains("a, b"),
		"{err}"
	);
}

/// The same aliases in another order are the same aliases, and a service that
/// gives none does not disagree with one that does.
#[test]
fn pod_accepts_the_same_aliases_in_another_order_and_a_service_that_gives_none() {
	let yaml = r#"
services:
  a:
    image: nginx
    networks:
      front:
        aliases: [api, web]
  b:
    image: nginx
    networks:
      front:
        aliases: [web, api]
  c:
    image: nginx
    networks: [front]
networks:
  front: {}
"#;
	check(yaml).expect("the same aliases must be accepted");
}

/// Services that give one network different interface names are refused, and
/// the message names the key, the field and both services.
#[test]
fn pod_refuses_services_that_give_one_network_different_interface_names() {
	let yaml = r#"
services:
  a:
    image: nginx
    networks:
      front:
        interface_name: eth7
  b:
    image: nginx
    networks:
      front:
        interface_name: eth8
networks:
  front: {}
"#;
	let err = check(yaml).expect_err("different interface names must be refused");
	assert!(
		err.contains("networks.front.interface_name") && err.contains("a, b"),
		"expected the key, the field and the services in the message: {err}"
	);
}
