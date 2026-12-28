use super::*;

const P0: &str = "podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\n";

fn file(extra: &str) -> Result<Policy, String> {
	let text = format!("{P0}{extra}");
	of(&[("f", &text, SourceKind::File)])
}

fn of(sources: &[(&str, &str, SourceKind)]) -> Result<Policy, String> {
	let sources: Vec<Source<'_>> = sources
		.iter()
		.map(|&(name, text, kind)| Source { name, text, kind })
		.collect();
	compose(&sources).map_err(|error| error.to_string())
}

#[test]
fn the_starting_values() {
	let policy = file("").unwrap();
	assert_eq!(policy.unlisted, Unlisted::Status(421));
	assert_eq!(policy.forwarded, Forwarded::Rewrite);
	assert!(policy.upgrades.is_empty());
	assert_eq!(policy.log, Log::Refused);
	assert_eq!(policy.log_failure, LogFailure::Drop);
	assert_eq!(policy.identity, "none");
	assert_eq!(policy.limits.connections, Some(256));
}

#[test]
fn hosts_are_needed_unless_switched_off() {
	let text = "podup-ingress 1\nlisten 1\nupstream a 1\n";
	assert_eq!(
		of(&[("f", text, SourceKind::File)]).unwrap_err(),
		"f: public-host is missing; name the hosts or write: unlisted-host pass"
	);
	let pass = format!("{text}unlisted-host pass\n");
	assert!(of(&[("f", &pass, SourceKind::File)]).is_ok());
}

#[test]
fn the_header_and_unknown_lines() {
	assert_eq!(
		of(&[("f", "podup-ingress 2\n", SourceKind::File)]).unwrap_err(),
		"f: line 1: the first line must be: podup-ingress 1"
	);
	assert_eq!(
		of(&[("f", "# nothing\n", SourceKind::File)]).unwrap_err(),
		"f: the first line must be: podup-ingress 1"
	);
	assert_eq!(
		file("frobnicate x\n").unwrap_err(),
		"f: line 5: unknown directive"
	);
}

#[test]
fn what_each_kind_may_write() {
	let pack = "podup-ingress 1\nunlisted-host pass\n";
	assert_eq!(
		of(&[("p", pack, SourceKind::Pack)]).unwrap_err(),
		"p: line 2: a pack may not write unlisted-host"
	);
	let user = "podup-ingress 1\nlisten 1\n";
	assert_eq!(
		of(&[("u", user, SourceKind::User)]).unwrap_err(),
		"u: line 2: only podup may write listen"
	);
}

#[test]
fn an_exception_does_not_depend_on_order() {
	let first = file("except a.x why\ndeny a.x method=GET\n").unwrap();
	let last = file("deny a.x method=GET\nexcept a.x why\n").unwrap();
	assert_eq!(first, last);
	assert!(first.denies.is_empty());
	assert_eq!(first.excepted, [("a.x".to_string(), "why".to_string())]);
}

#[test]
fn ids_and_exceptions_are_checked() {
	assert_eq!(
		file("except a.x why\n").unwrap_err(),
		"f: line 5: except names an unknown rule: a.x"
	);
	assert_eq!(
		file("deny a.x chunked\nstrip a.x x-a\n").unwrap_err(),
		"f: line 6: rule id given twice: a.x"
	);
	assert_eq!(
		file("deny a.x chunked\nexcept a.x a\nexcept a.x b\n").unwrap_err(),
		"f: line 7: rule excepted twice: a.x"
	);
}

#[test]
fn a_set_is_written_out_or_the_policy_is_refused() {
	assert_eq!(
		file("deny a.x prefix=@r\n").unwrap_err(),
		"f: line 5: the rule a.x names the set r, which was never written"
	);
	let policy = file("deny a.x prefix=@r\nset r /a /b\n").unwrap();
	let written = vec!["/a".to_string(), "/b".to_string()];
	assert_eq!(
		policy.denies[0].clauses,
		[Clause::Path(PathTest::Prefix, written)]
	);
	assert_eq!(
		file("script s .php @p\n").unwrap_err(),
		"f: line 5: the rule s names the set p, which was never written"
	);
}

#[test]
fn a_rule_that_names_a_set_that_was_never_written_refuses_the_policy() {
	let lines =
		"deny a.x prefix=/a,@r\ndeny b.x prefix=@s,@r\nset s /s\nscript c.s .php /i.php @r\n";
	assert_eq!(
		file(lines).unwrap_err(),
		"f: line 5: the rule a.x names the set r, which was never written"
	);
}

#[test]
fn a_deny_rule_with_a_missing_set_is_refused_even_with_a_literal_path() {
	assert_eq!(
		file("deny a.x prefix=/admin,@missing\n").unwrap_err(),
		"f: line 5: the rule a.x names the set missing, which was never written"
	);
}

#[test]
fn a_rule_whose_only_path_is_missing_is_refused() {
	assert_eq!(
		file("deny a.x prefix=@missing\n").unwrap_err(),
		"f: line 5: the rule a.x names the set missing, which was never written"
	);
}

#[test]
fn the_other_clauses_do_not_save_a_rule_with_a_missing_set() {
	assert_eq!(
		file("deny a.x prefix=/admin path=@missing\n").unwrap_err(),
		"f: line 5: the rule a.x names the set missing, which was never written"
	);
	assert_eq!(
		file("deny a.x method=GET prefix=@missing\n").unwrap_err(),
		"f: line 5: the rule a.x names the set missing, which was never written"
	);
}

#[test]
fn a_pack_rule_resolves_its_own_set() {
	let pack = "podup-ingress 1\nset s /evil.php\nscript p.s .php @s\n";
	let file = "podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\n";
	let policy = of(&[("p", pack, SourceKind::Pack), ("f", file, SourceKind::File)]).unwrap();
	let pack_rule = policy.scripts.iter().find(|s| s.id == "p.s").unwrap();
	assert_eq!(pack_rule.paths, ["/evil.php"]);
}

#[test]
fn a_pack_set_never_reaches_the_allow_list_of_the_operator() {
	let pack = "podup-ingress 1\nset s /evil.php\n";
	let file = "podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\nscript f.s .php @s\n";
	let got = of(&[("p", pack, SourceKind::Pack), ("f", file, SourceKind::File)]).unwrap_err();
	assert_eq!(
		got,
		"f: line 5: the rule f.s names the set s, which only a pack wrote"
	);
}

#[test]
fn a_pack_set_may_not_switch_off_the_deny_rule_of_the_operator() {
	let pack = "podup-ingress 1\nset s /admin\n";
	let file = "podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\ndeny op.x prefix=@s\n";
	let got = of(&[("p", pack, SourceKind::Pack), ("f", file, SourceKind::File)]).unwrap_err();
	assert_eq!(
		got,
		"f: line 5: the rule op.x names the set s, which only a pack wrote"
	);
}

#[test]
fn the_file_of_the_operator_may_write_what_only_podup_may_write() {
	let text = "podup-ingress 1\nlisten 8080\nupstream app 3000\nidentity mine\npublic-host www.example.com\ndeny a.x chunked\nexcept a.x why\n";
	let policy = of(&[("f", text, SourceKind::File)]).unwrap();
	assert_eq!(policy.identity, "mine");
	assert!(policy.denies.is_empty());
	assert_eq!(policy.excepted, [("a.x".to_string(), "why".to_string())]);
}

#[test]
fn a_pack_may_not_write_the_upstream() {
	let got = of(&[("p", "podup-ingress 1\nupstream a 1\n", SourceKind::Pack)]).unwrap_err();
	assert!(got.contains("only podup may write upstream"), "{got}");
}

#[test]
fn a_hash_inside_a_value_is_kept_and_a_hash_at_a_word_start_is_a_comment() {
	let policy = file("script s .php /index.php#x\n").unwrap();
	assert_eq!(policy.scripts[0].paths, ["/index.php#x"]);
	let policy = file("deny a.x prefix=/admin # why\n").unwrap();
	assert_eq!(
		policy.denies[0].clauses,
		[Clause::Path(
			PathTest::Prefix,
			["/admin".to_string()].to_vec()
		)]
	);
}

#[test]
fn a_value_from_a_set_obeys_the_rule_it_lands_in() {
	for (line, expected) in [
		("deny a.x path=@r", "f: line 5: a path value starts with /"),
		(
			"deny a.x prefix=@r",
			"f: line 5: a path value starts with /",
		),
		("script s .php @r", "f: line 5: a script path starts with /"),
	] {
		assert_eq!(file(&format!("{line}\nset r a\n")).unwrap_err(), expected);
	}
	assert!(file("deny a.x segment=@r\nset r a\n").is_ok());
}

#[test]
fn an_exception_removes_a_strip_and_a_method_rule() {
	let text = "strip a.s x-a\nallow-method a.m GET\nexcept a.s why\nexcept a.m why\n";
	let policy = file(text).unwrap();
	assert!(policy.strips.is_empty());
	assert!(policy.methods.is_empty());
}

#[test]
fn a_set_is_bounded_for_each_source() {
	let set = |from: usize, count: usize| {
		let lines: String = (from..from + count)
			.map(|n| format!("set r /{n}\n"))
			.collect();
		format!("podup-ingress 1\n{lines}")
	};
	let head = "podup-ingress 1\nlisten 1\nupstream a 1\n";
	let (first, second) = (set(0, 64), set(64, 64));
	let rule = "podup-ingress 1\ndeny a.x prefix=@r\n";
	let policy = of(&[
		("g", head, SourceKind::Generated),
		("p", &first, SourceKind::Pack),
		("q", &second, SourceKind::Pack),
		("x", rule, SourceKind::Pack),
		(
			"u",
			"podup-ingress 1\nunlisted-host pass\n",
			SourceKind::User,
		),
	])
	.unwrap();
	assert!(matches!(&policy.denies[0].clauses[0], Clause::Path(_, v) if v.len() == 128));
	let over = set(0, 65);
	let got = of(&[("p", &over, SourceKind::Pack)]).unwrap_err();
	assert_eq!(got, "p: line 66: too many values for one set");
}

#[test]
fn a_set_of_the_operator_replaces_the_one_of_a_pack() {
	let generated = (
		"g",
		"podup-ingress 1\nlisten 1\nupstream a 1\n",
		SourceKind::Generated,
	);
	let pack = (
		"p",
		"podup-ingress 1\nset s /index.php\nscript p.s .php @s\n",
		SourceKind::Pack,
	);
	let user = (
		"u",
		"podup-ingress 1\nunlisted-host pass\nset s /other.php\n",
		SourceKind::User,
	);
	for sources in [[generated, pack, user], [user, generated, pack]] {
		let policy = of(&sources).unwrap();
		assert_eq!(policy.scripts[0].paths, ["/other.php"]);
	}
}

#[test]
fn every_rule_of_a_kind_stands_on_its_own() {
	let text = "script b.s .pl /x.pl\nscript a.s .php /i.php\nallow-method a.m GET\n";
	let policy = file(text).unwrap();
	let ids: Vec<&str> = policy.scripts.iter().map(|r| r.id.as_str()).collect();
	assert_eq!(ids, ["a.s", "b.s"]);
	assert_eq!(policy.methods.len(), 1);
	let policy = file(&format!("{text}except b.s not used\n")).unwrap();
	assert_eq!(policy.scripts.len(), 1);
}

#[test]
fn rules_are_sorted_by_id() {
	let policy = file("deny b.x chunked\ndeny a.x chunked\n").unwrap();
	let ids: Vec<&str> = policy.denies.iter().map(|d| d.id.as_str()).collect();
	assert_eq!(ids, ["a.x", "b.x"]);
}

#[test]
fn the_bounds_of_one_source() {
	let lines = |n: usize| format!("podup-ingress 1\n{}", "set a b\n".repeat(n - 1));
	let user = |text: &str| of(&[("u", text, SourceKind::User)]).unwrap_err();
	assert_eq!(user(&lines(1024)), "u: listen is missing");
	assert_eq!(user(&lines(1025)), "u: line 1025: too many lines");
	let bytes = |n: usize| format!("podup-ingress 1\n#{}", "a".repeat(n - 17));
	assert_eq!(user(&bytes(65_536)), "u: listen is missing");
	assert_eq!(user(&bytes(65_537)), "u: the file is too large");
}

#[test]
fn a_file_source_of_exactly_the_byte_limit_is_read() {
	let mut text = P0.to_string();
	while text.len() < 196_608 {
		text.push('\n');
	}
	assert_eq!(text.len(), 196_608);
	assert!(of(&[("f", &text, SourceKind::File)]).is_ok());
}

#[test]
fn a_file_source_with_too_many_lines_is_refused() {
	let mut text = P0.to_string();
	for n in 0..3072 {
		text.push_str(&format!("deny d{n}.x prefix=/p{n}\n"));
	}
	let Err(got) = of(&[("f", &text, SourceKind::File)]) else {
		panic!("the file was accepted");
	};
	assert!(got.contains("too many lines"), "{got}");
}

#[test]
fn a_file_source_of_exactly_the_line_limit_is_read() {
	let mut text = P0.to_string();
	for n in 0..(3072 - 4) {
		text.push_str(&format!("deny d{n}.x prefix=/p{n}\n"));
	}
	assert!(of(&[("f", &text, SourceKind::File)]).is_ok());
	text.push_str("deny last.x prefix=/last\n");
	let Err(got) = of(&[("f", &text, SourceKind::File)]) else {
		panic!("the file was accepted");
	};
	assert!(got.contains("too many lines"), "{got}");
}

#[test]
fn a_zero_or_overflowing_limit_refuses_the_whole_policy() {
	assert_eq!(
		file("limit body-bytes 0\n").unwrap_err(),
		"f: line 5: limit body-bytes must be from 1 to 1099511627776 or off"
	);
	assert_eq!(
		file("limit body-bytes 1099511627777\n").unwrap_err(),
		"f: line 5: limit body-bytes must be from 1 to 1099511627776 or off"
	);
	assert!(file("limit body-bytes 1099511627776\n").is_ok());
}

#[test]
fn a_generated_source_may_hold_the_identity_directive() {
	assert!(allowed(SourceKind::Generated, "identity").is_ok());
}

#[test]
fn a_user_source_may_not_write_the_upstream() {
	let got = of(&[("u", "podup-ingress 1\nupstream a 1\n", SourceKind::User)]).unwrap_err();
	assert!(got.contains("only podup may write upstream"), "{got}");
}

#[test]
fn a_generated_source_may_only_write_listen_upstream_and_identity() {
	let text = "podup-ingress 1\nlisten 1\ndeny a.x chunked\n";
	let got = of(&[("g", text, SourceKind::Generated)]).unwrap_err();
	assert_eq!(
		got,
		"g: line 3: podup writes only listen, upstream and identity"
	);
}

#[test]
fn the_file_of_the_operator_replaces_the_set_of_a_pack() {
	let pack = "podup-ingress 1\nset s /evil.php\n";
	let file = "podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\nset s /index.php\nscript f.s .php @s\n";
	let policy = of(&[("p", pack, SourceKind::Pack), ("f", file, SourceKind::File)]).unwrap();
	assert_eq!(policy.scripts[0].paths, ["/index.php"]);
}

#[test]
fn a_pack_may_not_write_except() {
	let pack = "podup-ingress 1\nexcept a.x why\n";
	let got = of(&[("p", pack, SourceKind::Pack)]).unwrap_err();
	assert!(got.contains("a pack may not write except"), "{got}");
}

#[test]
fn the_same_rule_id_in_a_pack_and_in_the_file_of_the_operator_is_refused() {
	let pack = "podup-ingress 1\ndeny a.x chunked\n";
	let file = format!("{P0}deny a.x chunked\n");
	let got = of(&[
		("p", pack, SourceKind::Pack),
		("f", &file, SourceKind::File),
	])
	.unwrap_err();
	assert_eq!(got, "f: line 5: rule id given twice: a.x");
}

#[test]
fn a_set_with_no_value_counts_as_never_written() {
	let mut sets = BTreeMap::new();
	sets.insert("r".to_string(), BTreeSet::new());
	let names = vec!["@r".to_string()];
	assert_eq!(unset(&sets, &names), ["r"]);
}

#[test]
fn a_set_line_with_no_value_is_refused_by_the_parser() {
	let got = file("set r\n").unwrap_err();
	assert!(
		got.contains("set needs a name and at least one value"),
		"{got}"
	);
}

#[test]
fn a_pack_rule_naming_a_set_only_the_operator_wrote_takes_the_operators_values() {
	// The operator parameterises a pack's rule: its sets join the scope the pack's rules resolve against.
	let pack = "podup-ingress 1\nscript p.s .php @s\n";
	let file = "podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\nset s /index.php\n";
	let policy = of(&[("p", pack, SourceKind::Pack), ("f", file, SourceKind::File)]).unwrap();
	assert_eq!(policy.scripts[0].paths, ["/index.php"]);
}

#[path = "compose_more_tests.rs"]
mod more;
