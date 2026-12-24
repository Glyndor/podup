//! Records: what a reload trusts of a generated proxy's `x-podup-egress-added`.
//! A recorded pair is acted on only where it is what the synthesis writes for
//! the owner now; anything else, including a name outside the managed set, is
//! left alone.

use super::add_proxies;
use super::mod_tests::load;
use super::reload_tests::{env_value, with_app_env, APP_INSIDE};
use crate::compose::types::ComposeFile;

fn record_of(file: &ComposeFile, proxy: &str) -> serde_yaml::Mapping {
	file.services[proxy].unknown["x-podup-egress-added"]
		.as_mapping()
		.cloned()
		.unwrap_or_default()
}

#[test]
fn the_record_holds_only_the_variables_attach_set() {
	let file = with_app_env("HTTPS_PROXY=http://mine:1");
	let record = record_of(&file, "app-egress");
	let keys: Vec<&str> = record.keys().filter_map(|k| k.as_str()).collect();
	assert!(!keys.contains(&"HTTPS_PROXY"), "{keys:?}");
	for key in [
		"HTTP_PROXY",
		"https_proxy",
		"http_proxy",
		"NO_PROXY",
		"no_proxy",
	] {
		assert!(keys.contains(&key), "{keys:?}");
	}
	assert_eq!(
		record["HTTP_PROXY"].as_str(),
		Some("http://app-egress:3128")
	);
}

#[test]
fn a_record_that_is_not_a_mapping_removes_no_author_variable() {
	let mut file = load(APP_INSIDE);
	file.services.get_mut("app-egress").unwrap().unknown.insert(
		"x-podup-egress-added".to_string(),
		serde_yaml::Value::String("oops".to_string()),
	);
	let generated = env_value(&file, "app", "HTTP_PROXY");
	add_proxies(&mut file).unwrap();
	assert_eq!(env_value(&file, "app", "HTTP_PROXY"), generated);
}

#[test]
fn a_record_with_foreign_or_non_string_entries_removes_nothing() {
	let mut file = load(APP_INSIDE);
	let mut record = serde_yaml::Mapping::new();
	record.insert("FOO".into(), "bar".into());
	record.insert("HTTP_PROXY".into(), serde_yaml::Value::Number(5.into()));
	file.services.get_mut("app-egress").unwrap().unknown.insert(
		"x-podup-egress-added".to_string(),
		serde_yaml::Value::Mapping(record),
	);
	let generated = env_value(&file, "app", "HTTP_PROXY");
	add_proxies(&mut file).unwrap();
	assert_eq!(env_value(&file, "app", "HTTP_PROXY"), generated);
}

#[test]
fn a_hand_written_record_does_not_remove_an_author_value() {
	let mut file = with_app_env("HTTP_PROXY=http://mine:1");
	let mut record = serde_yaml::Mapping::new();
	record.insert("HTTP_PROXY".into(), "http://mine:1".into());
	file.services.get_mut("app-egress").unwrap().unknown.insert(
		"x-podup-egress-added".to_string(),
		serde_yaml::Value::Mapping(record),
	);
	add_proxies(&mut file).unwrap();
	assert_eq!(
		env_value(&file, "app", "HTTP_PROXY").as_deref(),
		Some("http://mine:1")
	);
}

#[test]
fn a_record_naming_an_unmanaged_variable_removes_nothing() {
	let mut file = with_app_env("DATABASE_URL=postgres://db");
	let mut record = serde_yaml::Mapping::new();
	record.insert("DATABASE_URL".into(), "postgres://db".into());
	file.services.get_mut("app-egress").unwrap().unknown.insert(
		"x-podup-egress-added".to_string(),
		serde_yaml::Value::Mapping(record),
	);
	add_proxies(&mut file).unwrap();
	assert_eq!(
		env_value(&file, "app", "DATABASE_URL").as_deref(),
		Some("postgres://db")
	);
}

#[test]
fn a_record_naming_no_proxy_with_a_value_the_synthesis_does_not_produce_removes_nothing() {
	let mut file = with_app_env("NO_PROXY=localhost,127.0.0.1,::1,corp");
	let mut record = serde_yaml::Mapping::new();
	record.insert("NO_PROXY".into(), "localhost,127.0.0.1,::1,corp".into());
	file.services.get_mut("app-egress").unwrap().unknown.insert(
		"x-podup-egress-added".to_string(),
		serde_yaml::Value::Mapping(record),
	);
	add_proxies(&mut file).unwrap();
	assert_eq!(
		env_value(&file, "app", "NO_PROXY").as_deref(),
		Some("localhost,127.0.0.1,::1,corp")
	);
}

#[test]
fn a_record_with_a_non_string_key_removes_nothing() {
	let mut file = with_app_env("HTTP_PROXY=http://app-egress:3128");
	let mut record = serde_yaml::Mapping::new();
	record.insert(
		serde_yaml::Value::Number(1.into()),
		"http://app-egress:3128".into(),
	);
	file.services.get_mut("app-egress").unwrap().unknown.insert(
		"x-podup-egress-added".to_string(),
		serde_yaml::Value::Mapping(record),
	);
	add_proxies(&mut file).unwrap();
	assert_eq!(
		env_value(&file, "app", "HTTP_PROXY").as_deref(),
		Some("http://app-egress:3128")
	);
}
