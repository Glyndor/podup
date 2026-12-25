use super::*;

fn run(lines: &[&str]) -> Result<Draft, String> {
	let mut draft = Draft::default();
	for (index, line) in lines.iter().enumerate() {
		let at = At {
			source: "f".to_string(),
			line: index + 1,
		};
		let words: Vec<&str> = line.split_ascii_whitespace().collect();
		match apply(&mut draft, &at, &words) {
			Ok(true) => {}
			Ok(false) => return Err("not mine".to_string()),
			Err(error) => return Err(error.reason),
		}
	}
	Ok(draft)
}

fn reason(line: &str) -> String {
	run(&[line]).unwrap_err()
}

#[test]
fn rules_are_collected() {
	let draft = run(&[
		"deny a.x method=GET chunked",
		"strip a.y Content-Security-Policy",
		"allow-method a.z GET,HEAD",
		"script a.s .PHP /index.php @more",
		"set more /a.php /a.php",
		"except a.x it is needed",
		"listen 8080",
		"upstream app 3000",
		"identity baseline@1.0.0",
	])
	.unwrap();
	assert_eq!(draft.denies[0].1.clauses.len(), 2);
	assert_eq!(draft.strips[0].1.headers, ["content-security-policy"]);
	assert_eq!(draft.scripts[0].1.suffixes, [".php"]);
	assert_eq!(draft.sets["more"].len(), 1);
	assert_eq!(draft.excepts[0].2, "it is needed");
	assert_eq!(draft.listen, Some(8080));
}

#[test]
fn what_is_refused() {
	for (line, expected) in [
		("strip a.x Host", "this header cannot be stripped"),
		("deny core.x method=GET", "this id prefix is reserved"),
		("deny A method=GET", "not a valid rule id"),
		("deny a.x", "deny needs at least one clause"),
		("set a", "set needs a name and at least one value"),
		("except a.x", "except needs a reason"),
		(
			"except host.unlisted why",
			"this rule cannot be excepted: host.unlisted",
		),
		("script a.s php /i", "a script suffix starts with a dot"),
		("script a.s .php i", "a script path starts with /"),
		("listen 0", "a port must be a number from 1 to 65535"),
		("listen", "wrong number of words"),
		("frobnicate x", "not mine"),
	] {
		assert_eq!(reason(line), expected, "{line}");
	}
}

#[test]
fn what_is_given_once() {
	for (line, expected) in [
		("listen 1", "listen is given twice"),
		("upstream a 1", "upstream is given twice"),
		("identity a", "identity is given twice"),
	] {
		assert_eq!(run(&[line, line]).unwrap_err(), expected);
	}
}

#[test]
fn the_values_of_a_rule_line_have_bounds() {
	let list = |item: &str, n: usize| vec![item; n].join(",");
	assert!(run(&[&format!("allow-method a.m {}", list("GET", 32))]).is_ok());
	assert!(run(&[&format!("script a.s {} /i", list(".p", 32))]).is_ok());
	for line in [
		format!("allow-method a.m {}", list("GET", 33)),
		format!("script a.s {} /i", list(".p", 33)),
	] {
		assert_eq!(reason(&line), "too many values on one line", "{line}");
	}
	let path = |n: usize| format!("script a.s .php /{}", "a".repeat(n - 1));
	assert!(run(&[&path(256)]).is_ok());
	assert_eq!(reason(&path(257)), "not a valid value");
	assert_eq!(reason("script a.s .php /\u{e9}"), "not a valid value");
	assert_eq!(reason("script a.s .\u{e9} /i"), "not a valid value");
}

#[test]
fn a_rule_of_a_kind_may_be_written_more_than_once() {
	let draft = run(&[
		"script a.s .php /index.php",
		"script b.s .pl /x.pl",
		"allow-method a.m GET",
		"allow-method b.m POST",
	])
	.unwrap();
	assert_eq!(draft.scripts.len(), 2);
	assert_eq!(draft.methods.len(), 2);
}

#[test]
fn the_sets_of_the_operator_are_kept_apart() {
	let mut draft = Draft {
		from_user: true,
		..Draft::default()
	};
	let at = At {
		source: "u".to_string(),
		line: 2,
	};
	apply(&mut draft, &at, &["set", "s", "/a"]).unwrap();
	assert!(draft.sets.is_empty());
	assert_eq!(draft.user_sets["s"].len(), 1);
}

#[test]
fn an_identity_of_201_characters_is_not_valid() {
	let line = format!("identity {}", "a".repeat(201));
	assert_eq!(reason(&line), "not a valid identity");
}

#[test]
fn a_rule_id_of_64_characters_is_accepted_and_65_is_not() {
	let id = "a".repeat(64);
	let line = format!("deny {id} prefix=/x");
	assert!(run(&[line.as_str()]).is_ok());
	let longer = format!("deny {} prefix=/x", "a".repeat(65));
	assert!(run(&[longer.as_str()]).is_err());
}

#[test]
fn an_empty_item_in_an_allow_method_list_is_not_a_method() {
	assert_eq!(
		run(&["allow-method a.m GET,,HEAD"]).err(),
		Some("not a method".to_string())
	);
}

#[test]
fn an_except_reason_is_at_most_200_bytes() {
	let long = format!("except a.x {}", "a".repeat(201));
	assert_eq!(
		run(&[long.as_str()]).err(),
		Some("the reason is too long".to_string())
	);
	let at_limit = format!("except a.x {}", "a".repeat(200));
	assert!(run(&[at_limit.as_str()]).is_ok());
	let accented = format!("except a.x {}", "é".repeat(101));
	assert_eq!(
		run(&[accented.as_str()]).err(),
		Some("the reason is too long".to_string())
	);
	let accented_ok = format!("except a.x {}", "é".repeat(100));
	assert!(run(&[accented_ok.as_str()]).is_ok());
}

#[test]
fn a_set_line_holds_32_values_and_refuses_33() {
	let values: Vec<String> = (0..33).map(|n| format!("v{n}")).collect();
	let line = format!("set r {}", values.join(" "));
	assert_eq!(
		run(&[line.as_str()]).err(),
		Some("wrong number of words".to_string())
	);
	let line = format!("set r {}", values[..32].join(" "));
	assert!(run(&[line.as_str()]).is_ok());
}

#[test]
fn a_one_character_script_suffix_is_refused() {
	assert!(run(&["script a.s . /i"]).is_err());
}
