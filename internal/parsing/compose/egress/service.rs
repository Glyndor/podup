//! The changes a generated proxy makes to the service it serves: the network
//! the service joins, the dependency on the proxy, and the proxy variables.

use indexmap::IndexMap;
use serde_yaml::Value;

use crate::compose::types::{
	DependsOn, DependsOnCondition, EnvVars, Service, ServiceCondition, ServiceNetworks,
};

/// The key on a generated proxy that records the variables `attach` set on its
/// service, with the exact values. `detach` acts only on these, so it never
/// has to guess which values were generated and which the author wrote.
pub(super) const ADDED_KEY: &str = "x-podup-egress-added";

/// The variables that point a client at the proxy, in the order they are written.
pub(super) const PROXY_VARS: [&str; 4] = ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"];

/// The variables that list the names which go direct, not through the proxy.
pub(super) const NO_PROXY_VARS: [&str; 2] = ["NO_PROXY", "no_proxy"];

/// The start of the no-proxy list: the loopback names never go through a proxy.
pub(super) const NO_PROXY_BASE: &str = "localhost,127.0.0.1,::1";

/// Drop `key` from a field that is written in one of three forms: absent, a
/// list of names, or a map keyed by name. `networks:` and `depends_on:` both
/// take this form, so both are read by this one macro.
macro_rules! drop_key_from {
	($field:expr, $kind:ident, $key:expr) => {{
		let (list, map) = match $field {
			$kind::Empty => (None, None),
			$kind::List(names) => (Some(names), None),
			$kind::Map(map) => (None, Some(map)),
		};
		drop_key(list, map, $key);
	}};
}

/// Connect `svc` to the proxy: join its internal `network`, wait for the
/// `proxy`, and, when the declaration names a host, point the proxy
/// variables at `proxy_url`. `peers` are the services that share a network
/// with `svc`; they are listed in the no-proxy variables. Returns the
/// variables it set, with their values; a variable the author set is left alone
/// and not returned.
pub(super) fn attach(
	svc: &mut Service,
	proxy: &str,
	network: &str,
	proxy_url: &str,
	peers: &[String],
	with_env: bool,
) -> Vec<(String, String)> {
	attach_network(&mut svc.networks, network);
	add_dependency(&mut svc.depends_on, proxy);
	let mut added = Vec::new();
	if with_env {
		let no_proxy = no_proxy_value(peers);
		for var in PROXY_VARS {
			if set_unless_set(&mut svc.environment, var, proxy_url) {
				added.push((var.to_string(), proxy_url.to_string()));
			}
		}
		for var in NO_PROXY_VARS {
			if set_unless_set(&mut svc.environment, var, &no_proxy) {
				added.push((var.to_string(), no_proxy.clone()));
			}
		}
	}
	added
}

/// Undo `attach` for a proxy that an earlier load generated, given the
/// variables it recorded. A variable still holding the recorded value is
/// removed; one that starts with it and a comma has its author's rest put
/// back exactly; anything else is the author's and is left as it is.
pub(super) fn detach(svc: &mut Service, proxy: &str, network: &str, added: &[(String, String)]) {
	drop_key_from!(&mut svc.networks, ServiceNetworks, network);
	// An author's entry on the proxy keeps its condition, so only the entry in the
	// shape `add_dependency` writes is removed.
	if let DependsOn::Map(map) = &mut svc.depends_on {
		if map.get(proxy).is_some_and(is_generated_dependency) {
			map.shift_remove(proxy);
		}
	} else {
		drop_key_from!(&mut svc.depends_on, DependsOn, proxy);
	}
	// `attach` widens an absent field to a list or a map; once nothing is left in
	// it, the field is absent again, as the author wrote it.
	if matches!(&svc.networks, ServiceNetworks::List(names) if names.is_empty())
		|| matches!(&svc.networks, ServiceNetworks::Map(map) if map.is_empty())
	{
		svc.networks = ServiceNetworks::Empty;
	}
	if matches!(&svc.depends_on, DependsOn::List(names) if names.is_empty())
		|| matches!(&svc.depends_on, DependsOn::Map(map) if map.is_empty())
	{
		svc.depends_on = DependsOn::Empty;
	}
	for (var, value) in added {
		let Some(current) = env_value(&svc.environment, var) else {
			continue;
		};
		if current == *value {
			remove_env(&mut svc.environment, var);
		} else if let Some(rest) = current
			.strip_prefix(value.as_str())
			.and_then(|rest| rest.strip_prefix(','))
		{
			replace_env(&mut svc.environment, var, rest);
		}
	}
}

/// The variables an earlier load recorded on a generated proxy, with their
/// values, kept only where the record matches `synthesized`: the variables and
/// values `attach` would write for this owner now. A record is never trusted as
/// written, so one edited by hand or copied from another file changes nothing.
pub(super) fn recorded(proxy: &Service, synthesized: &[(String, String)]) -> Vec<(String, String)> {
	let Some(map) = proxy.unknown.get(ADDED_KEY).and_then(Value::as_mapping) else {
		return Vec::new();
	};
	map.iter()
		.filter_map(|(key, value)| Some((key.as_str()?, value.as_str()?)))
		.filter(|(key, value)| {
			synthesized
				.iter()
				.any(|(name, expected)| name == key && expected == value)
		})
		.map(|(key, value)| (key.to_string(), value.to_string()))
		.collect()
}

/// Store what `attach` set on the proxy, under [`ADDED_KEY`].
pub(super) fn record(proxy: &mut Service, added: &[(String, String)]) {
	let map = added
		.iter()
		.map(|(key, value)| (Value::String(key.clone()), Value::String(value.clone())))
		.collect();
	proxy
		.unknown
		.insert(ADDED_KEY.to_string(), Value::Mapping(map));
}

/// The proxy as it is compared with a freshly built one: without the record,
/// which depends on the author's environment and is checked by `detach` alone.
pub(super) fn without_record(proxy: &Service) -> Service {
	let mut copy = proxy.clone();
	copy.unknown.shift_remove(ADDED_KEY);
	copy
}

/// The value of the no-proxy variables: the loopback names, then each peer.
pub(super) fn no_proxy_value(peers: &[String]) -> String {
	let mut value = NO_PROXY_BASE.to_string();
	for peer in peers {
		value.push(',');
		value.push_str(peer);
	}
	value
}

fn attach_network(networks: &mut ServiceNetworks, name: &str) {
	match networks {
		ServiceNetworks::Empty => *networks = ServiceNetworks::List(vec![name.to_string()]),
		ServiceNetworks::List(names) => {
			if !names.iter().any(|n| n == name) {
				names.push(name.to_string());
			}
		}
		ServiceNetworks::Map(map) => {
			map.entry(name.to_string()).or_insert(None);
		}
	}
}

/// Drop `key` from whichever form a list-or-map field holds: the list of names,
/// or the map keyed by name. Both `networks:` and `depends_on:` are read this way.
fn drop_key<V>(list: Option<&mut Vec<String>>, map: Option<&mut IndexMap<String, V>>, key: &str) {
	if let Some(names) = list {
		names.retain(|n| n != key);
	}
	if let Some(map) = map {
		map.shift_remove(key);
	}
}

/// Add the proxy as a dependency that starts first and restarts the service
/// when it restarts. The short forms are widened to the long form.
fn add_dependency(depends: &mut DependsOn, proxy: &str) {
	let mut map: IndexMap<String, DependsOnCondition> = match std::mem::take(depends) {
		DependsOn::Empty => IndexMap::new(),
		DependsOn::List(names) => names
			.into_iter()
			.map(|name| (name, started(None)))
			.collect(),
		DependsOn::Map(map) => map,
	};
	match map.get_mut(proxy) {
		// The author's own entry: its condition stays, and only `restart` is set.
		Some(entry) => entry.restart = Some(true),
		None => {
			map.insert(proxy.to_string(), started(Some(true)));
		}
	}
	*depends = DependsOn::Map(map);
}

/// True for the entry `add_dependency` writes: started, restarted with its owner.
fn is_generated_dependency(entry: &DependsOnCondition) -> bool {
	entry.condition == ServiceCondition::ServiceStarted
		&& entry.restart == Some(true)
		&& entry.required.is_none()
}

fn started(restart: Option<bool>) -> DependsOnCondition {
	DependsOnCondition {
		condition: ServiceCondition::ServiceStarted,
		restart,
		required: None,
	}
}

/// The value of an environment variable: `None` when it is absent, bare, or
/// null in the map form.
fn env_value(env: &EnvVars, key: &str) -> Option<String> {
	match env {
		EnvVars::Empty => None,
		EnvVars::List(entries) => entries
			.iter()
			.find(|e| entry_key(e) == key)
			.and_then(|e| e.split_once('=').map(|(_, v)| v.to_string())),
		EnvVars::Map(map) => match map.get(key)? {
			Some(serde_yaml::Value::String(s)) => Some(s.clone()),
			_ => None,
		},
	}
}

/// True when the variable is set in either form, a bare `KEY` included.
fn env_has(env: &EnvVars, key: &str) -> bool {
	match env {
		EnvVars::Empty => false,
		EnvVars::List(entries) => entries.iter().any(|e| entry_key(e) == key),
		EnvVars::Map(map) => map.contains_key(key),
	}
}

/// Set the variable unless the author already set it. Returns whether it set it.
fn set_unless_set(env: &mut EnvVars, key: &str, value: &str) -> bool {
	if env_has(env, key) {
		return false;
	}
	match env {
		EnvVars::Empty => {
			*env = EnvVars::List(vec![format!("{key}={value}")]);
		}
		EnvVars::List(entries) => entries.push(format!("{key}={value}")),
		EnvVars::Map(map) => {
			map.insert(
				key.to_string(),
				Some(serde_yaml::Value::String(value.to_string())),
			);
		}
	}
	true
}

/// Replace the value of a variable that is already set, in place.
fn replace_env(env: &mut EnvVars, key: &str, value: &str) {
	match env {
		EnvVars::Empty => {}
		EnvVars::List(entries) => {
			if let Some(entry) = entries.iter_mut().find(|e| entry_key(e) == key) {
				*entry = format!("{key}={value}");
			}
		}
		EnvVars::Map(map) => {
			map.insert(
				key.to_string(),
				Some(serde_yaml::Value::String(value.to_string())),
			);
		}
	}
}

fn remove_env(env: &mut EnvVars, key: &str) {
	match env {
		EnvVars::Empty => {}
		EnvVars::List(entries) => entries.retain(|e| entry_key(e) != key),
		EnvVars::Map(map) => {
			map.shift_remove(key);
		}
	}
}

fn entry_key(entry: &str) -> &str {
	entry.split_once('=').map_or(entry, |(key, _)| key)
}
