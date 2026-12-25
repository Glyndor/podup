use super::*;

#[test]
fn an_underscore_reads_as_a_hyphen_and_case_does_not_matter() {
	assert_eq!(header_key("Content_Length"), "content-length");
	assert_eq!(header_key("CONTENT_length"), "content-length");
	assert_eq!(header_key("X-Forwarded_For"), "x-forwarded-for");
}

#[test]
fn the_underscore_spellings_of_the_two_framing_names_are_refused() {
	assert!(underscored_framing("Content_Length"));
	assert!(underscored_framing("CONTENT_length"));
	assert!(underscored_framing("Transfer_Encoding"));
	assert!(underscored_framing("transfer_encoding"));
}

#[test]
fn the_hyphen_spellings_of_the_framing_names_are_not_refused() {
	for name in [
		"Content-Length",
		"CONTENT-length",
		"Transfer-Encoding",
		"Host",
		"Connection",
		"Upgrade",
		"Expect",
	] {
		assert!(!underscored_framing(name), "{name:?}");
	}
}

#[test]
fn an_underscore_spelling_of_a_name_without_a_hyphen_is_not_framing() {
	// `_` reads as `-`, and none of these four names has a hyphen, so no spelling with `_` is one of them.
	for name in ["Ho_st", "Connection_", "Upgrade_", "EXPECT_"] {
		assert!(!underscored_framing(name), "{name:?}");
	}
}

#[test]
fn an_ordinary_underscore_header_is_not_framing() {
	assert!(!underscored_framing("X_Request_Id"));
}
