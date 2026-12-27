//! The generated proxy service: the one container with a way out for the
//! service it serves.

use indexmap::IndexMap;
use podup_egress::rules::{normalise_host, Host};

use super::{config_name, in_net, out_net, IMAGE, MARK};
use crate::compose::resolve::egress::split_tcp;
use crate::compose::types::command::Command;
use crate::compose::types::service::EgressRule;
use crate::compose::types::{
	RestartPolicy, Service, ServiceConfigRef, ServiceNetworkConfig, ServiceNetworks, Sysctls,
};

/// Where the rules file is mounted inside the proxy; the proxy reads it from
/// its command line.
const RULES_PATH: &str = "/rules";

/// The user ID the proxy runs as. The image's own user, 65534, is not used: with
/// `userns_mode: auto` that user reserves 65,535 IDs of a 65,536 range, so only
/// one such container fits in it.
pub(in crate::parsing::compose) const PROXY_UID: u32 = 1000;

/// The size of the user-namespace ID block the proxy asks for. A block of 1024
/// IDs covers the proxy's user and leaves room for many proxies in one range.
pub(in crate::parsing::compose) const PROXY_ID_RANGE: u32 = 1024;

/// The sysctl that lets a proxy listen on a port below 1024 without root.
const LOW_PORTS_SYSCTL: &str = "net.ipv4.ip_unprivileged_port_start=0";

/// Build the proxy for `owner`, whose declaration is `rules`. The proxy is on
/// the owner's internal network, with the names of its `tcp:` entries as
/// aliases, and on its own outbound network.
pub(super) fn build(owner: &str, owner_svc: &Service, rules: &[EgressRule]) -> Service {
	let mut networks = IndexMap::new();
	let aliases = tcp_aliases(rules);
	networks.insert(
		in_net(owner),
		Some(ServiceNetworkConfig {
			aliases: (!aliases.is_empty()).then_some(aliases),
			..Default::default()
		}),
	);
	networks.insert(out_net(owner), None);
	let low_ports = tcp_destinations(rules).iter().any(|(_, port)| *port < 1024);
	let mut unknown = IndexMap::new();
	unknown.insert(
		MARK.to_string(),
		serde_yaml::Value::String(owner.to_string()),
	);
	Service {
		image: Some(IMAGE.to_string()),
		user: Some(format!("{PROXY_UID}:{PROXY_UID}")),
		command: Some(Command::Exec(vec![RULES_PATH.to_string()])),
		configs: vec![ServiceConfigRef::Long {
			source: config_name(owner),
			target: Some(RULES_PATH.to_string()),
			uid: Some(PROXY_UID.to_string()),
			gid: Some(PROXY_UID.to_string()),
			mode: Some(0o444),
		}],
		networks: ServiceNetworks::Map(networks),
		read_only: Some(true),
		cap_drop: vec!["ALL".to_string()],
		security_opt: vec!["no-new-privileges:true".to_string()],
		mem_limit: Some("64m".to_string()),
		memswap_limit: Some("64m".to_string()),
		userns_mode: Some(format!("auto:size={PROXY_ID_RANGE}")),
		init: Some(true),
		cpus: Some("0.5".to_string()),
		pids_limit: Some(64),
		restart: Some(RestartPolicy::UnlessStopped),
		profiles: owner_svc.profiles.clone(),
		sysctls: if low_ports {
			Sysctls::List(vec![LOW_PORTS_SYSCTL.to_string()])
		} else {
			Sysctls::Empty
		},
		unknown,
		..Default::default()
	}
}

/// The `host:port` of each `tcp:` entry, in file order.
pub(super) fn tcp_destinations(rules: &[EgressRule]) -> Vec<(String, u16)> {
	rules
		.iter()
		.filter_map(|rule| rule.tcp.as_deref())
		.filter_map(split_tcp)
		.filter_map(|(host, port)| Some((host.to_string(), port.parse::<u16>().ok()?)))
		.collect()
}

/// The host names of the `tcp:` entries, without repeats. An address gets no
/// alias: a client that dials an address never reaches the proxy's name.
pub(super) fn tcp_aliases(rules: &[EgressRule]) -> Vec<String> {
	let mut names: Vec<String> = Vec::new();
	for (host, _) in tcp_destinations(rules) {
		if let Ok(Host::Name(name)) = normalise_host(&host) {
			if !names.contains(&name) {
				names.push(name);
			}
		}
	}
	names
}

/// Whether a `host:` entry of `rules` allows a name that `NO_PROXY` would match
/// once `name` is listed there. `NO_PROXY` matches a name and every name under
/// it. An exact host is matched when it lies under `name`; a wildcard's names are
/// matched when `name` lies under the wildcard's domain, or when that domain lies
/// under `name`.
pub(super) fn host_entry_reaches(name: &str, rules: &[EgressRule]) -> bool {
	rules
		.iter()
		.filter_map(|rule| rule.host.as_deref())
		.any(|host| {
			let (base, wildcard) = host
				.strip_prefix("*.")
				.map_or((host, false), |rest| (rest, true));
			let Ok(Host::Name(base)) = normalise_host(base) else {
				return false;
			};
			is_under(&base, name) || (wildcard && is_under(name, &base))
		})
}

/// Whether `name` is `domain` itself or a name under it.
fn is_under(name: &str, domain: &str) -> bool {
	name.strip_suffix(domain)
		.is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}
