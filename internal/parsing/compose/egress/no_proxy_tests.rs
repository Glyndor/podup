//! The `NO_PROXY` values of a service whose list mixes `host:` and `tcp:`
//! entries. A `tcp:` name is reached directly, so the values list it after the
//! services the owner shares a network with, unless a `host:` entry reaches it.

use super::add_proxies;
use super::mod_tests::{env_list, load};

/// `app` has a `host:` entry, which sets the proxy variables, and a `tcp:` name.
/// `db` shares its network, so it is a peer.
const MIXED: &str = "services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
      - tcp: \"API.example.com:8443\"
  db:
    image: x
    networks: [inside]
networks:
  inside:
    internal: true
";

#[test]
fn a_tcp_name_of_a_mixed_list_is_listed_in_no_proxy_after_the_peers() {
	let mut file = load(MIXED);
	let env = env_list(&file.services["app"]);
	assert!(
		env.contains(&"NO_PROXY=localhost,127.0.0.1,::1,db,api.example.com".to_string()),
		"{env:?}"
	);
	assert!(
		env.contains(&"no_proxy=localhost,127.0.0.1,::1,db,api.example.com".to_string()),
		"{env:?}"
	);
	// A file loaded again keeps each value once: the record of the first load is
	// compared with the names `NO_PROXY` lists now, so it is not taken for the author's.
	add_proxies(&mut file).unwrap();
	let again = env_list(&file.services["app"]);
	for var in ["NO_PROXY=", "no_proxy="] {
		assert_eq!(
			again.iter().filter(|e| e.starts_with(var)).count(),
			1,
			"{again:?}"
		);
	}
}

/// `app` allows `*.example.com` through the proxy and has the `tcp:` entry
/// `tcp`. `db` shares its network, so it is a peer.
fn wildcard_with_tcp(tcp: &str) -> String {
	format!(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: \"*.example.com\"\n      - tcp: \"{tcp}\"\n  db:\n    image: x\n    networks: [inside]\nnetworks:\n  inside:\n    internal: true\n"
	)
}

/// The `NO_PROXY` values of `app` in `file` are `expected`, in both spellings.
fn assert_no_proxy(file: &crate::compose::types::ComposeFile, expected: &str) {
	let env = env_list(&file.services["app"]);
	for var in ["NO_PROXY=", "no_proxy="] {
		let value = format!("{var}{expected}");
		assert!(env.contains(&value), "{env:?}");
	}
}

#[test]
fn a_tcp_name_above_a_wildcard_host_is_left_out_of_no_proxy() {
	let file = load(&wildcard_with_tcp("example.com:8443"));
	assert_no_proxy(&file, "localhost,127.0.0.1,::1,db");
}

#[test]
fn a_tcp_name_under_a_wildcard_host_is_left_out_of_no_proxy() {
	let file = load(&wildcard_with_tcp("api.example.com:8443"));
	assert_no_proxy(&file, "localhost,127.0.0.1,::1,db");
}

/// `app` allows `api.example.com` as a host, and names the same host again as a
/// `tcp:` entry in other letters. Names are case-insensitive, so the `tcp:` name is
/// left out of `NO_PROXY`: listed, a client would send the allowed name direct.
#[test]
fn a_tcp_name_the_host_entry_reaches_in_other_letters_is_left_out_of_no_proxy() {
	let file = load(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: api.example.com\n      - tcp: \"API.Example.com:8443\"\n  db:\n    image: x\n    networks: [inside]\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert_no_proxy(&file, "localhost,127.0.0.1,::1,db");
}

/// `evilexample.com` does not reach `example.com`, so the `tcp:` name stays in
/// `NO_PROXY`: a name that only ends the same way is not a name under it.
#[test]
fn a_host_that_only_shares_a_suffix_does_not_reach_a_tcp_name() {
	let file = load(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: evilexample.com\n      - tcp: \"example.com:443\"\n  db:\n    image: x\n    networks: [inside]\nnetworks:\n  inside:\n    internal: true\n",
	);
	assert_no_proxy(&file, "localhost,127.0.0.1,::1,db,example.com");
}
