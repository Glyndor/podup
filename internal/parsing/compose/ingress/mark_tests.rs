//! The ownership mark of a generated filter, as a user writes it.

use super::{check_markers, MARK};
use crate::parse_str;

#[test]
fn a_numeric_mark_written_by_a_user_is_refused_as_not_an_owner() {
	let file = parse_str(&format!(
		"services:\n  web:\n    image: x\n    {MARK}: 42\n"
	))
	.expect("the file parses");
	let error = check_markers(&file).expect_err("the mark must be refused");
	assert!(
		error.to_string().contains(
			"service 'web' carries x-podup-ingress-proxy with a value that is not an owner name; remove the mark"
		),
		"{error}"
	);
}
