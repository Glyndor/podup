//! A project the engine refuses for `x-podman-pod` is refused when its units are
//! generated too: the `.pod` unit is not written for a shape `up` would not run.

use crate::quadlet::validate_for_quadlet;

#[test]
fn a_pod_on_pasta_that_declares_networks_is_refused_as_up_refuses_it() {
	let yaml = "x-podman-pod: true\nservices:\n  a:\n    image: x\n    network_mode: pasta\n    networks: [n]\n  b:\n    image: x\n    network_mode: pasta\nnetworks:\n  n: {}\n";
	let err = validate_for_quadlet(&crate::parse_str(yaml).expect("the fixture parses"))
		.expect_err("a pod on pasta cannot declare networks");
	assert!(
		err.to_string().contains("networks cannot be combined"),
		"{err}"
	);
}

/// Two services of a pod that publish the same host port are refused as `up`
/// refuses them, rather than written as a `.pod` unit with duplicate host ports.
#[test]
fn a_pod_whose_services_publish_one_host_port_is_refused_as_up_refuses_it() {
	let yaml = "x-podman-pod: true\nservices:\n  web:\n    image: x\n    ports: [\"8080:80\"]\n  db:\n    image: x\n    ports: [\"8080:80\"]\n";
	let err = validate_for_quadlet(&crate::parse_str(yaml).expect("the fixture parses"))
		.expect_err("two services of one pod cannot publish one host port");
	assert!(
		err.to_string().contains("both publish host port 8080/tcp"),
		"{err}"
	);
}
