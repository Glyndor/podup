//! A compose document saved as UTF-16 with a byte order mark reads the same as
//! the same document in UTF-8; anything else that is not UTF-8 is refused.

use std::path::{Path, PathBuf};

use super::{parse_file_with_env_files, parse_files_with_env_files};

const DOCUMENT: &str = "services:\n  web:\n    image: \"caf\u{e9} alpine\"\n    environment:\n      GREETING: \"\u{65e5}\u{672c} \u{1F600}\"\n";

fn utf16(text: &str, big_endian: bool) -> Vec<u8> {
	let mut out = if big_endian {
		vec![0xFE, 0xFF]
	} else {
		vec![0xFF, 0xFE]
	};
	for unit in text.encode_utf16() {
		let pair = if big_endian {
			unit.to_be_bytes()
		} else {
			unit.to_le_bytes()
		};
		out.extend_from_slice(&pair);
	}
	out
}

fn write(dir: &Path, bytes: &[u8]) -> PathBuf {
	let path = dir.join("compose.yaml");
	std::fs::write(&path, bytes).unwrap();
	path
}

/// The document as the parser resolves it, or the error text.
fn config_of(bytes: &[u8]) -> Result<String, String> {
	let dir = tempfile::tempdir().unwrap();
	let path = write(dir.path(), bytes);
	parse_file_with_env_files(&path, &[])
		.map(|file| serde_yaml::to_string(&file).unwrap())
		.map_err(|e| e.to_string())
}

#[test]
fn utf8_and_utf16_documents_resolve_to_the_same_config() {
	let utf8 = config_of(DOCUMENT.as_bytes()).expect("utf-8 parses");
	let mut marked = vec![0xEF, 0xBB, 0xBF];
	marked.extend_from_slice(DOCUMENT.as_bytes());
	assert_eq!(config_of(&marked).expect("utf-8 with mark parses"), utf8);
	assert_eq!(
		config_of(&utf16(DOCUMENT, false)).expect("utf-16 le parses"),
		utf8
	);
	assert_eq!(
		config_of(&utf16(DOCUMENT, true)).expect("utf-16 be parses"),
		utf8
	);
}

#[test]
fn an_odd_length_utf16_document_is_refused_by_name() {
	let mut bytes = utf16(DOCUMENT, false);
	bytes.push(0x0A);
	let error = config_of(&bytes).unwrap_err();
	assert!(error.contains("not valid UTF-16"), "{error}");
	assert!(error.contains("compose.yaml"), "{error}");
}

#[test]
fn a_lone_surrogate_is_refused() {
	let error = config_of(&[0xFF, 0xFE, 0x00, 0xD8, 0x61, 0x00]).unwrap_err();
	assert!(error.contains("not valid UTF-16"), "{error}");
}

#[test]
fn a_utf16_mark_alone_is_an_empty_document() {
	assert!(config_of(&[0xFF, 0xFE]).is_ok());
}

#[test]
fn a_document_in_another_encoding_is_refused_with_the_advice() {
	let error = config_of(b"services:\n  web:\n    image: caf\xe9\n").unwrap_err();
	assert!(error.contains("line 3"), "{error}");
	assert!(error.contains("save it as UTF-8"), "{error}");
}

#[test]
fn a_syntax_error_in_utf16_reports_the_line_the_editor_shows() {
	let error = config_of(&utf16("services:\n  web:\n    image: [\n", false)).unwrap_err();
	assert!(error.contains("line 4"), "{error}");
}

/// A document that does not name a `.env` reads the working directory's `.env`
/// tolerantly: one that is not UTF-8 is left out, and the document still parses.
#[test]
fn an_unreadable_env_does_not_stop_a_document_that_does_not_name_it() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::write(dir.path().join(".env"), utf16("A=1\n", false)).unwrap();
	let doc = "services:\n  web:\n    image: alpine\n";
	let file = super::parsing::parse_str_in(doc, dir.path()).expect("the document parses");
	assert_eq!(file.services["web"].image.as_deref(), Some("alpine"));
}

/// A `.env` saved with CRLF line ends gives its values without the carriage
/// return, so the interpolated image has no stray character.
#[test]
fn a_crlf_env_gives_its_values_without_the_carriage_return() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::write(dir.path().join(".env"), "TAG=3.20\r\nNAME=web\r\n").unwrap();
	let doc = "services:\n  web:\n    image: alpine:${TAG}\n    container_name: ${NAME}\n";
	let file = super::parsing::parse_str_in(doc, dir.path()).expect("the document parses");
	assert_eq!(file.services["web"].image.as_deref(), Some("alpine:3.20"));
	assert_eq!(file.services["web"].container_name.as_deref(), Some("web"));
}

/// Windows PowerShell 5.1 `>` and `Out-File` write UTF-16LE with a BOM and
/// CRLF line ends. The bytes below are that layout, built by hand.
fn powershell_51_utf16(text: &str) -> Vec<u8> {
	let crlf = text.replace('\n', "\r\n");
	utf16(&crlf, false)
}

#[test]
fn a_powershell_51_utf16_document_with_crlf_resolves_like_utf8() {
	let utf8 = config_of(DOCUMENT.as_bytes()).expect("utf-8 parses");
	let written = powershell_51_utf16(DOCUMENT);
	assert_eq!(
		&written[..2],
		&[0xFF, 0xFE],
		"the file starts with the LE mark"
	);
	assert_eq!(
		config_of(&written).expect("powershell 5.1 utf-16 parses"),
		utf8
	);
}

#[test]
fn a_powershell_51_ansi_document_is_refused_with_the_advice() {
	// `Set-Content -Encoding Default` writes Windows-1252: `é` is the byte 0xE9.
	let error = config_of(b"services:\r\n  web:\r\n    image: caf\xe9\r\n").unwrap_err();
	assert!(error.contains("line 3"), "{error}");
	assert!(error.contains("save it as UTF-8"), "{error}");
}

const MARK: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Writes each `(name, text)` into one fresh directory, every file with the
/// mark first when `marked`, and returns the resolved config of the first one
/// or the error text.
fn tree_config(files: &[(&str, &str)], marked: bool) -> Result<String, String> {
	let dir = tempfile::tempdir().unwrap();
	for (name, text) in files {
		let mut bytes = if marked { MARK.to_vec() } else { Vec::new() };
		bytes.extend_from_slice(text.as_bytes());
		std::fs::write(dir.path().join(name), bytes).unwrap();
	}
	let paths: Vec<PathBuf> = files
		.iter()
		.map(|(name, _)| dir.path().join(name))
		.collect();
	parse_files_with_env_files(&paths, &[])
		.map(|file| serde_yaml::to_string(&file).unwrap())
		.map_err(|e| e.to_string())
}

/// Asserts that the document resolves the same with and without the mark.
fn assert_same_with_and_without_mark(files: &[(&str, &str)]) {
	let plain = tree_config(files, false);
	assert!(plain.is_ok(), "without the mark: {plain:?}");
	assert_eq!(tree_config(files, true), plain);
}

#[test]
fn every_top_level_key_order_resolves_the_same_with_the_mark() {
	let service = "services:\n  app:\n    image: docker.io/library/alpine:3.22\n";
	let name = "name: demo\n";
	let version = "version: \"3.9\"\n";
	let extension = "x-a: {}\n";
	let documents = [
		service.to_string(),
		format!("{name}{service}"),
		format!("{service}{name}"),
		format!("{version}{service}"),
		format!("{extension}{service}"),
	];
	for text in &documents {
		assert_same_with_and_without_mark(&[("compose.yaml", text)]);
	}
}

#[test]
fn a_crlf_document_resolves_the_same_with_the_mark() {
	let crlf = DOCUMENT.replace('\n', "\r\n");
	assert_same_with_and_without_mark(&[("compose.yaml", &crlf)]);
}

#[test]
fn a_comment_or_a_document_start_line_before_the_services_resolves_the_same() {
	let commented = format!("# generated by a tool\n{DOCUMENT}");
	assert_same_with_and_without_mark(&[("compose.yaml", &commented)]);
	let started = format!("---\n{DOCUMENT}");
	assert_same_with_and_without_mark(&[("compose.yaml", &started)]);
}

#[test]
fn several_files_resolve_the_same_with_the_mark() {
	let base = DOCUMENT;
	let override_text = "services:\n  web:\n    environment:\n      EXTRA: \"1\"\n";
	assert_same_with_and_without_mark(&[("compose.yaml", base), ("override.yaml", override_text)]);
}

#[test]
fn an_include_resolves_the_same_with_the_mark() {
	let main = "include:\n  - other.yaml\nservices:\n  web:\n    image: alpine\n";
	let other = "services:\n  db:\n    image: postgres\n";
	assert_same_with_and_without_mark(&[("compose.yaml", main), ("other.yaml", other)]);
}

#[test]
fn an_extends_resolves_the_same_with_the_mark() {
	let main = "services:\n  web:\n    extends:\n      file: base.yaml\n      service: app\n";
	let base = "services:\n  app:\n    image: alpine\n";
	assert_same_with_and_without_mark(&[("compose.yaml", main), ("base.yaml", base)]);
}

#[test]
fn standard_input_resolves_the_same_with_the_mark() {
	let dir = tempfile::tempdir().unwrap();
	let read = |text: &str| {
		super::parsing::parse_file_with_env_files_interp_with_stdin(
			Path::new("-"),
			&[],
			true,
			Some(text),
			Some(dir.path()),
		)
		.map(|file| serde_yaml::to_string(&file).unwrap())
		.map_err(|e| e.to_string())
	};
	let marked = format!("\u{FEFF}{DOCUMENT}");
	assert_eq!(read(&marked), read(DOCUMENT));
}

/// A mark in the middle of a file is refused, and the message says why and
/// where: the reason is the parser's fixed text, the place its line.
#[test]
fn a_mark_in_the_middle_of_a_file_is_refused_with_the_reason_and_the_line() {
	let error = config_of(b"services:\n  web:\n\xEF\xBB\xBF    image: alpine\n").unwrap_err();
	assert!(error.contains("line 3"), "{error}");
	assert!(error.contains("byte order mark"), "{error}");
	assert!(error.contains("only allowed at the start"), "{error}");
}

/// A mark in a file that an include reads is refused with the same reason, so
/// the message does not stop at the place.
#[test]
fn a_mark_in_the_middle_of_an_included_file_is_refused_with_the_reason() {
	let main = "include:\n  - other.yaml\nservices:\n  web:\n    image: alpine\n";
	let other = "services:\n  db:\n\u{FEFF}    image: postgres\n";
	let error = tree_config(&[("compose.yaml", main), ("other.yaml", other)], false).unwrap_err();
	assert!(error.contains("other.yaml"), "{error}");
	assert!(error.contains("only allowed at the start"), "{error}");
}

/// A mistake on the first line is reported at the same line and column with
/// the mark as without it.
#[test]
fn a_mistake_on_the_first_line_reports_the_same_place_with_the_mark() {
	let broken = "services: x: y\n";
	let plain = config_of(broken.as_bytes()).unwrap_err();
	assert!(plain.contains("line 1"), "{plain}");
	let mut marked = MARK.to_vec();
	marked.extend_from_slice(broken.as_bytes());
	// The temporary folder differs between the two runs, so compare the place
	// and the reason that follow the file name.
	let place = |e: String| e.split_once("' at ").map(|(_, rest)| rest.to_string());
	let with_mark = config_of(&marked).unwrap_err();
	assert_eq!(place(with_mark), place(plain));
}
