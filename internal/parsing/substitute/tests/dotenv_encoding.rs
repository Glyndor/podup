//! The bytes of a `.env` or `--env-file`: UTF-8 is read, anything else stops
//! the command with a message that names the file and says what to do.

use crate::substitute::dotenv_layer;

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

/// The strict layer of a `.env` holding `bytes`, and the error text if any.
fn dotenv_bytes(bytes: &[u8]) -> Result<std::collections::HashMap<String, String>, String> {
	let dir = tempfile::tempdir().unwrap();
	std::fs::write(dir.path().join(".env"), bytes).unwrap();
	dotenv_layer(dir.path(), &[]).map_err(|e| e.to_string())
}

#[test]
fn a_missing_dotenv_is_silent() {
	let dir = tempfile::tempdir().unwrap();
	assert!(dotenv_layer(dir.path(), &[]).unwrap().is_empty());
}

#[test]
fn a_utf8_dotenv_is_read_with_or_without_a_mark() {
	let plain = dotenv_bytes(b"PODUP_ENC_X=from-dotenv\n").unwrap();
	assert_eq!(plain["PODUP_ENC_X"], "from-dotenv");
	let mut marked = vec![0xEF, 0xBB, 0xBF];
	marked.extend_from_slice(b"PODUP_ENC_X=from-dotenv\n");
	let marked = dotenv_bytes(&marked).unwrap();
	assert_eq!(marked["PODUP_ENC_X"], "from-dotenv");
}

#[test]
fn a_utf16_dotenv_stops_with_the_file_name_and_the_advice() {
	for big_endian in [false, true] {
		let err = dotenv_bytes(&utf16("PODUP_ENC_X=from-dotenv\n", big_endian)).unwrap_err();
		assert!(err.contains(".env"), "{err}");
		assert!(err.contains("UTF-16"), "{err}");
		assert!(err.contains("save it as UTF-8"), "{err}");
	}
}

#[test]
fn a_non_utf8_dotenv_stops_with_the_line_of_the_first_bad_byte() {
	let err = dotenv_bytes(b"PODUP_ENC_X=ok\nPODUP_ENC_Y=caf\xe9\n").unwrap_err();
	assert!(err.contains(".env"), "{err}");
	assert!(err.contains("line 2"), "{err}");
	assert!(err.contains("save it as UTF-8"), "{err}");
}

#[test]
fn the_message_does_not_print_what_the_file_holds() {
	let err = dotenv_bytes(b"PODUP_ENC_PASS=hunter2\n\xff\n").unwrap_err();
	assert!(!err.contains("hunter2"), "{err}");
}

#[test]
fn a_folder_called_dotenv_is_an_error() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::create_dir(dir.path().join(".env")).unwrap();
	assert!(dotenv_layer(dir.path(), &[]).is_err());
}

#[test]
fn an_oversized_dotenv_is_an_error() {
	let big = vec![b'#'; 16 * 1024 * 1024 + 1];
	assert!(dotenv_bytes(&big).is_err());
}

#[test]
fn an_env_file_option_in_utf16_stops_with_the_same_message() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::write(dir.path().join("app.env"), utf16("PODUP_ENC_X=1\n", false)).unwrap();
	let err = dotenv_layer(dir.path(), &["app.env".to_string()])
		.unwrap_err()
		.to_string();
	assert!(err.contains("app.env"), "{err}");
	assert!(err.contains("save it as UTF-8"), "{err}");
}

#[test]
fn a_powershell_51_utf16_dotenv_with_crlf_stops_with_the_advice() {
	// `>` and `Out-File` in Windows PowerShell 5.1: UTF-16LE, BOM, CRLF.
	let text = "PODUP_ENC_X=from-dotenv\r\nPODUP_ENC_Y=two\r\n";
	let bytes = utf16(text, false);
	assert_eq!(
		&bytes[..2],
		&[0xFF, 0xFE],
		"the file starts with the LE mark"
	);
	let err = dotenv_bytes(&bytes).unwrap_err();
	assert!(err.contains("UTF-16"), "{err}");
	assert!(err.contains("save it as UTF-8"), "{err}");
}

#[test]
fn a_powershell_51_ansi_dotenv_stops_at_the_accented_line() {
	// `Set-Content -Encoding Default` writes Windows-1252: `é` is the byte 0xE9.
	let err = dotenv_bytes(b"PODUP_ENC_X=ok\r\nPODUP_ENC_Y=caf\xe9\r\n").unwrap_err();
	assert!(err.contains("line 2"), "{err}");
	assert!(err.contains("save it as UTF-8"), "{err}");
}
