//! A request head: read it, check it, judge it against the policy, and write the head that goes to the upstream.

pub mod client;
pub mod head;
pub mod judge;
pub mod path;
pub mod upstream;

/// What the tests of this module share.
#[cfg(test)]
pub(crate) mod testkit {
	use crate::policy::{Policy, Source, SourceKind};

	use super::head::{self, Head};

	/// A policy that lists `www.example.com`, with `extra` lines after it.
	pub(crate) fn policy(extra: &str) -> Policy {
		let text = format!(
			"podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\n{extra}"
		);
		let source = Source {
			name: "f",
			text: &text,
			kind: SourceKind::File,
		};
		Policy::compose(&[source]).unwrap()
	}

	/// The head of `bytes`, which has to be a good one.
	pub(crate) fn head(bytes: &str) -> Head {
		head::parse(bytes.as_bytes(), Some(16_384), Some(100))
			.unwrap()
			.unwrap()
	}
}
