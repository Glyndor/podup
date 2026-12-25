use super::*;

#[test]
fn every_reason_podup_writes_fits_the_reason_column_whole() {
	const REASONS: [&str; 13] = [
		"proxy_missing",
		"proxy_not_running",
		"proxy_error",
		"history_truncated",
		"lines_dropped",
		"malformed_line",
		"stream_ended",
		"older_records_not_shown",
		"unknown_kind",
		"unknown_verdict",
		"line_version_9999",
		"line_versions_more",
		"no_usable_version",
	];
	for reason in REASONS {
		let row = Record::gap("demo", "web", reason, Some(1), None).row();
		assert!(row.contains(&format!("{reason} ")), "{reason}: {row:?}");
	}
}
