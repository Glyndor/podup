use super::*;
use crate::policy::{Policy, Source, SourceKind};

#[test]
fn every_listed_name_is_removed_in_any_case_and_with_underscores() {
	for name in [
		"Server",
		"X-Powered-By",
		"X-AspNet-Version",
		"X-AspNetMvc-Version",
		"X-Generator",
		"X-Runtime",
		"X-Powered-CMS",
		"X-Redirect-By",
		"X-Drupal-Cache",
		"X-Drupal-Dynamic-Cache",
		"X-LiteSpeed-Cache",
		"X-LiteSpeed-Tag",
		"x-litespeed-vary",
	] {
		assert!(reveals(name), "{name}");
		assert!(reveals(&name.to_ascii_uppercase()), "{name}");
		assert!(reveals(&name.to_ascii_lowercase()), "{name}");
		assert!(reveals(&name.replace('-', "_")), "{name}");
	}
	assert!(reveals("sErVeR"));
	assert!(reveals("x-POWERED-by"));
}

#[test]
fn look_alikes_are_kept() {
	for name in [
		"X-Server-Timing",
		"Server-Timing",
		"X-Powered-By-Me",
		"X-Runtime-Ms",
		"X-Generator-Version",
		"X-Litespeed",
		"Servers",
		"Content-Type",
	] {
		assert!(!reveals(name), "{name}");
	}
}

#[test]
fn the_headers_that_clients_read_are_kept() {
	for name in [
		"Via",
		"X-Request-Id",
		"X-Pingback",
		"X-Nextjs-Cache",
		"X-Nextjs-Prerender",
		"X-Nextjs-Stale-Time",
		"Set-Cookie",
		"Location",
	] {
		assert!(!reveals(name), "{name}");
	}
}

#[test]
fn an_except_for_a_name_of_this_list_is_an_unknown_rule() {
	let text = "podup-ingress 1\nlisten 8080\nupstream app 3000\npublic-host www.example.com\nexcept hide-server why\n";
	let source = Source {
		name: "f",
		text,
		kind: SourceKind::File,
	};
	let error = Policy::compose(&[source]).unwrap_err().to_string();
	assert_eq!(
		error,
		"f: line 5: except names an unknown rule: hide-server"
	);
}
