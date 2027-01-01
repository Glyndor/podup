use super::*;
use crate::compose::types::ComposeFile;
use crate::parse_str;

fn validate_str(yaml: &str) -> crate::error::Result<()> {
	let mut file: ComposeFile = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	validate_config(&file)
}

#[test]
fn a_service_name_with_a_line_break_is_logged_as_one_line() {
	let yaml = "services:\n  \"web\\nx\":\n    image: redis\n    pull_policy: daily\n";
	let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let sub = crate::ui::log::capture(bytes.clone());
	tracing::subscriber::with_default(sub, || {
		let _ = validate_str(yaml);
	});
	let out = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
	assert!(
		out.contains("service=web\\nx") || out.contains("service=\"web\\nx\""),
		"{out:?}"
	);
	assert_eq!(out.matches('\n').count(), 1, "more than one line: {out:?}");
}
