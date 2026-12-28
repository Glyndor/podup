//! The user and the ID block that both generated sidecars, the egress proxy and
//! the ingress filter, run with, and the question of which services are generated.

use crate::compose::types::Service;

/// The user ID the generated sidecars run as. The image's own user, 65534, is not used: with
/// `userns_mode: auto` that user reserves 65,535 IDs of a 65,536 range, so only
/// one such container fits in it.
pub(crate) const SIDECAR_UID: u32 = 1000;

/// The size of the user-namespace ID block a generated sidecar asks for. A block of 1024
/// IDs covers the sidecar's user and leaves room for many sidecars in one range.
pub(crate) const SIDECAR_ID_RANGE: u32 = 1024;

/// Whether `service` is one podup generated as a sidecar: an egress proxy or an
/// ingress filter.
pub(crate) fn is_generated_sidecar(service: &Service) -> bool {
	service.unknown.contains_key(crate::compose::egress::MARK)
		|| service.unknown.contains_key(crate::compose::ingress::MARK)
}
