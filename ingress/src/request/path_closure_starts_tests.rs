//! The two starting readings of the closure: the raw path with its parameters cut before decoding, and the fast-path pin
//! that a literal `;` takes a path off the fast path. The judged cases use the helper of the file above.

use super::super::*;
use super::judged;
use crate::request::testkit::policy;

/// Whether `path`, judged under `rule` (a policy with only that path rule), is refused with the rule's id.
fn refused_under(rule: &str, path: &str) -> Result<(), String> {
	judged(&policy(rule), path, false).map_err(|refusal| refusal.rule)
}

/// A server that cuts the parameters of each raw segment before it decodes reads `/;%2fx/admin` as `/admin`. The
/// decoded path is `/;/x/admin`, whose `;` segment the names step cuts to nothing, so the decoded start alone never
/// reads `/admin`; the raw path cut first (`//admin`) does. Each policy names only the path rule.
#[test]
fn a_parameter_cut_before_decoding_is_read_for_the_path_rules() {
	let path = "deny a.x path=/admin\n";
	let prefix = "deny a.x prefix=/admin\n";
	assert_eq!(refused_under(path, "/;%2fx/admin"), Err("a.x".to_string()));
	assert_eq!(
		refused_under(prefix, "/;%2fx/admin"),
		Err("a.x".to_string())
	);
	assert_eq!(
		refused_under("deny a.x path=/foo/admin\n", "/foo;a%2fb/admin"),
		Err("a.x".to_string())
	);
	assert_eq!(refused_under(path, "/;%2F../admin"), Err("a.x".to_string()));
	assert_eq!(
		refused_under(path, "/x;%5c..%5c/admin"),
		Err("a.x".to_string())
	);
	assert_eq!(
		refused_under(path, "/a;%2f/..;/admin"),
		Err("a.x".to_string())
	);
}

/// The decoded start alone does not read `/;%2fx/admin` as `/admin`: the reading exists only because the raw path is
/// cut first. The decoded start is still the first reading of every path.
#[test]
fn the_decoded_start_alone_does_not_read_the_cut_path() {
	let target = parse("/;%2fx/admin").expect("a target");
	let alone = closure(&[target.decoded.as_slice()], MAX_VIEWS, usize::MAX).expect("a closure");
	assert!(!alone.readings.iter().any(|r| r.bytes == b"/admin"));
	assert_eq!(target.starts().expect("the starts")[0], target.decoded);
	assert!(target.views().contains(&b"/admin".to_vec()));
}

/// `/;%252fx/admin` decodes once to `/;%2fx/admin`, the same shape as the decoded start of the case above, so the decoded
/// start reads `/admin` by the names step; the raw cut (`//admin`) reads it too. The second `%` is never decoded: a
/// reading only decodes once, as the received target does. The path is refused, through the decoded start.
#[test]
fn a_double_encoded_parameter_is_read_once_and_refused_through_the_decoded_start() {
	let target = parse("/;%252fx/admin").expect("a target");
	assert_eq!(target.decoded, b"/;%2fx/admin".to_vec());
	let alone = closure(&[target.decoded.as_slice()], MAX_VIEWS, usize::MAX).expect("a closure");
	assert!(alone.readings.iter().any(|r| r.bytes == b"/admin"));
	assert_eq!(target.views()[0], b"/;%2fx/admin".to_vec());
	assert_eq!(
		refused_under("deny a.x path=/admin\n", "/;%252fx/admin"),
		Err("a.x".to_string())
	);
}

/// A literal `;` puts a path off the fast path, so the second start is never skipped by the one-reading shortcut.
#[test]
fn a_literal_semicolon_is_not_on_the_fast_path() {
	assert!(!is_plain(b"/;/x/admin"));
	assert!(!is_plain(b"/a;b/c"));
	let target = parse("/;%2fx/admin").expect("a target");
	assert!(!is_plain(&target.decoded));
}

/// The honest paths with parameters keep exactly the readings they have today: the raw cut of each one is a reading the
/// names step already reaches from the decoded path, so the second start adds nothing to their closure. A `deny` and an
/// upgrade allowed by a prefix still allow them.
#[test]
#[allow(clippy::disallowed_macros)]
fn honest_paths_with_parameters_keep_the_readings_they_have() {
	for path in ["/files;v=2/report", "/a;b/c", "/a%3Bb/c"] {
		let target = parse(path).expect("a target");
		let today =
			closure(&[target.decoded.as_slice()], MAX_VIEWS, usize::MAX).expect("a closure");
		let mut want: Vec<Vec<u8>> = today.readings.iter().map(|r| r.bytes.clone()).collect();
		let mut got = target.views();
		want.sort();
		got.sort();
		println!(
			"{path}: {:?}",
			got.iter()
				.map(|v| String::from_utf8_lossy(v).into_owned())
				.collect::<Vec<_>>()
		);
		assert_eq!(got, want, "{path}");
		assert_eq!(
			refused_under("deny a.x path=/admin\n", path),
			Ok(()),
			"{path}"
		);
	}
	assert_eq!(
		judged(&policy("upgrade allow websocket /\n"), "/a;b/c", true),
		Ok(())
	);
}
