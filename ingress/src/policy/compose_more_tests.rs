use super::*;

#[test]
fn a_file_without_an_upstream_names_the_source() {
	let text = "podup-ingress 1\nlisten 1\n";
	assert_eq!(
		of(&[("f", text, SourceKind::File)]).unwrap_err(),
		"f: upstream is missing"
	);
}

#[test]
fn no_source_at_all_names_the_policy() {
	assert_eq!(of(&[]).unwrap_err(), "policy: listen is missing");
}

#[test]
fn a_file_one_byte_over_its_limit_is_refused() {
	let text = format!("{P0}{}", "\n".repeat(196_609 - P0.len()));
	assert_eq!(
		of(&[("f", &text, SourceKind::File)]).unwrap_err(),
		"f: the file is too large"
	);
}

#[test]
fn a_pack_source_one_byte_over_its_limit_is_refused() {
	let text = format!("podup-ingress 1\n#{}", "a".repeat(65_537 - 17));
	assert_eq!(
		of(&[("p", &text, SourceKind::Pack)]).unwrap_err(),
		"p: the file is too large"
	);
}

#[test]
fn an_operator_set_replaces_every_value_of_a_pack_set_of_the_same_name() {
	let generated = (
		"g",
		"podup-ingress 1\nlisten 1\nupstream a 1\n",
		SourceKind::Generated,
	);
	let pack = (
		"p",
		"podup-ingress 1\nset s /a.php /b.php\nscript p.s .php @s\n",
		SourceKind::Pack,
	);
	let user = (
		"u",
		"podup-ingress 1\nunlisted-host pass\nset s /c.php /d.php\n",
		SourceKind::User,
	);
	let policy = of(&[generated, pack, user]).unwrap();
	assert_eq!(policy.scripts[0].paths, ["/c.php", "/d.php"]);
}

#[test]
fn a_pack_is_refused_at_each_word_only_podup_or_the_operator_may_write() {
	let words = [
		"log",
		"log-fields",
		"log-failure",
		"trusted-proxy",
		"public-host",
		"unlisted-host",
		"forwarded",
		"forwarded-proto",
		"upgrade",
		"limit",
		"client-table-full",
	];
	for word in words {
		let text = format!("podup-ingress 1\n{word} x\n");
		assert_eq!(
			of(&[("p", &text, SourceKind::Pack)]).unwrap_err(),
			format!("p: line 2: a pack may not write {word}"),
			"{word}"
		);
	}
}

#[test]
fn an_operator_rule_takes_a_set_written_in_another_operator_source() {
	let generated = (
		"g",
		"podup-ingress 1\nlisten 1\nupstream a 1\n",
		SourceKind::Generated,
	);
	let user = (
		"u",
		"podup-ingress 1\nunlisted-host pass\ndeny a.x prefix=@r\n",
		SourceKind::User,
	);
	let file = ("f", "podup-ingress 1\nset r /a /b\n", SourceKind::File);
	let policy = of(&[generated, user, file]).unwrap();
	assert_eq!(
		policy.denies[0].clauses,
		[Clause::Path(
			PathTest::Prefix,
			vec!["/a".to_string(), "/b".to_string()]
		)]
	);
}

#[test]
fn an_operator_exception_removes_a_rule_the_pack_declared() {
	let generated = (
		"g",
		"podup-ingress 1\nlisten 1\nupstream a 1\n",
		SourceKind::Generated,
	);
	let pack = ("p", "podup-ingress 1\ndeny a.x chunked\n", SourceKind::Pack);
	let file = (
		"f",
		"podup-ingress 1\nunlisted-host pass\nexcept a.x why\n",
		SourceKind::File,
	);
	let policy = of(&[generated, pack, file]).unwrap();
	assert!(policy.denies.is_empty());
	assert_eq!(policy.excepted, [("a.x".to_string(), "why".to_string())]);
}

#[test]
fn a_pack_rule_takes_one_set_from_each_side_when_each_side_wrote_one() {
	let generated = (
		"g",
		"podup-ingress 1\nlisten 1\nupstream a 1\n",
		SourceKind::Generated,
	);
	let pack = (
		"p",
		"podup-ingress 1\nset pk /pack.php\nscript p.s .php @op @pk\n",
		SourceKind::Pack,
	);
	let file = (
		"f",
		"podup-ingress 1\nunlisted-host pass\nset op /op.php\n",
		SourceKind::File,
	);
	let policy = of(&[generated, pack, file]).unwrap();
	assert_eq!(policy.scripts[0].paths, ["/op.php", "/pack.php"]);
}

/// A `User` source may write each directive the list names, one row each, with a file that gives `listen` and `upstream`.
#[test]
fn a_user_source_may_write_every_directive_the_list_names() {
	let rows = [
		("public-host", "public-host www.example.org\n"),
		("trusted-proxy", "trusted-proxy 10.0.0.1\n"),
		("forwarded", "forwarded rewrite\n"),
		("forwarded-proto", "forwarded-proto https\n"),
		("upgrade", "upgrade allow websocket /ws\n"),
		("limit", "limit head-secs 10\n"),
		("log", "log refused\n"),
		("log-fields", "log-fields client,path\n"),
		("log-failure", "log-failure stop\n"),
		("client-table-full", "client-table-full refuse\n"),
		("set", "set r /a\n"),
		("deny", "deny a.x path=/admin\n"),
		("strip", "strip a.s x-a\n"),
		("script", "script s .php /index.php\n"),
		("allow-method", "allow-method a.m GET\n"),
	];
	let file = "podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\n";
	for (name, line) in rows {
		let user = format!("podup-ingress 1\n{line}");
		assert!(
			of(&[
				("f", file, SourceKind::File),
				("u", &user, SourceKind::User)
			])
			.is_ok(),
			"{name}"
		);
	}
}

/// `listen`, `upstream` and `identity` are the three lines podup writes, so a `User` source is refused each of them.
#[test]
fn listen_upstream_and_identity_are_refused_for_a_user_source() {
	let file = "podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\n";
	for (word, line) in [
		("listen", "listen 9000\n"),
		("upstream", "upstream other 3001\n"),
		("identity", "identity mine\n"),
	] {
		let user = format!("podup-ingress 1\n{line}");
		assert_eq!(
			of(&[
				("f", file, SourceKind::File),
				("u", &user, SourceKind::User)
			])
			.unwrap_err(),
			format!("u: line 2: only podup may write {word}"),
		);
	}
}

/// Three thousand rules over one set of 64 values load, and the loaded policy holds 192,000 expanded path values (the
/// count is pinned as it stands: each rule keeps its own copy). A request under them is still answered.
#[test]
fn three_thousand_rules_over_one_set_of_64_values_load_and_hold_192000_values() {
	// A set takes one value per line, so the 64 values are 64 lines.
	let mut text: String = (0..64).map(|n| format!("set r /v{n}\n")).collect();
	for i in 0..3_000 {
		text.push_str(&format!("deny r.{i} prefix=@r\n"));
	}
	let policy = file(&text).expect("the policy loads");
	assert_eq!(policy.denies.len(), 3_000);
	let held: usize = policy
		.denies
		.iter()
		.flat_map(|rule| rule.clauses.iter())
		.map(|clause| match clause {
			Clause::Path(_, values) => values.len(),
			_ => 0,
		})
		.sum();
	assert_eq!(held, 192_000);
	let request = crate::request::head::parse(
		b"GET /x HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		Some(16_384),
		Some(100),
	)
	.expect("a head")
	.expect("a whole head");
	assert!(crate::request::judge::judge(&policy, &request).is_ok());
}

/// A `strip` rule takes header names, and `@` is not a token character, so a strip rule cannot name a set at all: the
/// claim that it loads with an unwritten set does not apply. The set-looking word is refused as a header name.
#[test]
fn a_strip_rule_takes_header_names_and_not_sets() {
	let user = "podup-ingress 1\nstrip a.s @nope\n";
	assert_eq!(
		of(&[("f", P0, SourceKind::File), ("u", user, SourceKind::User)]).unwrap_err(),
		"u: line 2: not a header name"
	);
}

/// Every directive that can name a set (a `deny` path clause of any kind, and a `script` path) is refused when the set
/// is unwritten, the same way, with the rule's id and the set's name in the message.
#[test]
fn a_rule_that_names_an_unwritten_set_is_refused_for_every_directive_that_takes_one() {
	let rows = [
		("deny prefix", "deny a.x prefix=@r\n", "a.x"),
		("deny path", "deny a.x path=@r\n", "a.x"),
		("deny segment", "deny a.x segment=@r\n", "a.x"),
		("deny last", "deny a.x last=@r\n", "a.x"),
		("script", "script s .php @r\n", "s"),
	];
	for (directive, line, id) in rows {
		let user = format!("podup-ingress 1\n{line}");
		assert_eq!(
			of(&[("f", P0, SourceKind::File), ("u", &user, SourceKind::User)]).unwrap_err(),
			format!("u: line 2: the rule {id} names the set r, which was never written"),
			"{directive}"
		);
	}
}

/// One deny rule naming 200 distinct unwritten sets is refused, and the message names the first of them in the order they
/// appear. (The check de-duplicates the names of a rule quadratically; that is a follow-up, not tested here.)
#[test]
fn a_rule_that_names_many_unwritten_sets_is_refused_naming_the_first() {
	let names: Vec<String> = (0..200).map(|n| format!("@s{n}")).collect();
	let clauses: Vec<String> = names
		.chunks(32)
		.map(|group| format!("prefix={}", group.join(",")))
		.collect();
	let user = format!("podup-ingress 1\ndeny a.x {}\n", clauses.join(" "));
	assert_eq!(
		of(&[("f", P0, SourceKind::File), ("u", &user, SourceKind::User)]).unwrap_err(),
		"u: line 2: the rule a.x names the set s0, which was never written"
	);
}
