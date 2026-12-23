//! A resolver or a sysctl is a choice made visible, not a defect.

use podup::compose::types::{ComposeFile, Service};

use super::{finding, Finding};

pub fn check_custom_dns(name: &str, service: &Service, _file: &ComposeFile) -> Vec<Finding> {
	let keys = [
		("dns", &service.dns),
		("dns_search", &service.dns_search),
		("dns_opt", &service.dns_opt),
	]
	.into_iter()
	.filter_map(|(key, values)| {
		values
			.to_list()
			.iter()
			.any(|v| !v.is_empty())
			.then_some(key)
	})
	.collect::<Vec<_>>();
	if keys.is_empty() {
		return Vec::new();
	}
	vec![finding(
		name,
		"custom_dns",
		&format!(
			"the service sets its own resolver ({}): reported, not assessed",
			keys.join(", ")
		),
	)]
}

pub fn check_sysctl_override(name: &str, service: &Service, _file: &ComposeFile) -> Vec<Finding> {
	// `to_map` returns a HashMap, so sort by name because the source order is lost.
	let mut sysctls = service.sysctls.to_map().into_iter().collect::<Vec<_>>();
	sysctls.sort_by(|a, b| a.0.cmp(&b.0));
	sysctls
		.into_iter()
		.map(|(key, value)| {
			finding(
				name,
				"sysctl_override",
				&format!("sysctl {key}={value} is set: reported, not assessed"),
			)
		})
		.collect()
}

pub fn check_ulimit_unbounded(name: &str, service: &Service, _file: &ComposeFile) -> Vec<Finding> {
	service
		.ulimits
		.iter()
		.filter_map(|(key, value)| {
			let mut unlimited = Vec::new();
			if value.soft() < 0 {
				unlimited.push("soft");
			}
			if value.hard() < 0 {
				unlimited.push("hard");
			}
			(!unlimited.is_empty()).then(|| {
				finding(
					name,
					"ulimit_unbounded",
					&format!("ulimit {key} is unlimited ({})", unlimited.join(", ")),
				)
			})
		})
		.collect()
}
