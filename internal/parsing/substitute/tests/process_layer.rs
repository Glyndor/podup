use super::*;

fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
	pairs
		.iter()
		.map(|(k, v)| (OsString::from(k), OsString::from(v)))
		.collect()
}

fn layer(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
	pairs
		.iter()
		.map(|(k, v)| (k.to_string(), v.to_string()))
		.collect()
}

/// Under the Windows rule a `.env` name that differs only in case from a
/// process name is dropped: one variable, the process value.
#[test]
fn a_dotenv_name_in_another_case_yields_to_the_process_name() {
	let vars = vars_from(
		env(&[("MyVar", "process")]),
		layer(&[("MYVAR", "dotenv")]),
		true,
	);
	assert_eq!(vars.len(), 1);
	assert_eq!(vars.get("MyVar").map(String::as_str), Some("process"));
}

/// Without the Windows rule the two spellings are different names, so both
/// stay and each keeps its own value.
#[test]
fn a_dotenv_name_in_another_case_is_kept_when_case_is_significant() {
	let vars = vars_from(
		env(&[("MyVar", "process")]),
		layer(&[("MYVAR", "dotenv")]),
		false,
	);
	assert_eq!(vars.get("MyVar").map(String::as_str), Some("process"));
	assert_eq!(vars.get("MYVAR").map(String::as_str), Some("dotenv"));
}

/// A byte sequence that is not UTF-8 on every platform.
fn not_utf8() -> OsString {
	#[cfg(unix)]
	{
		use std::os::unix::ffi::OsStringExt;
		OsString::from_vec(vec![0xff])
	}
	#[cfg(windows)]
	{
		use std::os::windows::ffi::OsStringExt;
		OsString::from_wide(&[0xD800])
	}
}

/// A process variable whose value is not UTF-8 is left out; the others stay.
#[test]
fn a_process_value_that_is_not_utf8_is_dropped_and_the_rest_kept() {
	let vars = text_vars(vec![
		(OsString::from("GOOD"), OsString::from("1")),
		(OsString::from("BAD"), not_utf8()),
	]);
	assert_eq!(vars.get("GOOD").map(String::as_str), Some("1"));
	assert!(!vars.contains_key("BAD"));
	assert_eq!(vars.len(), 1);
}

/// A process name that is not UTF-8 is left out as well.
#[test]
fn a_process_name_that_is_not_utf8_is_dropped() {
	let mut key = OsString::from("BAD");
	key.push(not_utf8());
	let vars = text_vars(vec![
		(key, OsString::from("1")),
		(OsString::from("GOOD"), OsString::from("2")),
	]);
	assert_eq!(vars.len(), 1);
	assert_eq!(vars.get("GOOD").map(String::as_str), Some("2"));
}

/// The same spelling in the process and in `.env`, without the Windows rule:
/// the process value wins and the name is kept once.
#[test]
fn the_same_spelling_in_the_process_and_a_dotenv_keeps_the_process_value() {
	let vars = vars_from(
		env(&[("MyVar", "process")]),
		layer(&[("MyVar", "dotenv")]),
		false,
	);
	assert_eq!(vars.len(), 1);
	assert_eq!(vars.get("MyVar").map(String::as_str), Some("process"));
}

/// A process value that is not UTF-8 is dropped before the `.env` is read, so
/// the `.env` value of the same name is used. No warning is printed: the user
/// gets the file's value without being told the process value was ignored.
#[test]
fn a_process_value_that_is_not_utf8_lets_the_dotenv_value_through_silently() {
	let vars = vars_from(
		vec![(OsString::from("BAD"), not_utf8())],
		layer(&[("BAD", "dotenv")]),
		false,
	);
	assert_eq!(vars.get("BAD").map(String::as_str), Some("dotenv"));
}
