use super::*;
use crate::request::testkit::policy;

fn seen() -> Seen {
	Seen {
		client: "10.0.0.1".to_string(),
		method: "GET".to_string(),
		host: "a".to_string(),
		path: "/x\"\ny".to_string(),
	}
}

#[test]
fn a_refusal_names_the_rule_and_the_policy() {
	let mut policy = policy("");
	policy.identity = "none@-:0123456789ab".to_string();
	let line = refused(7, "base.env", 403, &policy, &seen()).unwrap();
	assert_eq!(
		line,
		"{\"v\":1,\"time\":7,\"event\":\"refused\",\"rule\":\"base.env\",\"status\":403,\"policy\":\"none@-:0123456789ab\"}\n"
	);
}

#[test]
fn only_the_asked_fields_are_added() {
	let policy = policy("log-fields client,path\n");
	let line = refused(7, "r", 403, &policy, &seen()).unwrap();
	assert!(line.contains("\"client\":\"10.0.0.1\""));
	assert!(line.contains("\"path\":"));
	assert!(!line.contains("\"method\""));
	assert!(!line.contains("\"host\""));
	assert_eq!(line.matches('\n').count(), 1);
}

#[test]
fn the_log_level() {
	let off = policy("log off\n");
	assert_eq!(refused(7, "r", 403, &off, &seen()), None);
	assert_eq!(listening(7, &off), None);
	assert_eq!(stopped(7, 0, &off), None);
	let refusals = policy("");
	assert_eq!(request(7, 200, &refusals, &seen()), None);
	let all = policy("log all\n");
	assert!(request(7, 200, &all, &seen())
		.unwrap()
		.contains("\"status\":200"));
}

#[test]
fn a_path_with_a_line_break_or_an_escape_stays_on_one_line() {
	let policy = policy("log-fields path\n");
	let mut path_seen = seen();
	path_seen.path = "/a\r\n\x1b[31mX".to_string();
	let line = refused(7, "base.env", 403, &policy, &path_seen).unwrap();
	assert_eq!(line.matches('\n').count(), 1, "{line:?}");
	assert!(!line.contains('\r') && !line.contains('\x1b'), "{line:?}");
}

#[test]
fn a_refusal_is_written_under_log_all_with_its_status_and_rule() {
	let policy = policy("log all\n");
	let line = refused(7, "deny.admin", 403, &policy, &seen()).unwrap();
	assert!(line.contains("\"event\":\"refused\""), "{line}");
	assert!(line.contains("\"rule\":\"deny.admin\""), "{line}");
	assert!(line.contains("\"status\":403"), "{line}");
}

#[test]
fn an_empty_host_is_left_out_of_the_line_when_the_host_is_asked_for() {
	let policy = policy("log-fields client,method,host,path\n");
	let seen = Seen {
		host: String::new(),
		..seen()
	};
	let line = refused(7, "r", 403, &policy, &seen).unwrap();
	assert!(line.contains("\"client\":"), "{line}");
	assert!(line.contains("\"method\":"), "{line}");
	assert!(line.contains("\"path\":"), "{line}");
	assert!(!line.contains("\"host\""), "{line}");
}

#[test]
fn the_stopped_line_names_the_policy() {
	let mut policy = policy("log all\n");
	policy.identity = "none@-:0123456789ab".to_string();
	let line = stopped(7, 2, &policy).unwrap();
	assert!(
		line.contains("\"policy\":\"none@-:0123456789ab\""),
		"{line}"
	);
	assert!(line.contains("\"open\":2"), "{line}");
	assert!(line.starts_with("{\"v\":1,"), "{line}");
}

#[test]
fn the_listening_line_carries_the_time_the_port_and_the_identity() {
	let mut policy = policy("");
	policy.identity = "none@-:0123456789ab".to_string();
	assert_eq!(
		listening(7, &policy).unwrap(),
		"{\"v\":1,\"time\":7,\"event\":\"listening\",\"port\":8080,\"policy\":\"none@-:0123456789ab\"}\n"
	);
}

#[test]
fn an_empty_client_and_path_are_left_out_of_the_line_when_asked_for() {
	let policy = policy("log-fields client,method,host,path\n");
	let seen = Seen {
		client: String::new(),
		path: String::new(),
		..seen()
	};
	let line = refused(7, "r", 403, &policy, &seen).unwrap();
	assert!(line.contains("\"method\":\"GET\""), "{line}");
	assert!(line.contains("\"host\":\"a\""), "{line}");
	assert!(!line.contains("\"client\""), "{line}");
	assert!(!line.contains("\"path\""), "{line}");
}

#[test]
fn a_request_under_log_all_carries_the_asked_fields() {
	let policy = policy("log all\nlog-fields client,method\n");
	let line = request(7, 200, &policy, &seen()).unwrap();
	assert!(line.starts_with("{\"v\":1,"), "{line}");
	assert!(line.contains("\"event\":\"request\""), "{line}");
	assert!(line.contains("\"client\":\"10.0.0.1\""), "{line}");
	assert!(line.contains("\"method\":\"GET\""), "{line}");
	assert!(!line.contains("\"path\""), "{line}");
}
