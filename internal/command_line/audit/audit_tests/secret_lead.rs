use super::secret_names::{app_with_env, flagged_names};
use super::*;
use crate::command_line::audit::checks::PRIVATE_VALUE_PREFIXES;

#[test]
fn quote_or_invisible_lead_before_a_private_value_is_reported() {
	let leads = [
		"\"", "'", "`", "\t", "\u{feff}", "\u{200b}", "\u{202e}", "\u{ad}", "\u{61c}", "\u{180e}",
		"\u{2066}", "\u{34f}", "\u{301}", "=",
	];
	for lead in leads {
		for name in ["NEXT_PUBLIC_API_KEY", "ACCESS_KEY_ID"] {
			// Single-quoted YAML: a quote inside the value is written doubled.
			let value = format!("{lead}sk_live_x1").replace('\'', "''");
			let yaml = app_with_env(&format!("      {name}: '{value}'\n"));
			assert_eq!(
				flagged_names(&yaml),
				vec![name],
				"lead: {lead:?} name: {name}"
			);
		}
	}
}

#[test]
fn private_prefix_inside_a_text_is_silent() {
	let yaml = app_with_env("      NEXT_PUBLIC_API_KEY: notsk_live_x1\n");
	assert_eq!(flagged_names(&yaml), Vec::<String>::new());
}

#[test]
fn every_private_value_prefix_begins_with_an_ascii_letter() {
	for prefix in PRIVATE_VALUE_PREFIXES {
		assert!(
			prefix.starts_with(|c: char| c.is_ascii_alphabetic()),
			"prefix: {prefix}"
		);
	}
}
