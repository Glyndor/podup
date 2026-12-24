//! The Quadlet export refuses a file that declares `x-podup-egress` before it
//! writes anything: the output directory stays empty.

use std::path::PathBuf;

use super::write_quadlet;

#[test]
fn a_declaring_file_writes_no_unit_at_the_command_line() {
	let scratch = std::env::temp_dir().join(format!("podup-quadlet-egress-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&scratch);
	std::fs::create_dir_all(&scratch).unwrap();
	let compose = scratch.join("compose.yaml");
	std::fs::write(
		&compose,
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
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
	let err = write_quadlet(&file, "egrquad", &scratch, Some(&out), true)
		.expect_err("the export refuses an egress proxy");
	assert!(err.to_string().contains("Quadlet"), "{err}");
	let written: Vec<PathBuf> = std::fs::read_dir(&out)
		.unwrap()
		.map(|entry| entry.unwrap().path())
		.collect();
	assert!(written.is_empty(), "nothing is written: {written:?}");
	let _ = std::fs::remove_dir_all(&scratch);
}
