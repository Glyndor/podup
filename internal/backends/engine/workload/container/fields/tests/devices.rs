use super::*;

// --- device parsing ---

#[test]
fn parse_device_host_container_perm() {
	// The whole entry is the path, permission segment included.
	let device = parse_device("/dev/null:/dev/zero:rwm");
	assert_eq!(device.path, "/dev/null:/dev/zero:rwm");
}

#[test]
fn parse_device_same_path_both_sides() {
	let device = parse_device("/dev/null");
	assert_eq!(device.path, "/dev/null");
}

#[test]
fn parse_device_two_part() {
	// The whole `host:container` text is the path, as the Podman CLI sends it:
	// the engine resolves the host node and the container path from it.
	let device = parse_device("/dev/null:/dev/xvda");
	assert_eq!(device.path, "/dev/null:/dev/xvda");
}

#[test]
fn parse_device_cdi_name_is_sent_unchanged() {
	// A CDI qualified name has no `:` and is the path as it is.
	let device = parse_device("nvidia.com/gpu=all");
	assert_eq!(device.path, "nvidia.com/gpu=all");
}

#[test]
fn parse_device_restricted_perm_is_in_the_path() {
	// `devices: ["/dev/sda:/dev/sda:r"]` keeps the read-only restriction: the
	// permission segment is part of the path Podman reads.
	let device = parse_device("/dev/sda:/dev/sda:r");
	assert_eq!(device.path, "/dev/sda:/dev/sda:r");
}
