//! What a reused volume or network is compared with.
//!
//! `up` reuses a volume or network of the project that already exists and
//! leaves it as it is. The settings the compose file declares for it are
//! compared with what the engine reports for that object, and each setting
//! that differs is logged as a warning that names the object, both values and
//! the commands that apply the file. The driver options and the labels are
//! named by their key only, never by their value, because a driver option can
//! hold a secret. Nothing is removed or created again.
//!
//! The compared settings are the driver, the driver options, the labels, the
//! subnets and their gateways, `enable_ipv6` and `internal`. The IP range, the
//! IPAM driver and options, and `attachable` are not compared. Only what the
//! file writes is compared: a setting the engine does not report is skipped,
//! because the engine may have filled it in on its own. A map the engine omits
//! is read as empty, so a declared key it does not hold is a difference.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde_json::Value;

use crate::compose::types::{IpamConfig, NetworkConfig, VolumeConfig};
use crate::engine::Engine;
use crate::error::{ComposeError, Result};
use crate::libpod::API_PREFIX;

impl Engine {
	/// Warn about each setting `config` declares for the existing volume `name`
	/// that the engine reports differently. The volume keeps its settings.
	pub(in crate::backends::engine) async fn warn_volume_definition(
		&self,
		name: &str,
		config: Option<&VolumeConfig>,
	) -> Result<()> {
		let Some(live) = self.live_record("volume", "volumes", name).await else {
			return Ok(());
		};
		let remedy = format!(
			"run `podup down`, then `podman volume rm {name}` (this deletes its data), then `podup up`"
		);
		warn_differences("volume", name, &volume_differences(config, &live), &remedy);
		Ok(())
	}

	/// Warn about each setting `config` declares for the existing network `name`
	/// that the engine reports differently. The network keeps its settings.
	pub(in crate::backends::engine) async fn warn_network_definition(
		&self,
		name: &str,
		config: Option<&NetworkConfig>,
	) -> Result<()> {
		let Some(live) = self.live_record("network", "networks", name).await else {
			return Ok(());
		};
		let remedy = "run `podup down`, which removes the network, then `podup up`";
		warn_differences("network", name, &network_differences(config, &live), remedy);
		Ok(())
	}

	/// The engine's record of the existing `kind` `name`, for the comparison. A
	/// record that cannot be read is logged and `None` is returned: the reuse
	/// goes on without the comparison, and the object is still reused.
	async fn live_record(&self, kind: &str, api_segment: &str, name: &str) -> Option<Value> {
		match self.inspect_object(api_segment, name).await {
			Ok(live) => live,
			Err(e) => {
				tracing::warn!(
					"{kind} '{name}' already exists, but its settings could not be read, so they were not compared with the compose file: {e}. podup keeps the existing {kind} as it is."
				);
				None
			}
		}
	}

	/// Inspect `<api_segment>/<name>/json`. A 404 is `None`; any other failure
	/// propagates, as the ownership check does.
	async fn inspect_object(&self, api_segment: &str, name: &str) -> Result<Option<Value>> {
		let path = format!(
			"{API_PREFIX}/{api_segment}/{}/json",
			crate::libpod::urlencoded(name)
		);
		match self.client.get_json::<Value>(&path).await {
			Ok(value) => Ok(Some(value)),
			Err(e) if e.is_status(404) => Ok(None),
			Err(e) => Err(ComposeError::Podman(e)),
		}
	}
}

/// The differences between a volume the file declares and the engine's record
/// of it. An unset driver is `local`, as `up` creates it.
fn volume_differences(config: Option<&VolumeConfig>, live: &Value) -> Vec<String> {
	let default = VolumeConfig::default();
	let config = config.unwrap_or(&default);
	let mut out = Vec::new();
	let driver = config.driver.as_deref().unwrap_or("local");
	check(
		&mut out,
		"driver",
		driver,
		field(live, &["/Driver", "/driver"]).and_then(Value::as_str),
	);
	check_map(
		&mut out,
		"driver_opts",
		&config.driver_opts,
		field(live, &["/Options", "/options"]),
	);
	check_map(
		&mut out,
		"labels",
		&config.labels.to_map(),
		field(live, &["/Labels", "/labels"]),
	);
	out
}

/// The differences between a network the file declares and the engine's
/// record of it. An unset driver is `bridge`, as `up` creates it. The
/// `isolate` default is left out: it is not written by the file.
fn network_differences(config: Option<&NetworkConfig>, live: &Value) -> Vec<String> {
	let default = NetworkConfig::default();
	let config = config.unwrap_or(&default);
	let mut out = Vec::new();
	let driver = config.driver.as_deref().unwrap_or("bridge");
	check(
		&mut out,
		"driver",
		driver,
		field(live, &["/driver", "/Driver"]).and_then(Value::as_str),
	);
	check_map(
		&mut out,
		"driver_opts",
		&config.driver_opts,
		field(live, &["/options", "/Options"]),
	);
	check_map(
		&mut out,
		"labels",
		&config.labels.to_map(),
		field(live, &["/labels", "/Labels"]),
	);
	check_subnets(&mut out, config.ipam.as_ref(), live);
	if let Some(declared) = config.enable_ipv6 {
		let live = field(live, &["/ipv6_enabled"]).and_then(Value::as_bool);
		check(&mut out, "enable_ipv6", declared, live);
	}
	if let Some(declared) = config.internal {
		let live = field(live, &["/internal", "/Internal"]).and_then(Value::as_bool);
		check(&mut out, "internal", declared, live);
	}
	out
}

/// Each subnet the file declares must be among the engine's subnets, with the
/// gateway the file gives for it. A pool without a subnet is not compared.
fn check_subnets(out: &mut Vec<String>, declared: Option<&IpamConfig>, live: &Value) {
	let Some(ipam) = declared else {
		return;
	};
	let empty = Vec::new();
	let live_subnets = field(live, &["/subnets", "/Subnets"])
		.and_then(Value::as_array)
		.unwrap_or(&empty);
	for pool in &ipam.config {
		let Some(subnet) = pool.subnet.as_deref() else {
			continue;
		};
		let entry = live_subnets.iter().find(|s| {
			s.get("subnet")
				.and_then(Value::as_str)
				.is_some_and(|engine_subnet| same_cidr(engine_subnet, subnet))
		});
		match (entry, pool.gateway.as_deref()) {
			(None, _) => out.push(format!(
				"subnet {subnet:?} is in the compose file and not in the engine"
			)),
			(Some(entry), Some(gateway)) => {
				let live_gateway = entry.get("gateway").and_then(Value::as_str);
				if let Some(have) = live_gateway.filter(|have| !same_address(have, gateway)) {
					out.push(format!(
						"gateway of subnet {subnet:?} is {gateway:?} in the compose file and {have:?} in the engine"
					));
				}
			}
			(Some(_), None) => {}
		}
	}
}

/// Whether two CIDR strings name the same network: the same prefix length and
/// the same address once the host bits are cleared. A string that is not a
/// CIDR is compared as text.
fn same_cidr(a: &str, b: &str) -> bool {
	match (cidr_network(a), cidr_network(b)) {
		(Some(x), Some(y)) => x == y,
		_ => a == b,
	}
}

/// Whether two addresses are the same, whatever the case of their digits or
/// their zero compression. A string that is not an address is compared as text.
fn same_address(a: &str, b: &str) -> bool {
	match (a.parse::<IpAddr>(), b.parse::<IpAddr>()) {
		(Ok(x), Ok(y)) => x == y,
		_ => a == b,
	}
}

/// The network `text` denotes, as its address with the host bits cleared and
/// its prefix length. `None` when `text` is not a CIDR of an address family.
fn cidr_network(text: &str) -> Option<(IpAddr, u8)> {
	let (address, bits) = text.split_once('/')?;
	let bits: u8 = bits.parse().ok()?;
	match address.parse::<IpAddr>().ok()? {
		IpAddr::V4(v4) if bits <= 32 => {
			let mask = u32::MAX.checked_shl(u32::from(32 - bits)).unwrap_or(0);
			Some((IpAddr::V4(Ipv4Addr::from(u32::from(v4) & mask)), bits))
		}
		IpAddr::V6(v6) if bits <= 128 => {
			let mask = u128::MAX.checked_shl(u32::from(128 - bits)).unwrap_or(0);
			Some((IpAddr::V6(Ipv6Addr::from(u128::from(v6) & mask)), bits))
		}
		_ => None,
	}
}

/// The first of `pointers` that `live` carries.
fn field<'a>(live: &'a Value, pointers: &[&str]) -> Option<&'a Value> {
	pointers.iter().find_map(|p| live.pointer(p))
}

/// Record a difference when the engine reports a value other than the declared
/// one. A value the engine does not report is not compared.
fn check<T: PartialEq + std::fmt::Debug>(
	out: &mut Vec<String>,
	setting: &str,
	declared: T,
	live: Option<T>,
) {
	if let Some(live) = live.filter(|live| *live != declared) {
		out.push(format!(
			"{setting} is {declared:?} in the compose file and {live:?} in the engine"
		));
	}
}

/// Record a difference for each key the file declares whose value the engine
/// differs from or does not hold. Only the key is named, never a value: a
/// driver option can hold a password. Keys are visited in order, so the
/// warning is stable.
fn check_map(
	out: &mut Vec<String>,
	setting: &str,
	declared: &HashMap<String, String>,
	live: Option<&Value>,
) {
	let mut keys: Vec<&String> = declared.keys().collect();
	keys.sort();
	for key in keys {
		let want = declared[key].as_str();
		let have = live.and_then(|map| map.get(key.as_str()));
		let key = crate::error::sanitize_name(key);
		match have {
			Some(have) if have.as_str() == Some(want) => {}
			Some(_) => out.push(format!(
				"{setting}.{key} differs between the compose file and the engine"
			)),
			None => out.push(format!(
				"{setting}.{key} is in the compose file and not in the engine"
			)),
		}
	}
}

/// Log one warning for the object `name` of `kind` when `differences` is not
/// empty. Nothing is logged for an object that matches the file.
fn warn_differences(kind: &str, name: &str, differences: &[String], remedy: &str) {
	if differences.is_empty() {
		return;
	}
	tracing::warn!(
		"{kind} '{name}' already exists with settings that differ from the compose file: {}. \
		 podup keeps the existing {kind} as it is. To apply the file, {remedy}.",
		differences.join("; ")
	);
}

#[cfg(all(test, unix))]
#[path = "definition_tests.rs"]
mod tests;
