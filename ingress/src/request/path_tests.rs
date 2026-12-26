use super::*;

fn ok(target: &str) -> Target {
	parse(target).unwrap()
}

#[test]
fn the_two_readings_of_a_path() {
	let t = ok("/a%2e%2e/b");
	assert_eq!(t.decoded, b"/a../b");
	assert!(!t.has(Form::DotSegment));
	let t = ok("/a/%2e%2E/b?x=1");
	assert_eq!(t.normal, b"/b");
	assert!(t.has(Form::DotSegment));
	assert_eq!(t.agreed(), None);
	assert_eq!(ok("/a/b/").agreed(), Some(&b"/a/b/"[..]));
}

#[test]
fn the_hex_case_of_an_escape_does_not_matter() {
	for target in ["/%2Flogin", "/%2flogin", "/a%5cb", "/a%5Cb"] {
		assert!(ok(target).has(Form::EncodedSeparator), "{target}");
	}
	// The decoded path is `//login`, and a form holds on the decoded path: `double-slash` holds (it did not before the
	// forms were read from the readings, which is a deliberate change of meaning for encoded slashes).
	assert!(ok("/%2Flogin").has(Form::DoubleSlash));
	assert_eq!(ok("/%2Flogin").normal, b"/login");
	assert!(ok("/%252e%252e/x").has(Form::DoubleEncoding));
	assert!(!ok("/100%25").has(Form::DoubleEncoding));
	assert!(ok("/a%0Ab").has(Form::EncodedControl));
	assert!(!ok("/a%20b").has(Form::EncodedControl));
}

#[test]
fn a_second_layer_of_encoding_is_double_encoding() {
	for target in [
		"/%252e",
		"/%252E",
		"/%25%32%65",
		"/%25%32e",
		"/%252%65",
		"/a/%25%32%66b",
	] {
		assert!(ok(target).has(Form::DoubleEncoding), "{target}");
	}
	assert!(!ok("/%25%32%66b").has(Form::EncodedSeparator));
}

#[test]
fn a_literal_percent_sign_is_not_double_encoding() {
	assert!(!ok("/100%25").has(Form::DoubleEncoding));
	assert_eq!(ok("/100%25").decoded, b"/100%");
	assert!(!ok("/%2e").has(Form::DoubleEncoding));
	assert!(!ok("/a%25zz").has(Form::DoubleEncoding));
	assert_eq!(ok("/a%25zz").decoded, b"/a%zz");
}

#[test]
fn a_segment_is_named_by_what_precedes_the_semicolon() {
	let views = ok("/a;b.php").views();
	assert!(views.contains(&b"/a".to_vec()));
	assert!(ok("/x/%2e%2E;y").has(Form::DotSegment));
	assert!(ok("/x/..;/y").views().contains(&b"/y".to_vec()));
	assert!(ok("/a;p%5Cb").views().contains(&b"/a/b".to_vec()));
	assert!(ok("/a%5C..%5Cb").has(Form::DotSegment));
}

#[test]
fn a_dot_segment_hidden_by_a_parameter_and_a_backslash_is_seen() {
	assert!(ok("/x;%5C..;/admin").views().contains(&b"/admin".to_vec()));
	assert!(ok("/;x%5Cadmin").views().contains(&b"/admin".to_vec()));
	assert!(ok("/a;p/../admin").views().contains(&b"/admin".to_vec()));
}

#[test]
fn the_views_of_a_path_with_a_parameter_before_dot_dot() {
	let views = ok("/a/..;x/admin").views();
	assert_eq!(
		views,
		vec![
			b"/a/..;x/admin".to_vec(),
			b"/a/../admin".to_vec(),
			b"/a//admin".to_vec(),
			b"/admin".to_vec(),
			b"/a/admin".to_vec(),
		]
	);
}

#[test]
fn the_views_stay_under_the_bound() {
	// The largest closure found while searching short and random paths: 65 readings (it was 10 before the steps of the
	// closure were the full set: the ignorable bytes anywhere, the collapse, the trailing steps and the slash-only walk).
	let worst = ok("/;.;;%5C.a%5Ca%5C/.;//%5C../;%5C.;%5C./;.;.%5C/;a/");
	assert_eq!(worst.views().len(), 65);
	assert!(worst.views().len() <= MAX_VIEWS);
	assert!(ok("/a;b/c;d/e;f").views().len() <= MAX_VIEWS);
}

#[test]
fn the_bound_refuses_a_list_that_is_too_long() {
	assert!(closure(&[b"/a;b".as_slice()], 1, usize::MAX).is_none());
	assert_eq!(
		closure(&[b"/a;b".as_slice()], 2, usize::MAX).map(|c| c.readings.len()),
		Some(2)
	);
	assert!(closure(&[b"".as_slice()], 1, usize::MAX).is_some_and(|c| c.readings.is_empty()));
}

#[test]
fn a_plain_path_has_one_view() {
	assert_eq!(ok("/admin").views(), vec![b"/admin".to_vec()]);
}

#[test]
fn a_trailing_dot_or_space_is_seen_in_any_segment() {
	for target in ["/a.", "/a%20", "/.git./c", "/app.js.map.", "/app.js.map%20"] {
		assert!(ok(target).has(Form::TrailingDotSpace), "{target}");
	}
	for target in ["/a.b", "/a/.", "/a/..", "/.well-known/x"] {
		assert!(!ok(target).has(Form::TrailingDotSpace), "{target}");
	}
}

#[test]
fn what_a_target_may_not_hold() {
	for target in [
		"/%", "/%4", "/%zz", "/a b", "/a\\b", "/a#b", "/a\"b", "/a<b", "/a?x#y",
	] {
		assert_eq!(
			parse(target),
			Err(Refusal::new("core.malformed", 400)),
			"{target}"
		);
	}
	for target in ["http://x/", "a:443", "x"] {
		assert_eq!(
			parse(target),
			Err(Refusal::new("core.target", 400)),
			"{target}"
		);
	}
	assert!(ok("*").views().is_empty());
}

#[test]
fn a_query_name_given_twice() {
	for query in [
		"a=1&a=2",
		"a%5B%5D=1&a[]=2",
		"a+b=1&a%20b=2",
		"a=%zz&a=1",
		"a&a",
		"a=1;a=2",
		"a=1&a%3D2",
		"a%3D1&a=2",
		"a=1&%61=2",
	] {
		assert!(ok(&format!("/x?{query}")).repeated_query(), "{query}");
	}
	for query in [
		"a=1&b=2",
		"a=1;b=2",
		"note=a;b",
		"A=1&a=2",
		"a",
		"",
		"a=%zz&b=1",
		"a=100%",
		"&&",
	] {
		assert!(!ok(&format!("/x?{query}")).repeated_query(), "{query}");
	}
}

#[test]
fn a_plain_query_name_and_a_bracketed_name_of_it_repeat() {
	for query in [
		"a=1&a[]=2",
		"a[]=1&a=2",
		"a=1&a[0]=2",
		"a=1&a%5b%5d=2",
		"a=1&a[]",
		"a[]=1;a=2",
	] {
		assert!(ok(&format!("/x?{query}")).repeated_query(), "{query}");
	}
}

#[test]
fn two_bracketed_names_repeat_only_when_their_whole_text_is_equal() {
	for query in ["a[x]=1&a[y]=2", "a[0]=1&a[1]=2", "ab=1&a[]=2", "[]=1&a=2"] {
		assert!(!ok(&format!("/x?{query}")).repeated_query(), "{query}");
	}
	assert!(ok("/x?a[]=1&a[]=2").repeated_query());
}

#[test]
fn an_escaped_semicolon_in_a_value_is_not_a_separator() {
	assert!(!ok("/x?a=1%3Ba=2").repeated_query());
}

#[test]
fn an_empty_query_after_the_question_mark_is_kept() {
	assert_eq!(ok("/x?").query, Some(String::new()));
}

#[test]
fn a_query_name_repeated_after_percent_decoding_is_seen() {
	assert!(ok("/x?a%62=1&ab=2").repeated_query());
}

#[test]
fn a_query_name_given_three_times_is_seen() {
	assert!(ok("/x?a=1&a=2&a=3").repeated_query());
}

#[test]
fn a_raw_non_ascii_target_is_malformed() {
	assert_eq!(parse("/café"), Err(Refusal::new("core.malformed", 400)));
}

#[test]
fn a_trailing_dot_dot_directory_resolves_against_its_parent() {
	let t = ok("/a/b/..");
	assert_eq!(t.normal, b"/a/");
	assert_eq!(t.decoded, b"/a/b/..");
	assert_eq!(t.agreed(), None);
}

#[test]
fn a_del_byte_counts_as_an_encoded_control() {
	assert!(ok("/a%7f").has(Form::EncodedControl));
}

/// The rule of the refusal `parse` gives `target`; panics when it accepts it.
fn refused_by(target: &str) -> String {
	match parse(target) {
		Err(refusal) => refusal.rule,
		Ok(_) => panic!("{target} was accepted"),
	}
}

#[test]
fn a_nul_at_any_position_of_the_path_is_refused_as_malformed() {
	for target in [
		"/a%00b",
		"/a%00/b",
		"/a/%00b",
		"/a%00/index.php",
		"/a%00?x=1",
	] {
		assert_eq!(refused_by(target), "core.malformed", "{target}");
	}
}

#[test]
fn a_double_encoded_nul_decodes_once_to_the_text_and_is_kept() {
	let got = ok("/a%2500b");
	assert_eq!(got.decoded, b"/a%00b");
	assert_eq!(got.normal, b"/a%00b");
	assert!(!got.has(Form::EncodedControl));
}

#[test]
fn a_nul_in_the_query_is_not_refused_by_the_path_parser() {
	let got = ok("/x?a=%00");
	assert_eq!(got.query.as_deref(), Some("a=%00"));
	assert_eq!(got.decoded, b"/x");
}

#[test]
fn a_path_that_climbs_above_the_root_normalises_to_the_root() {
	let t = ok("/../admin");
	assert_eq!(t.normal, b"/admin");
	assert!(t.has(Form::DotSegment));
	assert_eq!(t.agreed(), None);
	assert_eq!(ok("/a/../../b").normal, b"/b");
}

#[test]
fn a_segment_loses_trailing_dots_spaces_and_control_bytes() {
	assert_eq!(trimmed_segment(b"index.php. "), b"index.php");
	assert_eq!(trimmed_segment(b"a\x7f."), b"a");
	assert_eq!(trimmed_segment(b"..."), b"");
	assert_eq!(trimmed_segment(b"a.b"), b"a.b");
}

#[test]
fn a_backslash_path_is_read_as_a_slash_and_is_not_agreed() {
	let t = ok("/a%5Cb");
	assert_eq!(t.decoded, b"/a\\b");
	assert_eq!(t.normal, b"/a/b");
	assert_eq!(t.agreed(), None);
}

#[test]
fn a_query_name_is_compared_after_decoding_and_case_matters() {
	assert!(ok("/x?a%zz=1&a%zz=2").repeated_query());
	assert!(!ok("/x?A=1&a=2").repeated_query());
}

#[test]
fn a_space_in_the_query_is_malformed_and_a_plus_is_not() {
	assert_eq!(parse("/x?a=b c"), Err(Refusal::new("core.malformed", 400)));
	assert_eq!(ok("/x?a=b+c").query.as_deref(), Some("a=b+c"));
}

#[test]
fn the_raw_path_is_the_path_without_the_query() {
	let t = ok("/a?b=c");
	assert_eq!(t.raw_path, "/a");
	assert_eq!(t.query.as_deref(), Some("b=c"));
}
