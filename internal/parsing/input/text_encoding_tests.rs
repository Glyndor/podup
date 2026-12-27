use super::{decode_document, decode_env, TextProblem};

/// The UTF-16 bytes of `text` with a mark, in the given order.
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

const DOCUMENT: &str = "services:\n  app:\n    image: \"caf\u{e9} \u{65e5}\u{672c} \u{1F600}\"\n";

#[test]
fn a_utf8_document_is_read_unchanged() {
	assert_eq!(
		decode_document(DOCUMENT.as_bytes().to_vec()),
		Ok(DOCUMENT.to_string())
	);
}

#[test]
fn a_utf8_document_with_a_mark_keeps_the_text_after_it() {
	let mut bytes = vec![0xEF, 0xBB, 0xBF];
	bytes.extend_from_slice(DOCUMENT.as_bytes());
	let text = decode_document(bytes).expect("decoded");
	assert_eq!(text.trim_start_matches('\u{feff}'), DOCUMENT);
}

#[test]
fn the_same_document_in_utf16_with_a_mark_decodes_in_either_order() {
	assert_eq!(
		decode_document(utf16(DOCUMENT, false)),
		Ok(DOCUMENT.to_string())
	);
	assert_eq!(
		decode_document(utf16(DOCUMENT, true)),
		Ok(DOCUMENT.to_string())
	);
}

#[test]
fn a_utf16_mark_on_its_own_is_an_empty_document() {
	assert_eq!(decode_document(vec![0xFF, 0xFE]), Ok(String::new()));
	assert_eq!(decode_document(vec![0xFE, 0xFF]), Ok(String::new()));
}

#[test]
fn an_odd_number_of_utf16_bytes_is_refused() {
	let mut bytes = utf16("a: 1", false);
	bytes.push(0x0A);
	assert_eq!(
		decode_document(bytes),
		Err(TextProblem::BrokenUtf16("an odd number of bytes"))
	);
}

#[test]
fn a_lone_surrogate_is_refused_in_either_order() {
	assert!(matches!(
		decode_document(vec![0xFF, 0xFE, 0x00, 0xD8, 0x61, 0x00]),
		Err(TextProblem::BrokenUtf16(_))
	));
	assert!(matches!(
		decode_document(vec![0xFE, 0xFF, 0xDC, 0x00]),
		Err(TextProblem::BrokenUtf16(_))
	));
}

#[test]
fn a_non_utf8_document_without_a_mark_is_refused_not_guessed() {
	let bytes = b"name: caf\xe9\n".to_vec();
	assert_eq!(
		decode_document(bytes),
		Err(TextProblem::NotUtf8 { line: 1 })
	);
}

#[test]
fn the_line_of_the_first_bad_byte_is_reported() {
	let bytes = b"A=1\nB=2\nC=\xff\n".to_vec();
	assert_eq!(decode_env(bytes), Err(TextProblem::NotUtf8 { line: 3 }));
}

#[test]
fn an_env_file_in_utf16_is_refused_with_the_advice() {
	let bytes = utf16("PORT=8080\n", false);
	let problem = decode_env(bytes).expect_err("refused");
	assert_eq!(problem, TextProblem::Utf16Env);
	assert!(
		problem.to_string().contains("save it as UTF-8"),
		"{problem}"
	);
}

#[test]
fn an_env_file_in_utf8_is_read() {
	assert_eq!(
		decode_env(b"PORT=8080\n".to_vec()),
		Ok("PORT=8080\n".to_string())
	);
}

#[test]
fn the_message_names_no_content() {
	let problem = decode_env(b"PASSWORD=secret\n\xff".to_vec()).expect_err("refused");
	let text = problem.to_string();
	assert!(text.contains("line 2"), "{text}");
	assert!(!text.contains("secret"), "{text}");
}
