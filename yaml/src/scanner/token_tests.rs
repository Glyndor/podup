//! Tests of the scanner's tokens: each kind as the line `describe` writes for it.
//!
//! Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::{ScalarStyle, Token, TokenKind};
use crate::error::Mark;

fn mark(line: usize, column: usize, index: usize) -> Mark {
	Mark {
		index,
		line,
		column,
	}
}

fn text(s: &str) -> String {
	s.to_owned()
}

#[test]
fn each_kind_is_described_by_its_name_and_span() {
	let replaced = format!("{:?}", "\u{fffd}\u{fffd}");
	let cases = [
		(TokenKind::StreamStart, text("StreamStart")),
		(TokenKind::StreamEnd, text("StreamEnd")),
		(TokenKind::DocumentStart, text("DocumentStart")),
		(TokenKind::DocumentEnd, text("DocumentEnd")),
		(TokenKind::BlockSequenceStart, text("BlockSequenceStart")),
		(TokenKind::BlockMappingStart, text("BlockMappingStart")),
		(TokenKind::BlockEnd, text("BlockEnd")),
		(TokenKind::BlockEntry, text("BlockEntry")),
		(TokenKind::FlowSequenceStart, text("FlowSequenceStart")),
		(TokenKind::FlowMappingStart, text("FlowMappingStart")),
		(TokenKind::FlowSequenceEnd, text("FlowSequenceEnd")),
		(TokenKind::FlowMappingEnd, text("FlowMappingEnd")),
		(TokenKind::FlowEntry, text("FlowEntry")),
		(TokenKind::Key, text("Key")),
		(TokenKind::Value, text("Value")),
		(TokenKind::Alias { name: text("a") }, text("Alias(\"a\")")),
		(
			TokenKind::Anchor { name: text("a-_9") },
			text("Anchor(\"a-_9\")"),
		),
		(
			TokenKind::Tag {
				handle: text("!"),
				suffix: b"t".to_vec(),
			},
			text("Tag(\"!\",\"t\")"),
		),
		(
			TokenKind::Tag {
				handle: String::new(),
				suffix: vec![0xC0, 0xAF],
			},
			format!("Tag(\"\",{replaced})"),
		),
		(
			TokenKind::Scalar {
				value: text("a\n\u{85}"),
				style: ScalarStyle::Plain,
			},
			text(r#"Scalar(Plain,"a\n\u{85}")"#),
		),
		(
			TokenKind::Scalar {
				value: String::new(),
				style: ScalarStyle::Literal,
			},
			text(r#"Scalar(Literal,"")"#),
		),
		(
			TokenKind::VersionDirective { major: 1, minor: 2 },
			text("VersionDirective(1,2)"),
		),
		(
			TokenKind::TagDirective {
				handle: text("!h!"),
				prefix: b"tag:x".to_vec(),
			},
			text("TagDirective(\"!h!\",\"tag:x\")"),
		),
	];
	for (kind, left) in cases {
		let token = Token::new(kind, mark(0, 0, 0), mark(0, 1, 2));
		assert_eq!(token.describe(), format!("{left} 0:0:0-0:1:2"), "{left}");
	}
}

#[test]
fn a_token_at_one_mark_has_an_empty_span() {
	let token = Token::at(TokenKind::Key, mark(1, 2, 3));
	assert_eq!(token.start, token.end);
	assert_eq!(token.start, mark(1, 2, 3));
}
