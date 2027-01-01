//! The addresses of `tcp:` names, looked up when a run starts.
//!
//! The declaration gives a name and a port; the proxy never resolves it. At
//! `up` each name is looked up once, with a deadline, and every address it
//! returns is admitted with the rule the proxy applies to a destination. A
//! name that resolves to nothing, to an address the proxy refuses, or does
//! not answer in time fails the run for its service. Repeating `up` picks up
//! a destination that has moved.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::time::Duration;

use podup_egress::address::{admit, lifted_for_private, Denied};

use super::config_name;
use super::rules_file::{proxy_reads, rules_file_with, tcp_names, Targets};
use super::PROXY_RULES_VERSION;
use futures_util::{stream, StreamExt};

use crate::compose::types::ComposeFile;
use crate::error::{ComposeError, Result};

/// The most time one lookup may take.
pub(crate) const LOOKUP_DEADLINE: Duration = Duration::from_secs(5);

/// How many lookups run at once.
const LOOKUP_CONCURRENCY: usize = 8;

/// `resolve_targets` for the services a run starts: an inactive declaration is
/// not looked up, so it cannot fail a run that does not start it.
pub(crate) async fn resolve_targets_for(
	file: &mut ComposeFile,
	enabled: &HashSet<String>,
) -> Result<()> {
	resolve_targets_inner(
		file,
		Some(enabled),
		LOOKUP_DEADLINE,
		system_lookup,
		PROXY_RULES_VERSION,
	)
	.await
}

/// The services, deadline and lookup given, for tests: only the services in `enabled` are looked up.
#[cfg(test)]
pub(crate) async fn resolve_targets_scoped_with<L, F>(
	file: &mut ComposeFile,
	enabled: &HashSet<String>,
	deadline: Duration,
	lookup: L,
) -> Result<()>
where
	L: Fn(String, u16) -> F,
	F: Future<Output = io::Result<Vec<IpAddr>>>,
{
	resolve_targets_inner(file, Some(enabled), deadline, lookup, PROXY_RULES_VERSION).await
}

/// The deadline and the lookup given, for tests.
#[cfg(test)]
pub(crate) async fn resolve_targets_with<L, F>(
	file: &mut ComposeFile,
	deadline: Duration,
	lookup: L,
) -> Result<()>
where
	L: Fn(String, u16) -> F,
	F: Future<Output = io::Result<Vec<IpAddr>>>,
{
	resolve_targets_inner(file, None, deadline, lookup, PROXY_RULES_VERSION).await
}

/// `resolve_targets_with` for a proxy that reads rules version `proxy_version`,
/// for tests that stand in for an older pinned proxy.
#[cfg(test)]
pub(crate) async fn resolve_targets_for_proxy<L, F>(
	file: &mut ComposeFile,
	deadline: Duration,
	lookup: L,
	proxy_version: u8,
) -> Result<()>
where
	L: Fn(String, u16) -> F,
	F: Future<Output = io::Result<Vec<IpAddr>>>,
{
	resolve_targets_inner(file, None, deadline, lookup, proxy_version).await
}

async fn resolve_targets_inner<L, F>(
	file: &mut ComposeFile,
	enabled: Option<&HashSet<String>>,
	deadline: Duration,
	lookup: L,
	proxy_version: u8,
) -> Result<()>
where
	L: Fn(String, u16) -> F,
	F: Future<Output = io::Result<Vec<IpAddr>>>,
{
	// Every lookup of the run, in file order; the bound keeps a large file from
	// opening hundreds of queries at once. `buffered` keeps the answers in order,
	// so the first failure reported is the first one in the file.
	let mut jobs: Vec<(String, String, u16, bool)> = Vec::new();
	for (owner, svc) in file
		.services
		.iter()
		.filter(|(name, svc)| svc.egress.is_some() && enabled.is_none_or(|set| set.contains(*name)))
	{
		for (name, port, private) in tcp_names(&svc.egress.clone().unwrap_or_default()) {
			jobs.push((owner.clone(), name, port, private));
		}
	}
	let answers: Vec<Result<Vec<IpAddr>>> = stream::iter(jobs.clone())
		.map(|(owner, name, port, private)| {
			let lookup = &lookup;
			async move { look_up(&owner, &name, port, private, deadline, lookup).await }
		})
		.buffered(LOOKUP_CONCURRENCY)
		.collect()
		.await;
	let mut targets: HashMap<String, Targets> = HashMap::new();
	for ((owner, name, port, _), answer) in jobs.into_iter().zip(answers) {
		let addresses = answer?;
		targets
			.entry(owner)
			.or_default()
			.insert((name, port), addresses);
	}
	let mut updates: Vec<(String, String)> = Vec::new();
	for (owner, svc) in file
		.services
		.iter()
		.filter(|(name, svc)| svc.egress.is_some() && enabled.is_none_or(|set| set.contains(*name)))
	{
		let Some(found) = targets.get(owner) else {
			continue;
		};
		let rules = svc.egress.clone().unwrap_or_default();
		let text = rules_file_with(owner, &rules, found)?;
		proxy_reads(owner, &text, proxy_version)?;
		updates.push((config_name(owner), text));
	}
	for (name, text) in updates {
		let cfg = file.configs.get_mut(&name).ok_or_else(|| {
			ComposeError::Unsupported(format!(
				"the egress rules config '{}' is missing; load the file again",
				crate::error::sanitize_name(&name)
			))
		})?;
		cfg.content = Some(text);
	}
	Ok(())
}

/// One lookup of `name` as a fully qualified name, with the deadline. The
/// addresses come back sorted and without repeats, so the same answer gives
/// the same rules text. `private` is the mark of the entry: it admits the
/// private and shared ranges, and nothing else.
async fn look_up<L, F>(
	owner: &str,
	name: &str,
	port: u16,
	private: bool,
	deadline: Duration,
	lookup: &L,
) -> Result<Vec<IpAddr>>
where
	L: Fn(String, u16) -> F,
	F: Future<Output = io::Result<Vec<IpAddr>>>,
{
	let fail = |reason: String| {
		ComposeError::Unsupported(format!(
			"service '{}' x-podup-egress tcp '{}:{port}': {reason}; the rule is not written, so up stops",
			crate::error::sanitize_name(owner),
			crate::error::sanitize_name(name),
		))
	};
	let found = match tokio::time::timeout(deadline, lookup(format!("{name}."), port)).await {
		Err(_) => {
			return Err(fail(format!(
				"the lookup did not answer within {} s",
				deadline.as_secs()
			)))
		}
		Ok(Err(error)) => return Err(fail(format!("the lookup failed: {error}"))),
		Ok(Ok(found)) => found,
	};
	let mut addresses = found;
	addresses.sort();
	addresses.dedup();
	match admit(&addresses, private) {
		Ok(kept) => Ok(kept),
		Err(Denied::Empty) => Err(fail("the name resolved to no address".to_string())),
		Err(Denied::Address(refused)) => {
			let way_out = if !private && lifted_for_private(refused) {
				"; set private: true on this entry to allow it"
			} else {
				""
			};
			Err(fail(format!(
				"it resolves to an address the proxy refuses ({}), and a rule with a refused address is refused as a whole{way_out}",
				refused.as_str()
			)))
		}
	}
}

/// The resolver of the machine podup runs on.
async fn system_lookup(host: String, port: u16) -> io::Result<Vec<IpAddr>> {
	let addresses = tokio::net::lookup_host((host.as_str(), port)).await?;
	Ok(addresses.map(|address| address.ip()).collect())
}

#[cfg(test)]
#[path = "targets_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "targets_private_tests.rs"]
mod private_tests;

#[cfg(test)]
#[path = "targets_scope_tests.rs"]
mod scope_tests;
