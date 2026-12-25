//! Tests of the directives of the scanner: the rows of the table, the limit on
//! the version digits, and the prefixes of a document. Follows libyaml's
//! `scanner.c`; see `yaml/LICENSE-libyaml`.

use crate::limits::Limits;
use crate::scanner::{assert_old_library_agrees, dump};

/// The rows of the table: the label, the input as a Rust literal, and what
/// `dump` gives for it with the default limits.
const TABLE: &[(&str, &str, &str)] = &[
	(
		"D01",
		"%YAML 1.1\n---\nx",
		r###"StreamStart 0:0:0-0:0:0 ; VersionDirective(1,1) 0:0:0-0:9:9 ; DocumentStart 1:0:10-1:3:13 ; Scalar(Plain,"x") 2:0:14-2:1:15 ; StreamEnd 3:0:15-3:0:15"###,
	),
	(
		"D02",
		"%YAML 1.2\n---",
		r###"StreamStart 0:0:0-0:0:0 ; VersionDirective(1,2) 0:0:0-0:9:9 ; DocumentStart 1:0:10-1:3:13 ; StreamEnd 2:0:13-2:0:13"###,
	),
	(
		"D03",
		"%YAML\t001.000000002 # c\r\n---",
		r###"StreamStart 0:0:0-0:0:0 ; VersionDirective(1,2) 0:0:0-0:19:19 ; DocumentStart 1:0:25-1:3:28 ; StreamEnd 2:0:28-2:0:28"###,
	),
	(
		"D04",
		"%TAG !h! tag:x.org,2000:\n---\n!h!y z",
		r###"StreamStart 0:0:0-0:0:0 ; TagDirective("!h!","tag:x.org,2000:") 0:0:0-0:24:24 ; DocumentStart 1:0:25-1:3:28 ; Tag("!h!","y") 2:0:29-2:4:33 ; Scalar(Plain,"z") 2:5:34-2:6:35 ; StreamEnd 3:0:35-3:0:35"###,
	),
	(
		"D05",
		"%TAG ! !local-\n%TAG !! tag:y,[1]:\n---\n",
		r###"StreamStart 0:0:0-0:0:0 ; TagDirective("!","!local-") 0:0:0-0:14:14 ; TagDirective("!!","tag:y,[1]:") 1:0:15-1:18:33 ; DocumentStart 2:0:34-2:3:37 ; StreamEnd 3:0:38-3:0:38"###,
	),
	(
		"D06",
		"a\n...\n%YAML 1.1\n---\nb",
		r###"StreamStart 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; DocumentEnd 1:0:2-1:3:5 ; VersionDirective(1,1) 2:0:6-2:9:15 ; DocumentStart 3:0:16-3:3:19 ; Scalar(Plain,"b") 4:0:20-4:1:21 ; StreamEnd 5:0:21-5:0:21"###,
	),
	(
		"D07",
		"a: b\n%YAML 1.1\n",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(Plain,"b") 0:3:3-0:4:4 ; BlockEnd 1:0:5-1:0:5 ; VersionDirective(1,1) 1:0:5-1:9:14 ; StreamEnd 2:0:15-2:0:15"###,
	),
	(
		"D08",
		"%YAML 123456789.1",
		r###"StreamStart 0:0:0-0:0:0 ; VersionDirective(123456789,1) 0:0:0-0:17:17 ; StreamEnd 1:0:17-1:0:17"###,
	),
	(
		"D09",
		"%TAG !h!  %C3%A9\t#c",
		r###"StreamStart 0:0:0-0:0:0 ; TagDirective("!h!","é") 0:0:0-0:16:16 ; StreamEnd 1:0:19-1:0:19"###,
	),
	(
		"D10",
		"%TAG ! a",
		r###"StreamStart 0:0:0-0:0:0 ; TagDirective("!","a") 0:0:0-0:8:8 ; StreamEnd 1:0:8-1:0:8"###,
	),
	(
		"D11",
		"- %a",
		r###"StreamStart 0:0:0-0:0:0 ; BlockSequenceStart 0:0:0-0:0:0 ; BlockEntry 0:0:0-0:1:1 ; ERR found character that cannot start any token at line 1 column 3, while scanning for the next token @2"###,
	),
	(
		"D12",
		"a: \"%YAML\"",
		r###"StreamStart 0:0:0-0:0:0 ; BlockMappingStart 0:0:0-0:0:0 ; Key 0:0:0-0:0:0 ; Scalar(Plain,"a") 0:0:0-0:1:1 ; Value 0:1:1-0:2:2 ; Scalar(DoubleQuoted,"%YAML") 0:3:3-0:10:10 ; BlockEnd 1:0:10-1:0:10 ; StreamEnd 1:0:10-1:0:10"###,
	),
	(
		"D13",
		"%",
		r###"StreamStart 0:0:0-0:0:0 ; ERR could not find expected directive name at line 1 column 2, while scanning a directive @1"###,
	),
	(
		"D14",
		"% YAML",
		r###"StreamStart 0:0:0-0:0:0 ; ERR could not find expected directive name at line 1 column 2, while scanning a directive @1"###,
	),
	(
		"D15",
		"%YAML!",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found unexpected non-alphabetical character at line 1 column 6, while scanning a directive @5"###,
	),
	(
		"D16",
		"%FOO 1",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found unknown directive name at line 1 column 5, while scanning a directive @4"###,
	),
	(
		"D17",
		"%YAML 1.1 x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected comment or line break at line 1 column 11, while scanning a directive @10"###,
	),
	(
		"D18",
		"%YAML 1.1#c\n",
		r###"StreamStart 0:0:0-0:0:0 ; VersionDirective(1,1) 0:0:0-0:9:9 ; StreamEnd 1:0:12-1:0:12"###,
	),
	(
		"D19",
		"%YAML x",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected version number at line 1 column 7, while scanning a %YAML directive @6"###,
	),
	(
		"D20",
		"%YAML 1",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected digit or '.' character at line 1 column 8, while scanning a %YAML directive @7"###,
	),
	(
		"D21",
		"%YAML 1.",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected version number at line 1 column 9, while scanning a %YAML directive @8"###,
	),
	(
		"D22",
		"%YAML 1,1",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected digit or '.' character at line 1 column 8, while scanning a %YAML directive @7"###,
	),
	(
		"D23",
		"%YAML 1234567890.1",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found extremely long version number at line 1 column 16, while scanning a %YAML directive @15"###,
	),
	(
		"D24",
		"%YAML 1.1234567890",
		r###"StreamStart 0:0:0-0:0:0 ; ERR found extremely long version number at line 1 column 18, while scanning a %YAML directive @17"###,
	),
	(
		"D25",
		"%TAG x y",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected '!' at line 1 column 6, while scanning a tag directive @5"###,
	),
	(
		"D26",
		"%TAG !h y",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected '!' at line 1 column 8, while parsing a tag directive @7"###,
	),
	(
		"D27",
		"%TAG !h!y z",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected whitespace at line 1 column 9, while scanning a %TAG directive @8"###,
	),
	(
		"D28",
		"%TAG !h!\n",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected whitespace at line 1 column 9, while scanning a %TAG directive @8"###,
	),
	(
		"D29",
		"%TAG ! a{",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected whitespace or line break at line 1 column 9, while scanning a %TAG directive @8"###,
	),
	(
		"D30",
		"%TAG ! {",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find expected tag URI at line 1 column 8, while parsing a %TAG directive @7"###,
	),
	(
		"D31",
		"%TAG ! %zz",
		r###"StreamStart 0:0:0-0:0:0 ; ERR did not find URI escaped octet at line 1 column 8, while parsing a %TAG directive @7"###,
	),
	(
		"D32",
		"%TAG !\t!x",
		r###"StreamStart 0:0:0-0:0:0 ; TagDirective("!","!x") 0:0:0-0:9:9 ; StreamEnd 1:0:9-1:0:9"###,
	),
	(
		"D33",
		"%YAML 12345678.1",
		r###"StreamStart 0:0:0-0:0:0 ; VersionDirective(12345678,1) 0:0:0-0:16:16 ; StreamEnd 1:0:16-1:0:16"###,
	),
];

/// The rows of the table that are read as an error, and that the old library
/// answers with the same error: D13 to D17 and D19 to D31.
fn is_old_library_row(label: &str) -> bool {
	let number = label.trim_start_matches('D').parse::<usize>().unwrap_or(0);
	(13..=17).contains(&number) || (19..=31).contains(&number)
}

#[test]
fn directive_rows_are_read_as_the_table_says() {
	for (label, input, expected) in TABLE {
		assert_eq!(dump(input, Limits::default()), *expected, "row {label}");
	}
}

#[test]
fn errors_are_those_of_the_old_library() {
	for (label, input, _) in TABLE {
		if is_old_library_row(label) {
			assert_old_library_agrees(input);
		}
	}
}

#[test]
fn every_prefix_of_a_document_scans_or_fails() {
	let text = "%YAML 1.1\n%TAG !e! tag:x:\n--- &a\n- !e!b \"q\\x41\"\n- 's'\n- |+\n  t\n- {? k: [*a, v]}\n...\n";
	for (index, _) in text.char_indices() {
		let prefix = text.get(..index).unwrap_or_default();
		let out = dump(prefix, Limits::compose());
		let last = out.rsplit(" ; ").next().unwrap_or_default();
		assert!(
			last.starts_with("StreamEnd") || last.starts_with("ERR"),
			"prefix {prefix:?} gives {out}"
		);
	}
}
