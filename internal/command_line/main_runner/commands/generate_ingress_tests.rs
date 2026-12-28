//! The Quadlet export refuses a loaded file whose service declares
//! `x-podup-ingress` before it writes anything: the output directory stays empty.

use std::path::PathBuf;

use super::write_quadlet;

#[test]
fn a_declaring_file_writes_no_unit_at_the_command_line() {
	let tmp = tempfile::tempdir().unwrap();
	let scratch = tmp.path().to_path_buf();
	std::fs::write(
		scratch.join("ingress.policy"),
		"podup-ingress 1\npublic-host www.example.com\n",
	)
	.unwrap();
	let compose = scratch.join("compose.yaml");
	std::fs::write(
		&compose,
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-ingress:\n      policy: ./ingress.policy\n      port: 3000\n      publish: \"127.0.0.1:8080\"\nnetworks:\n  inside:\n    internal: true\n",
	)
	.unwrap();
	let out = scratch.join("units");
	std::fs::create_dir_all(&out).unwrap();
	let file = podup::compose::parse_files_with_project_in(
		std::slice::from_ref(&compose),
		&[],
		true,
		None,
		None,
	)
	.expect("the declaration loads");
	let err = write_quadlet(&file, "ingquad", &scratch, Some(&out), true)
		.expect_err("the export refuses an ingress filter");
	let msg = err.to_string();
	assert!(msg.contains("'app'"), "{msg}");
	assert!(msg.contains("x-podup-ingress"), "{msg}");
	let written: Vec<PathBuf> = std::fs::read_dir(&out)
		.unwrap()
		.map(|entry| entry.unwrap().path())
		.collect();
	assert!(written.is_empty(), "nothing is written: {written:?}");
}
