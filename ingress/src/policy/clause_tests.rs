use super::*;

#[test]
fn a_header_name_is_lowercased_and_the_value_kept() {
	assert_eq!(
		parse("header=Origin:null"),
		Ok(Clause::Header {
			name: "origin".to_string(),
			value: Some("null".to_string())
		})
	);
}

#[test]
fn lists_flags_and_forms() {
	assert_eq!(
		parse("segment=.git,.svn"),
		Ok(Clause::Path(
			PathTest::Segment,
			vec![".git".to_string(), ".svn".to_string()]
		))
	);
	assert_eq!(parse("upgrade"), Ok(Clause::Upgrade));
	assert_eq!(
		parse("form=dot-segment"),
		Ok(Clause::Form(Form::DotSegment))
	);
	assert_eq!(
		parse("prefix=@uploads"),
		Ok(Clause::Path(PathTest::Prefix, vec!["@uploads".to_string()]))
	);
	assert!(parse("suffix=.map").is_ok());
	assert_eq!(
		parse("form=trailing-dot-space"),
		Ok(Clause::Form(Form::TrailingDotSpace))
	);
}

#[test]
fn a_value_and_a_list_have_bounds() {
	let long = |n: usize| "a".repeat(n);
	for word in [
		format!("segment={}", long(256)),
		format!("header=x:{}", long(256)),
	] {
		assert!(parse(&word).is_ok(), "{word}");
	}
	for word in [
		format!("segment={}", long(257)),
		format!("header=x:{}", long(257)),
		"segment=\u{e9}".to_string(),
		"header=x:\u{e9}".to_string(),
	] {
		assert_eq!(parse(&word), Err("not a valid value"), "{word}");
	}
	let list = |n: usize| format!("segment={}", vec!["a"; n].join(","));
	assert!(parse(&list(32)).is_ok());
	assert_eq!(parse(&list(33)), Err("too many values on one line"));
}

#[test]
fn what_is_refused() {
	for (word, reason) in [
		("form=nope", "unknown path form"),
		("color=red", "unknown clause"),
		("chunky", "unknown clause"),
		("prefix=", "a clause value is empty"),
		("segment=a,,b", "a clause value is empty"),
		("prefix=a", "a path value starts with /"),
		("prefix=@A", "not a valid set name"),
		("header=a(b", "not a header name"),
		("header=a:", "a clause value is empty"),
	] {
		assert_eq!(parse(word), Err(reason), "{word}");
	}
}

#[test]
fn a_method_list_keeps_each_token_it_names() {
	assert_eq!(
		parse("method=GET,post"),
		Ok(Clause::Method(vec!["GET".to_string(), "post".to_string()]))
	);
}

#[test]
fn a_header_name_of_257_bytes_is_not_a_header_name() {
	let word = format!("header={}", "a".repeat(257));
	assert_eq!(parse(&word), Err("not a header name"));
}

#[test]
fn a_header_value_keeps_every_later_colon_and_equals_sign() {
	assert_eq!(
		parse("header=Referer:https://a.example:8443"),
		Ok(Clause::Header {
			name: "referer".to_string(),
			value: Some("https://a.example:8443".to_string())
		})
	);
	assert_eq!(
		parse("header=X-Token:a=b"),
		Ok(Clause::Header {
			name: "x-token".to_string(),
			value: Some("a=b".to_string())
		})
	);
}

#[test]
fn a_header_named_without_a_value_is_presence_only() {
	assert_eq!(
		parse("header=Host"),
		Ok(Clause::Header {
			name: "host".to_string(),
			value: None
		})
	);
}

#[test]
fn the_segment_and_last_keys_are_each_their_own_path_test() {
	assert_eq!(
		parse("segment-prefix=.git"),
		Ok(Clause::Path(
			PathTest::SegmentPrefix,
			vec![".git".to_string()]
		))
	);
	assert_eq!(
		parse("segment-suffix=.bak"),
		Ok(Clause::Path(
			PathTest::SegmentSuffix,
			vec![".bak".to_string()]
		))
	);
	assert_eq!(
		parse("segment-contains=.PHP."),
		Ok(Clause::Path(
			PathTest::SegmentContains,
			vec![".php.".to_string()]
		))
	);
	assert_eq!(
		parse("last=index.php"),
		Ok(Clause::Path(PathTest::Last, vec!["index.php".to_string()]))
	);
}

#[test]
fn each_form_key_names_its_own_form() {
	assert_eq!(
		parse("form=double-slash"),
		Ok(Clause::Form(Form::DoubleSlash))
	);
	assert_eq!(
		parse("form=encoded-separator"),
		Ok(Clause::Form(Form::EncodedSeparator))
	);
	assert_eq!(
		parse("form=double-encoding"),
		Ok(Clause::Form(Form::DoubleEncoding))
	);
	assert_eq!(
		parse("form=encoded-control"),
		Ok(Clause::Form(Form::EncodedControl))
	);
}

#[test]
fn a_header_or_method_with_nothing_in_it_is_refused() {
	assert_eq!(parse("header="), Err("not a header name"));
	assert_eq!(parse("header=:x"), Err("not a header name"));
	assert_eq!(parse("method="), Err("a clause value is empty"));
	assert_eq!(parse("method=G(T"), Err("not a method"));
}

#[test]
fn a_list_with_an_empty_item_or_a_second_bad_root_value_is_refused() {
	assert_eq!(parse("segment=.git,"), Err("a clause value is empty"));
	assert_eq!(parse("prefix=/a,b"), Err("a path value starts with /"));
}

#[test]
fn a_set_name_is_at_most_32_lowercase_letters() {
	assert!(parse(&format!("prefix=@{}", "a".repeat(32))).is_ok());
	assert_eq!(
		parse(&format!("prefix=@{}", "a".repeat(33))),
		Err("not a valid set name")
	);
	assert!(parse("prefix=@my_set").is_err());
}

/// The `path` key is the path test that compares the whole path, and its value is stored in lower case.
#[test]
fn the_path_key_is_the_whole_path_test_with_its_value_in_lower_case() {
	assert_eq!(
		parse("path=/admin"),
		Ok(Clause::Path(PathTest::Path, vec!["/admin".to_string()]))
	);
	assert_eq!(
		parse("path=/Admin"),
		Ok(Clause::Path(PathTest::Path, vec!["/admin".to_string()]))
	);
}

/// A segment value written in upper case is stored in lower case, the form the judge compares.
#[test]
fn a_segment_value_is_stored_in_lower_case() {
	assert_eq!(
		parse("segment=.GIT"),
		Ok(Clause::Path(PathTest::Segment, vec![".git".to_string()]))
	);
}
