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

#[test]
fn settings_are_collected() {
	let draft = run(&[
		"public-host WWW.example.com",
		"unlisted-host pass",
		"trusted-proxy 10.0.0.0/8",
		"forwarded keep",
		"upgrade allow websocket /ws",
		"upgrade allow any",
		"log-fields client,path",
		"log-failure stop",
	])
	.unwrap();
	assert_eq!(draft.unlisted, Some(Unlisted::Pass));
	assert_eq!(draft.forwarded, Some(Forwarded::Keep));
	assert_eq!(draft.upgrades.len(), 2);
	assert_eq!(draft.upgrades[1].protocols, None);
	assert!(draft
		.log_fields
		.is_some_and(|f| f.client && f.path && !f.host));
	assert_eq!(draft.log_failure, Some(LogFailure::Stop));
}

#[test]
fn what_is_refused() {
	let host = "a public host is a name or an address, without port or wildcard";
	for (line, expected) in [
		("public-host a.test:80", host),
		("public-host *.a.test", host),
		(
			"unlisted-host 418",
			"unlisted-host must be 400, 403, 404, 421 or pass",
		),
		("forwarded drop", "forwarded must be rewrite or keep"),
		(
			"forwarded-proto ftp",
			"forwarded-proto must be http or https",
		),
		("trusted-proxy 10.0.0.1/8", "not an address or network"),
		(
			"upgrade refuse",
			"upgrade takes: allow PROTOCOLS [PREFIX...]",
		),
		(
			"upgrade allow any,websocket",
			"upgrade takes: allow PROTOCOLS [PREFIX...]",
		),
		("upgrade allow any ws", "a path value starts with /"),
		(
			"client-table-full drop",
			"client-table-full must be refuse or allow",
		),
		("log verbose", "log must be off, refused or all"),
		("log-fields query", "unknown log field"),
		("log-failure retry", "log-failure must be drop or stop"),
		("limit speed 1", "unknown limit"),
		("log", "wrong number of words"),
		("deny a.x chunked", "not mine"),
	] {
		assert_eq!(run(&[line]).unwrap_err(), expected, "{line}");
	}
}

#[test]
fn any_is_reserved_in_every_case() {
	let draft = run(&["upgrade allow ANY"]).unwrap();
	assert_eq!(draft.upgrades[0].protocols, None);
	for line in ["upgrade allow ANY,websocket", "upgrade allow websocket,Any"] {
		let shape = "upgrade takes: allow PROTOCOLS [PREFIX...]";
		assert_eq!(run(&[line]).unwrap_err(), shape, "{line}");
	}
}

#[test]
fn the_values_of_an_upgrade_line_have_bounds() {
	let protocols = |n: usize| format!("upgrade allow {}", vec!["p"; n].join(","));
	assert!(run(&[&protocols(32)]).is_ok());
	assert_eq!(
		run(&[&protocols(33)]).unwrap_err(),
		"too many values on one line"
	);
	let prefix = |n: usize| format!("upgrade allow any /{}", "a".repeat(n - 1));
	assert!(run(&[&prefix(256)]).is_ok());
	for line in [prefix(257), "upgrade allow any /\u{e9}".to_string()] {
		assert_eq!(run(&[&line]).unwrap_err(), "not a valid value", "{line}");
	}
}

#[test]
fn what_is_given_twice() {
	for (line, expected) in [
		("log all", "log is given twice"),
		("unlisted-host 421", "unlisted-host is given twice"),
		("public-host a.test", "public host given twice"),
	] {
		assert_eq!(run(&[line, line]).unwrap_err(), expected);
	}
}

#[test]
fn the_257th_public_host_is_refused() {
	let lines: Vec<String> = (0..257)
		.map(|n| format!("public-host h{n}.example.com"))
		.collect();
	let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
	assert_eq!(run(&refs).err(), Some("too many public hosts".to_string()));
}

#[test]
fn the_65th_trusted_proxy_is_refused() {
	let lines: Vec<String> = (0..65)
		.map(|n| format!("trusted-proxy 10.0.{n}.1"))
		.collect();
	let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
	assert_eq!(
		run(&refs).err(),
		Some("too many trusted proxies".to_string())
	);
}

#[test]
fn the_33rd_upgrade_line_is_refused() {
	let lines: Vec<String> = (0..33)
		.map(|n| format!("upgrade allow any /p{n}"))
		.collect();
	let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
	assert_eq!(run(&refs).err(), Some("too many upgrade lines".to_string()));
}

#[test]
fn a_repeated_log_field_names_that_field_once() {
	let fields = log_fields("client,client").unwrap();
	assert!(fields.client);
	assert!(!(fields.method || fields.host || fields.path));
}

#[test]
fn a_public_host_given_twice_in_any_case_is_refused() {
	assert_eq!(
		run(&["public-host WWW.example.com", "public-host www.example.com"]).err(),
		Some("public host given twice".to_string())
	);
}

#[test]
fn thirty_two_upgrade_prefixes_on_one_line_are_accepted() {
	let prefixes: Vec<String> = (0..32).map(|n| format!("/p{n}")).collect();
	let line = format!("upgrade allow any {}", prefixes.join(" "));
	assert!(run(&[line.as_str()]).is_ok());
	let more: Vec<String> = (0..33).map(|n| format!("/p{n}")).collect();
	let line = format!("upgrade allow any {}", more.join(" "));
	assert!(run(&[line.as_str()]).is_err());
}

#[test]
fn a_public_port_of_zero_is_refused() {
	assert_eq!(
		run(&["public-port 0"]).err().as_deref(),
		Some("a public port is a number from 1 to 65535")
	);
}

#[test]
fn a_public_port_above_65535_is_refused() {
	assert_eq!(
		run(&["public-port 65536"]).err().as_deref(),
		Some("a public port is a number from 1 to 65535")
	);
	assert!(run(&["public-port 65535"]).is_ok());
}

#[test]
fn a_public_port_of_letters_is_refused() {
	assert_eq!(
		run(&["public-port http"]).err().as_deref(),
		Some("a public port is a number from 1 to 65535")
	);
	assert_eq!(
		run(&["public-port +80"]).err().as_deref(),
		Some("a public port is a number from 1 to 65535")
	);
}

#[test]
fn a_public_port_given_twice_is_refused() {
	assert_eq!(
		run(&["public-port 18092", "public-port 18092"])
			.err()
			.as_deref(),
		Some("public port given twice")
	);
}

#[test]
fn the_33rd_public_port_line_is_refused() {
	let lines: Vec<String> = (1..=33).map(|port| format!("public-port {port}")).collect();
	let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
	assert!(run(&refs[..32]).is_ok());
	assert_eq!(run(&refs).err().as_deref(), Some("too many public ports"));
}

#[test]
fn a_trusted_ipv6_network_is_kept_and_a_prefix_past_128_bits_is_refused() {
	let draft = run(&["trusted-proxy 2001:db8::/32"]).expect("the network is accepted");
	assert_eq!(draft.trusted.len(), 1);
	let error = run(&["trusted-proxy 10.0.0.0/33"]).expect_err("the prefix is refused");
	assert!(error.contains("not an address or network"), "{error}");
}
