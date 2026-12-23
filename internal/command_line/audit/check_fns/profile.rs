//! What the hardened profile cannot decide for the operator: the process
//! identity and the health check. The profile fills the keys it knows; it
//! cannot know whether an image has a shell or which user can read its
//! files, so a service in the profile that leaves either out is reported
//! here rather than refused.

use podup::compose::types::{ComposeFile, Service};

use super::{finding, Finding};

/// The profile this module reports on.
const HARDENED: &str = "hardened";

/// Whether the service opted into the hardened profile.
fn profiled(service: &Service) -> bool {
	service.profile.as_deref() == Some(HARDENED)
}

/// The service declares no `user:`, so the process runs as the image's
/// user, which is root in most images.
pub fn check_profile_no_user(name: &str, service: &Service, _file: &ComposeFile) -> Vec<Finding> {
	if !profiled(service)
		|| service
			.user
			.as_deref()
			.is_some_and(|u| !u.trim().is_empty())
	{
		return Vec::new();
	}
	vec![finding(
		name,
		"profile_no_user",
		"the service is in the hardened profile but declares no user: the process runs as the image's user, which is root in most images",
	)]
}

/// The service declares no `healthcheck:`, so nothing detects a container
/// that stopped serving.
pub fn check_profile_no_healthcheck(
	name: &str,
	service: &Service,
	_file: &ComposeFile,
) -> Vec<Finding> {
	// The same predicate the engine uses: `disable: true` or `test: ["NONE"]`
	// turns the check off, so it detects nothing.
	let checked = service
		.healthcheck
		.as_ref()
		.is_some_and(|h| !h.is_disabled());
	if !profiled(service) || checked {
		return Vec::new();
	}
	vec![finding(
		name,
		"profile_no_healthcheck",
		"the service is in the hardened profile but declares no healthcheck: nothing detects a container that stopped serving",
	)]
}

#[cfg(test)]
#[path = "tests/profile_tests.rs"]
mod tests;
