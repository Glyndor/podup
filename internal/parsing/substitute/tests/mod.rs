use super::*;

fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
	pairs
		.iter()
		.map(|(k, v)| (k.to_string(), v.to_string()))
		.collect()
}

mod budgets;
mod dotenv;
mod dotenv_encoding;
mod dotenv_links;
mod dotenv_unreadable;
mod env_files;
mod expansion;
mod file_values;
mod modifiers;
mod process_layer;

#[test]
fn an_unset_variable_name_with_a_line_break_is_logged_as_one_line() {
	let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let sub = crate::ui::log::capture(bytes.clone());
	tracing::subscriber::with_default(sub, || {
		let mut warned = HashSet::new();
		super::warn_unset("A\nB\u{1b}", &mut warned);
	});
	let out = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
	assert_eq!(out.matches('\n').count(), 1, "more than one line: {out:?}");
	assert!(out.contains("The A\\nB\\u{1b} variable"), "{out:?}");
}
