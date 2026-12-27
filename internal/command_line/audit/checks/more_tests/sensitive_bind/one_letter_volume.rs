use super::*;

#[test]
fn one_letter_named_volume_is_not_read_as_a_drive_bind() {
	// `v:/data` is volume `v` on `/data` on every platform, so the audit must not
	// read `v` as a Windows drive and check it as a host path. The `/etc` control
	// in the same document proves the check runs for this file at all.
	let yaml = "services:\n  web:\n    image: alpine:3.20\n    volumes:\n      - v:/data\n      - v:/data:ro\n      - /etc:/host-etc\nvolumes:\n  v: {}\n";
	let report = report_for(yaml);
	let flagged: Vec<_> = report
		.iter()
		.filter(|f| f.check == "sensitive_bind_mount")
		.collect();
	assert_eq!(flagged.len(), 1, "only the `/etc` bind fires: {report:#?}");
	assert!(flagged[0].reason.contains("/etc"), "{:?}", flagged[0]);
}
