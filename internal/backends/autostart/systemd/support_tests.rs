use super::{on_path, refusal};

#[test]
fn autostart_runs_only_on_linux_with_systemctl() {
	assert_eq!(refusal("linux", true), None);
	for os in ["windows", "macos", "freebsd"] {
		let why = refusal(os, true).expect("a host without systemd is refused");
		assert!(why.contains("available only on Linux"), "{why}");
		assert!(why.contains(os), "{why}");
	}
}

#[test]
fn linux_without_systemctl_gets_its_own_refusal() {
	let why = refusal("linux", false).expect("no systemctl is refused");
	assert!(why.contains("`systemctl` was not found on PATH"), "{why}");
	assert!(!why.contains("available only on Linux"), "{why}");
}

#[test]
fn on_path_finds_a_file_named_in_a_listed_directory() {
	let tmp = tempfile::tempdir().unwrap();
	let bin = tmp.path().join("bin");
	let other = tmp.path().join("other");
	std::fs::create_dir_all(&bin).unwrap();
	std::fs::create_dir_all(&other).unwrap();
	let path = std::env::join_paths([&other, &bin]).unwrap();
	assert!(!on_path("systemctl", &path), "nothing is there yet");
	std::fs::create_dir(bin.join("systemctl")).unwrap();
	assert!(!on_path("systemctl", &path), "a directory is not a command");
	std::fs::remove_dir(bin.join("systemctl")).unwrap();
	std::fs::write(bin.join("systemctl"), b"").unwrap();
	assert!(on_path("systemctl", &path));
	assert!(!on_path(
		"systemctl",
		&std::env::join_paths([&other]).unwrap()
	));
}
