use crate::compose::types::{
	DependsOn, DependsOnCondition, EnvFile, EnvVars, Labels, Service, ServiceCondition,
	StringOrList,
};

use super::collections::{
	merge_block, merge_devices, merge_networks, merge_sysctls, merge_volumes,
};
use super::keyed::{config_key, merge_keyed, port_key, secret_key};

pub(in crate::parsing::compose) fn merge_service(
	mut base: Service,
	mut override_svc: Service,
) -> Service {
	if let Some(tag) = override_svc.umask_merge_tag {
		base.umask = None;
		if matches!(tag, crate::compose::tags::MergeTag::Reset) {
			override_svc.umask = None;
		}
	}
	fn opt<T>(o: Option<T>, b: Option<T>) -> Option<T> {
		o.or(b)
	}

	fn merge_envvars(base: EnvVars, over: EnvVars) -> EnvVars {
		if matches!(over, EnvVars::Empty) && !matches!(base, EnvVars::Empty) {
			return base;
		}
		if matches!(base, EnvVars::Empty) {
			return over;
		}
		let mut merged: indexmap::IndexMap<String, Option<serde_yaml::Value>> =
			indexmap::IndexMap::new();
		for (k, v) in base.to_map() {
			merged.insert(k, v.map(serde_yaml::Value::String));
		}
		for (k, v) in over.to_map() {
			merged.insert(k, v.map(serde_yaml::Value::String));
		}
		EnvVars::Map(merged)
	}

	fn merge_labels(base: Labels, over: Labels) -> Labels {
		if base.is_empty() && over.is_empty() {
			return Labels::Empty;
		}
		let mut map: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
		for (k, v) in base.to_map() {
			map.insert(k, v);
		}
		for (k, v) in over.to_map() {
			map.insert(k, v);
		}
		Labels::Map(map)
	}

	fn merge_vec<T: Clone + serde::Serialize>(base: Vec<T>, over: Vec<T>) -> Vec<T> {
		// Compose `extends` combines sequences: base items first, then the
		// extending service's items, dropping exact duplicates. Equality is by
		// serialized form so the element types need not implement PartialEq.
		let mut seen: std::collections::HashSet<String> = base
			.iter()
			.filter_map(|item| serde_yaml::to_string(item).ok())
			.collect();
		let mut out = base;
		for item in over {
			// `insert` is false when the key was already there.
			if let Ok(key) = serde_yaml::to_string(&item) {
				if !seen.insert(key) {
					continue;
				}
			}
			out.push(item);
		}
		out
	}

	/// Append, do not replace. docker compose concatenates these sequences
	/// across `-f` and `extends`; replacing silently dropped the base's entries,
	/// so an override adding one nameserver removed every other one.
	fn merge_sol(base: StringOrList, over: StringOrList) -> StringOrList {
		if over.is_empty() {
			return base;
		}
		if base.is_empty() {
			return over;
		}
		let mut out = base.to_list();
		let mut seen: std::collections::HashSet<String> = out.iter().cloned().collect();
		for item in over.to_list() {
			if seen.insert(item.clone()) {
				out.push(item);
			}
		}
		StringOrList::List(out)
	}

	/// Append, do not replace: docker compose reads the base's env files *and*
	/// the override's, in order. Replacing meant an override adding one file
	/// silently stopped loading every other one.
	fn merge_env_file(base: EnvFile, over: EnvFile) -> EnvFile {
		if over.is_empty() {
			return base;
		}
		if base.is_empty() {
			return over;
		}
		// A path both files list is one entry, and the later one wins in place, so
		// a later `required: false` is not lost behind an earlier bare path.
		EnvFile::List(merge_keyed(base.to_entries(), over.to_entries(), |e| {
			Some(e.path().to_string())
		}))
	}

	// compose-go unions `depends_on` across `extends`: the base's dependencies and
	// the extending service's are both kept, the override winning per service key
	// (same rule as `environment`). A bare-list entry canonicalizes to the default
	// `service_started` condition, which matches `DependsOn`'s list-form defaults.
	fn merge_depends_on(base: DependsOn, over: DependsOn) -> DependsOn {
		if matches!(over, DependsOn::Empty) {
			return base;
		}
		if matches!(base, DependsOn::Empty) {
			return over;
		}
		fn to_map(d: DependsOn) -> indexmap::IndexMap<String, DependsOnCondition> {
			match d {
				DependsOn::Empty => indexmap::IndexMap::new(),
				// A list entry is what docker reads it as before merging: started
				// and required. `restart` is left unset, so an earlier one stays.
				DependsOn::List(v) => v
					.into_iter()
					.map(|name| {
						(
							name,
							DependsOnCondition {
								condition: ServiceCondition::ServiceStarted,
								restart: None,
								required: Some(true),
							},
						)
					})
					.collect(),
				DependsOn::Map(m) => m,
			}
		}
		// Field by field, as `docker compose config` 5.7.0 does: the later
		// condition wins, and a `restart` or `required` it leaves out keeps the
		// earlier file's.
		let mut merged = to_map(base);
		for (k, v) in to_map(over) {
			match merged.get_mut(&k) {
				Some(earlier) => {
					earlier.condition = v.condition;
					earlier.restart = v.restart.or(earlier.restart);
					earlier.required = v.required.or(earlier.required);
				}
				None => {
					merged.insert(k, v);
				}
			}
		}
		DependsOn::Map(merged)
	}

	let pull_refresh_after_reset = override_svc.pull_refresh_after_reset
		|| (override_svc.pull_refresh_after.is_none() && base.pull_refresh_after_reset);
	let command_reset =
		override_svc.command_reset || (override_svc.command.is_none() && base.command_reset);
	let entrypoint_reset = override_svc.entrypoint_reset
		|| (override_svc.entrypoint.is_none() && base.entrypoint_reset);
	Service {
		image: opt(override_svc.image, base.image),
		build: merge_block(base.build, override_svc.build, Some("context")),
		extends: override_svc.extends.or(base.extends),
		command: if override_svc.command_reset {
			None
		} else {
			override_svc.command.or(base.command)
		},
		command_reset,
		entrypoint: if override_svc.entrypoint_reset {
			None
		} else {
			override_svc.entrypoint.or(base.entrypoint)
		},
		entrypoint_reset,
		ports: merge_keyed(base.ports, override_svc.ports, port_key),
		expose: merge_vec(base.expose, override_svc.expose),
		environment: merge_envvars(base.environment, override_svc.environment),
		env_file: merge_env_file(base.env_file, override_svc.env_file),
		volumes: merge_volumes(base.volumes, override_svc.volumes),
		tmpfs: merge_sol(base.tmpfs, override_svc.tmpfs),
		volumes_from: merge_vec(base.volumes_from, override_svc.volumes_from),
		configs: merge_keyed(base.configs, override_svc.configs, config_key),
		secrets: merge_keyed(base.secrets, override_svc.secrets, secret_key),
		// Union, not replace. A service on `backend` in the base and `monitoring`
		// in the override silently lost `backend`, dropped off the network, and
		// service discovery failed at run time, far from the config that caused
		// it. docker compose unions them; the override's per-network config wins
		// for a network both declare.
		networks: merge_networks(base.networks, override_svc.networks),
		hostname: override_svc.hostname.or(base.hostname),
		domainname: override_svc.domainname.or(base.domainname),
		mac_address: override_svc.mac_address.or(base.mac_address),
		links: merge_vec(base.links, override_svc.links),
		external_links: merge_vec(base.external_links, override_svc.external_links),
		extra_hosts: merge_vec(base.extra_hosts, override_svc.extra_hosts),
		dns: merge_sol(base.dns, override_svc.dns),
		dns_search: merge_sol(base.dns_search, override_svc.dns_search),
		dns_opt: merge_sol(base.dns_opt, override_svc.dns_opt),
		network_mode: override_svc.network_mode.or(base.network_mode),
		depends_on: merge_depends_on(base.depends_on, override_svc.depends_on),
		healthcheck: merge_block(base.healthcheck, override_svc.healthcheck, None),
		restart: override_svc.restart.or(base.restart),
		stop_signal: override_svc.stop_signal.or(base.stop_signal),
		stop_grace_period: override_svc.stop_grace_period.or(base.stop_grace_period),
		profiles: merge_vec(base.profiles, override_svc.profiles),
		post_start: merge_vec(base.post_start, override_svc.post_start),
		pre_start: base
			.pre_start
			.into_iter()
			.chain(override_svc.pre_start)
			.collect(),
		pre_stop: merge_vec(base.pre_stop, override_svc.pre_stop),
		labels: merge_labels(base.labels, override_svc.labels),
		annotations: merge_labels(base.annotations, override_svc.annotations),
		container_name: override_svc.container_name.or(base.container_name),
		user: override_svc.user.or(base.user),
		umask: override_svc.umask.or(base.umask),
		umask_merge_tag: None,
		// The tags travel with the service: a merge that has not acted on them
		// yet (the `-f` merge that follows this one) still has to.
		merge_tags: override_svc.merge_tags,
		working_dir: override_svc.working_dir.or(base.working_dir),
		group_add: merge_vec(base.group_add, override_svc.group_add),
		platform: override_svc.platform.or(base.platform),
		cap_add: merge_vec(base.cap_add, override_svc.cap_add),
		cap_drop: merge_vec(base.cap_drop, override_svc.cap_drop),
		security_opt: merge_vec(base.security_opt, override_svc.security_opt),
		read_only: override_svc.read_only.or(base.read_only),
		privileged: override_svc.privileged.or(base.privileged),
		init: override_svc.init.or(base.init),
		tty: override_svc.tty.or(base.tty),
		stdin_open: override_svc.stdin_open.or(base.stdin_open),
		runtime: override_svc.runtime.or(base.runtime),
		shm_size: override_svc.shm_size.or(base.shm_size),
		userns_mode: override_svc.userns_mode.or(base.userns_mode),
		pid: override_svc.pid.or(base.pid),
		ipc: override_svc.ipc.or(base.ipc),
		uts: override_svc.uts.or(base.uts),
		cgroup_parent: override_svc.cgroup_parent.or(base.cgroup_parent),
		cgroup: override_svc.cgroup.or(base.cgroup),
		devices: merge_devices(base.devices, override_svc.devices),
		device_cgroup_rules: merge_vec(base.device_cgroup_rules, override_svc.device_cgroup_rules),
		storage_opt: {
			let mut m = base.storage_opt;
			for (k, v) in override_svc.storage_opt {
				m.insert(k, v);
			}
			m
		},
		scale: override_svc.scale.or(base.scale),
		cpu_shares: override_svc.cpu_shares.or(base.cpu_shares),
		cpu_quota: override_svc.cpu_quota.or(base.cpu_quota),
		cpu_period: override_svc.cpu_period.or(base.cpu_period),
		cpuset: override_svc.cpuset.or(base.cpuset),
		cpus: override_svc.cpus.or(base.cpus),
		cpu_count: override_svc.cpu_count.or(base.cpu_count),
		cpu_percent: override_svc.cpu_percent.or(base.cpu_percent),
		cpu_rt_runtime: override_svc.cpu_rt_runtime.or(base.cpu_rt_runtime),
		cpu_rt_period: override_svc.cpu_rt_period.or(base.cpu_rt_period),
		mem_limit: override_svc.mem_limit.or(base.mem_limit),
		memswap_limit: override_svc.memswap_limit.or(base.memswap_limit),
		mem_reservation: override_svc.mem_reservation.or(base.mem_reservation),
		mem_swappiness: override_svc.mem_swappiness.or(base.mem_swappiness),
		pids_limit: override_svc.pids_limit.or(base.pids_limit),
		oom_kill_disable: override_svc.oom_kill_disable.or(base.oom_kill_disable),
		oom_score_adj: override_svc.oom_score_adj.or(base.oom_score_adj),
		blkio_config: merge_block(base.blkio_config, override_svc.blkio_config, None),
		logging: merge_block(base.logging, override_svc.logging, None),
		// Merged per key, like `environment` and `labels`, not replaced.
		sysctls: merge_sysctls(base.sysctls, override_svc.sysctls),
		ulimits: {
			let mut m = base.ulimits;
			for (k, v) in override_svc.ulimits {
				m.insert(k, v);
			}
			m
		},
		label_file: merge_sol(base.label_file, override_svc.label_file),
		attach: override_svc.attach.or(base.attach),
		pull_policy: override_svc.pull_policy.or(base.pull_policy),
		pull_refresh_after: if override_svc.pull_refresh_after_reset {
			None
		} else {
			override_svc.pull_refresh_after.or(base.pull_refresh_after)
		},
		pull_refresh_after_reset,
		deploy: merge_block(base.deploy, override_svc.deploy, None),
		develop: merge_block(base.develop, override_svc.develop, None),
		gpus: merge_gpus(base.gpus, override_svc.gpus),
		credential_spec: override_svc.credential_spec.or(base.credential_spec),
		isolation: override_svc.isolation.or(base.isolation),
		provider: override_svc.provider.or(base.provider),
		use_api_socket: override_svc.use_api_socket.or(base.use_api_socket),
		profile: override_svc.profile.or(base.profile),
		declared_keys: {
			// The union: a key either file declared was declared, and an
			// explicit empty list in the later file does not erase the
			// earlier file's declaration.
			let mut keys = base.declared_keys;
			keys.extend(override_svc.declared_keys);
			keys
		},
		profile_filled: {
			let mut fills = base.profile_filled;
			fills.extend(override_svc.profile_filled);
			fills
		},
		// Replace, never append: an override that declares `x-podup-egress:` sets
		// the whole allow-list, and one that does not keeps the base's. Appending
		// would let an override widen a base's outbound list by accident.
		egress: override_svc.egress.or(base.egress),
		ingress: override_svc.ingress.or(base.ingress),
		ingress_declared: override_svc.ingress_declared || base.ingress_declared,
		unknown: {
			// Keep unknown keys from both sides so a typo in either the base or
			// the overriding service is still surfaced; the override wins on
			// conflicting keys.
			let mut u = base.unknown;
			u.extend(override_svc.unknown);
			u
		},
	}
}

/// Two device lists append, as `docker compose config` 5.7.0 does; any other
/// pair (`all`, a count) is a single value and the override wins.
fn merge_gpus(
	base: Option<crate::compose::types::GpuSpec>,
	over: Option<crate::compose::types::GpuSpec>,
) -> Option<crate::compose::types::GpuSpec> {
	use crate::compose::types::GpuSpec;
	match (base, over) {
		(Some(GpuSpec::Devices(mut devices)), Some(GpuSpec::Devices(more))) => {
			for device in more {
				let json = serde_json::to_value(&device).ok();
				let repeated =
					json.is_some() && devices.iter().any(|d| serde_json::to_value(d).ok() == json);
				if !repeated {
					devices.push(device);
				}
			}
			Some(GpuSpec::Devices(devices))
		}
		(base, over) => over.or(base),
	}
}
