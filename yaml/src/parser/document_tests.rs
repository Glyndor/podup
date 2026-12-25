//! The documents of a stream, read as events: the empty ones, their directives,
//! and the directives that are refused.

use crate::limits::Limits;
use crate::parser::dump;

#[rustfmt::skip]
const DOCUMENTS: &[(&str, &str, &[&str])] = &[
	("D01", "", &["+STR 0:0:0-0:0:0", "-STR 0:0:0-0:0:0"]),
	("D02", "# c\n", &["+STR 0:0:0-0:0:0", "-STR 1:0:4-1:0:4"]),
	("D03", "---\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"\" p 1:0:4-1:0:4", "-DOC 1:0:4-1:0:4", "-STR 1:0:4-1:0:4"]),
	("D04", "---", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"\" p 1:0:3-1:0:3", "-DOC 1:0:3-1:0:3", "-STR 1:0:3-1:0:3"]),
	("D05", "--- \n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"\" p 1:0:5-1:0:5", "-DOC 1:0:5-1:0:5", "+DOC --- 1:0:5-1:3:8", "=VAL Plain \"\" p 2:0:9-2:0:9", "-DOC 2:0:9-2:0:9", "-STR 2:0:9-2:0:9"]),
	("D06", "---\n...\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"\" p 1:0:4-1:0:4", "-DOC ... 1:0:4-1:3:7", "-STR 2:0:8-2:0:8"]),
	("D07", "---\n...\n...\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"\" p 1:0:4-1:0:4", "-DOC ... 1:0:4-1:3:7", "-STR 3:0:12-3:0:12"]),
	("D08", "---\n...\n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"\" p 1:0:4-1:0:4", "-DOC ... 1:0:4-1:3:7", "+DOC --- 2:0:8-2:3:11", "=VAL Plain \"\" p 3:0:12-3:0:12", "-DOC 3:0:12-3:0:12", "-STR 3:0:12-3:0:12"]),
	("D09", "%YAML 1.1\n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- %YAML 1.1 0:0:0-1:3:13", "=VAL Plain \"\" p 2:0:14-2:0:14", "-DOC 2:0:14-2:0:14", "-STR 2:0:14-2:0:14"]),
	("D10", "%YAML 1.2\n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- %YAML 1.2 0:0:0-1:3:13", "=VAL Plain \"\" p 2:0:14-2:0:14", "-DOC 2:0:14-2:0:14", "-STR 2:0:14-2:0:14"]),
	("D11", "%TAG !e! x:\n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !e! x: 0:0:0-1:3:15", "=VAL Plain \"\" p 2:0:16-2:0:16", "-DOC 2:0:16-2:0:16", "-STR 2:0:16-2:0:16"]),
	("D12", "%YAML 1.2\n%TAG !e! x:\n%TAG !f! y:\n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- %YAML 1.2 %TAG !e! x: %TAG !f! y: 0:0:0-3:3:37", "=VAL Plain \"\" p 4:0:38-4:0:38", "-DOC 4:0:38-4:0:38", "-STR 4:0:38-4:0:38"]),
	("D13", "%TAG !! z:\n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !! z: 0:0:0-1:3:14", "=VAL Plain \"\" p 2:0:15-2:0:15", "-DOC 2:0:15-2:0:15", "-STR 2:0:15-2:0:15"]),
	("D14", "%TAG ! z:\n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG ! z: 0:0:0-1:3:13", "=VAL Plain \"\" p 2:0:14-2:0:14", "-DOC 2:0:14-2:0:14", "-STR 2:0:14-2:0:14"]),
	("D15", "%TAG !e! x:\n---\n...\n%TAG !e! y:\n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !e! x: 0:0:0-1:3:15", "=VAL Plain \"\" p 2:0:16-2:0:16", "-DOC ... 2:0:16-2:3:19", "+DOC --- %TAG !e! y: 3:0:20-4:3:35", "=VAL Plain \"\" p 5:0:36-5:0:36", "-DOC 5:0:36-5:0:36", "-STR 5:0:36-5:0:36"]),
	("D16", "---\n%TAG !e! x:\n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"\" p 1:0:4-1:0:4", "-DOC 1:0:4-1:0:4", "+DOC --- %TAG !e! x: 1:0:4-2:3:19", "=VAL Plain \"\" p 3:0:20-3:0:20", "-DOC 3:0:20-3:0:20", "-STR 3:0:20-3:0:20"]),
	("D17", "---\n%YAML 1.1\n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"\" p 1:0:4-1:0:4", "-DOC 1:0:4-1:0:4", "+DOC --- %YAML 1.1 1:0:4-2:3:17", "=VAL Plain \"\" p 3:0:18-3:0:18", "-DOC 3:0:18-3:0:18", "-STR 3:0:18-3:0:18"]),
];

#[rustfmt::skip]
const REFUSED: &[(&str, &str, &[&str])] = &[
	("X01", "%YAML 1.2\n", &["+STR 0:0:0-0:0:0", "ERR did not find expected <document start> at line 2 column 1 @10"]),
	("X02", "%YAML 1.2\n...\n", &["+STR 0:0:0-0:0:0", "ERR did not find expected <document start> at line 2 column 1 @10"]),
	("X03", "%TAG !e! x:\n", &["+STR 0:0:0-0:0:0", "ERR did not find expected <document start> at line 2 column 1 @12"]),
	("X04", "---\n%YAML 1.1\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"\" p 1:0:4-1:0:4", "-DOC 1:0:4-1:0:4", "ERR did not find expected <document start> at line 3 column 1 @14"]),
	("X05", "%YAML 1.1\n%YAML 1.1\n---\n", &["+STR 0:0:0-0:0:0", "ERR found duplicate %YAML directive at line 2 column 1 @10"]),
	("X06", "%YAML 1.1\n%YAML 9.9\n---\n", &["+STR 0:0:0-0:0:0", "ERR found duplicate %YAML directive at line 2 column 1 @10"]),
	("X07", "%YAML 1.3\n---\n", &["+STR 0:0:0-0:0:0", "ERR found incompatible YAML document @0"]),
	("X08", "%YAML 1.0\n---\n", &["+STR 0:0:0-0:0:0", "ERR found incompatible YAML document @0"]),
	("X09", "%YAML 2.1\n---\n", &["+STR 0:0:0-0:0:0", "ERR found incompatible YAML document @0"]),
	("X10", "%YAML 0.1\n---\n", &["+STR 0:0:0-0:0:0", "ERR found incompatible YAML document @0"]),
	("X11", "---\n...\n%YAML 3.0\n---\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"\" p 1:0:4-1:0:4", "-DOC ... 1:0:4-1:3:7", "ERR found incompatible YAML document at line 3 column 1 @8"]),
	("X12", "%TAG !e! a\n%TAG !e! b\n---\n", &["+STR 0:0:0-0:0:0", "ERR found duplicate %TAG directive at line 2 column 1 @11"]),
	("X13", "%TAG !! a\n%TAG !! b\n---\n", &["+STR 0:0:0-0:0:0", "ERR found duplicate %TAG directive at line 2 column 1 @10"]),
	("X14", "%TAG ! a\n%TAG ! b\n---\n", &["+STR 0:0:0-0:0:0", "ERR found duplicate %TAG directive at line 2 column 1 @9"]),
];

#[test]
fn documents() {
	for (name, input, expected) in DOCUMENTS {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

#[test]
fn refused() {
	for (name, input, expected) in REFUSED {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

/// Rows of the reviewers' list. Each expected value is what the reference and
/// the library in use give; the comments say where the reviewer's reading differed.
#[rustfmt::skip]
const CASES: &[(&str, &str, &[&str])] = &[
	// Content after `...` with no `---`: the second document must start, and the
	// library refuses at the same place (line 3 column 1, index 9).
	("C01", "a: 1\n...\nb: 2\n", &["+STR 0:0:0-0:0:0", "+DOC 0:0:0-0:0:0", "+MAP 0:0:0-0:0:0", "=VAL Plain \"a\" p 0:0:0-0:1:1", "=VAL Plain \"1\" p 0:3:3-0:4:4", "-MAP 1:0:5-1:0:5", "-DOC ... 1:0:5-1:3:8", "ERR did not find expected <document start> at line 3 column 1 @9"]),
	// A block mapping on the `---` line is refused, not read: the scanner has no
	// simple key there. The reviewer expected a mapping starting at 0:4; both the
	// reference and the library refuse at line 1 column 6.
	("C02", "--- a: 1\n", &["+STR 0:0:0-0:0:0", "+DOC --- 0:0:0-0:3:3", "=VAL Plain \"a\" p 0:4:4-0:5:5", "ERR mapping values are not allowed in this context at line 1 column 6 @5"]),
	// The version is per document: the second document shows 1.2, with no error.
	("C03", "%YAML 1.1\n---\na\n...\n%YAML 1.2\n---\nb\n", &["+STR 0:0:0-0:0:0", "+DOC --- %YAML 1.1 0:0:0-1:3:13", "=VAL Plain \"a\" p 2:0:14-2:1:15", "-DOC ... 3:0:16-3:3:19", "+DOC --- %YAML 1.2 4:0:20-5:3:33", "=VAL Plain \"b\" p 6:0:34-6:1:35", "-DOC 7:0:36-7:0:36", "-STR 7:0:36-7:0:36"]),
	// A %TAG before the %YAML is read in any order; the tag is the declared prefix
	// and the suffix.
	("C04", "%TAG !e! x:\n%YAML 1.2\n---\n!e!a 1\n", &["+STR 0:0:0-0:0:0", "+DOC --- %YAML 1.2 %TAG !e! x: 0:0:0-2:3:25", "=VAL <x:a> Plain \"1\" 3:0:26-3:6:32", "-DOC 4:0:33-4:0:33", "-STR 4:0:33-4:0:33"]),
];

#[test]
fn cases() {
	for (name, input, expected) in CASES {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}

/// The library's own refusal of C02, read from the library: its text and its place.
#[test]
fn c02_is_refused_where_the_library_refuses() {
	let error = yaml_serde::from_str::<yaml_serde::Value>("--- a: 1\n")
		.expect_err("the library refuses the input");
	let at = error.location().expect("a place");
	assert_eq!(
		(error.to_string(), at.index()),
		(
			"mapping values are not allowed in this context at line 1 column 6".to_owned(),
			5
		)
	);
}

/// Rows of the reviewers' rounds 5 (deduplicated): each expected value is what
/// our parser gives and what the library in use gives, where it shows one.
#[rustfmt::skip]
const ROUND5: &[(&str, &str, &[&str])] = &[
	("R5-00", "%TAG !e! x:\n---\n!e!a b\n...\n---\n!e!a c\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !e! x: 0:0:0-1:3:15", "=VAL <x:a> Plain \"b\" 2:0:16-2:6:22", "-DOC ... 3:0:23-3:3:26", "+DOC --- 4:0:27-4:3:30", "ERR found undefined tag handle at line 6 column 1, while parsing a node @31"]),
	("R5-07", "%TAG !e! %FF:\n---\n!e!a 1\n", &["+STR 0:0:0-0:0:0", "ERR found an incorrect leading UTF-8 octet at line 1 column 10, while parsing a %TAG directive @9"]),
	("R5-12", "%TAG !e! x:\n---\n!e!a b\n...\n--- !!str c\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !e! x: 0:0:0-1:3:15", "=VAL <x:a> Plain \"b\" 2:0:16-2:6:22", "-DOC ... 3:0:23-3:3:26", "+DOC --- 4:0:27-4:3:30", "=VAL <tag:yaml.org,2002:str> Plain \"c\" 4:4:31-4:11:38", "-DOC 5:0:39-5:0:39", "-STR 5:0:39-5:0:39"]),
	("R5-29", "%TAG !! z:\n---\n!!str a\n...\n---\n!!str b\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !! z: 0:0:0-1:3:14", "=VAL <z:str> Plain \"a\" 2:0:15-2:7:22", "-DOC ... 3:0:23-3:3:26", "+DOC --- 4:0:27-4:3:30", "=VAL <tag:yaml.org,2002:str> Plain \"b\" 5:0:31-5:7:38", "-DOC 6:0:39-6:0:39", "-STR 6:0:39-6:0:39"]),
	("R5-50", "%TAG !! z:\n%TAG ! y:\n---\na\n...\n---\n!!str b\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !! z: %TAG ! y: 0:0:0-2:3:24", "=VAL Plain \"a\" p 3:0:25-3:1:26", "-DOC ... 4:0:27-4:3:30", "+DOC --- 5:0:31-5:3:34", "=VAL <tag:yaml.org,2002:str> Plain \"b\" 6:0:35-6:7:42", "-DOC 7:0:43-7:0:43", "-STR 7:0:43-7:0:43"]),
	("R5-51", "%TAG !e! %C3%A9:\n---\n!e!a 1\n", &["+STR 0:0:0-0:0:0", "+DOC --- %TAG !e! é: 0:0:0-1:3:20", "=VAL <é:a> Plain \"1\" 2:0:21-2:6:27", "-DOC 3:0:28-3:0:28", "-STR 3:0:28-3:0:28"]),
];

#[test]
fn round5() {
	for (name, input, expected) in ROUND5 {
		assert_eq!(dump(input, Limits::default()), *expected, "{name}");
	}
}
