use crate::compose::types::{ComposeFile, PortMapping, Service};

/// The host label of a port whose host side the engine picks: a `ports:`
/// entry with no host port (`"9000"`, `":9000"`, long form without
/// `published`). Podman and Docker bind such a port on the host with a port
/// of their own choosing, so it is published, just not to a number the
/// operator wrote down.
pub(crate) const ENGINE_ASSIGNED: &str = "engine-assigned";

/// One port the parse-time port-exposure warning flags. Returned by
/// [`ports_published_on_all_interfaces`] so the audit module can build
/// its findings from the same notion of "published on every interface"
/// instead of inventing a second predicate (#1835). The fields are
/// exactly what each downstream formatter needs: `service` for both,
/// `host` for the diagnostic message and the audit reason, and
/// `cont` (set only for the short form) so the diagnostic can include
/// the container port in the `127.0.0.1:host:cont` fix-it suggestion.
pub(crate) struct PortExposure {
	/// Compose service name.
	pub service: String,
	/// Host port label, e.g. `"5432"` or `"8080-8090"`. Used in both
	/// the diagnostic warning and the audit finding reason.
	pub host: String,
	/// Container port, set for the short form so the diagnostic
	/// suggestion can read `127.0.0.1:{host}:{cont}`. `None` for the
	/// long form where the fix is `host_ip: "127.0.0.1"`.
	pub cont: Option<String>,
}

/// Enumerate every port the diagnostic warning would flag: a
/// short-form `host:container` with no IP, or a long-form mapping with
/// `published` but no `host_ip`. The predicate is the single source of
/// truth for "published on every interface" in this crate; both the
/// parse-time warning in [`port_published_on_all_interfaces`] and the
/// audit module's `port_published_on_all_interfaces` check read from
/// this list, so the two cannot drift on a future compose-shape
/// addition (#1835).
///
/// Threshold:
/// - Short form with 1 colon (`"5432:5432"`): flagged, no IP, the bind
///   falls on every interface.
/// - Short form with 2+ colons (`"0.0.0.0:5432:5432"`): not flagged.
///   An explicit `host_ip`, including `0.0.0.0`, is a decision taken;
///   flagging it would only train the reader to ignore the warning,
///   the same argument the diagnostic comment above
///   [`port_published_on_all_interfaces`] makes.
/// - Short form with 0 colons (`"5432"`) or an empty host (`":5432"`):
///   flagged with the host label [`ENGINE_ASSIGNED`]. The engine picks the
///   host port, so the container port is published on every interface.
///   `expose:` is a different field and is never read here.
/// - Short form `[::1]:5432:5432`: not flagged. IPv6 carries its own
///   host-IP detection; the `[` is the marker.
/// - Long form with `published` but no `host_ip`: flagged.
/// - Long form with `host_ip` set (any non-empty value, including
///   `0.0.0.0` or a private LAN address like `192.168.1.10`): not
///   flagged. Same argument: an explicit bind is a decision.
/// - Long form with no `published` and no `host_ip`: flagged with the host
///   label [`ENGINE_ASSIGNED`], for the same reason as the short forms.
/// - A bare `":"` or an empty long-form target is malformed: not flagged.
pub(crate) fn ports_published_on_all_interfaces(file: &ComposeFile) -> Vec<PortExposure> {
	let mut out = Vec::new();
	for (service, def) in &file.services {
		out.extend(ports_published_on_all_interfaces_in(service, def));
	}
	out
}

/// A container port the engine publishes on a host port of its own choosing.
fn engine_assigned(service: &str, cont: &str) -> PortExposure {
	PortExposure {
		service: service.to_string(),
		host: ENGINE_ASSIGNED.to_string(),
		cont: Some(cont.to_string()),
	}
}

/// The same predicate, scoped to one container.
///
/// The file-wide form above walks the services of a compose file; this one
/// answers for a single container, which is what the audit needs when it
/// walks a container that is not a service of the file: an init step, whose
/// ports belong to the step and to no service entry.
pub(crate) fn ports_published_on_all_interfaces_in(
	service: &str,
	def: &Service,
) -> Vec<PortExposure> {
	let mut out = Vec::new();
	for port in &def.ports {
		match port {
			PortMapping::Short(s) => {
				let no_proto = s.split('/').next().unwrap_or(s);
				// IPv6 form (`[::1]:host:container`) always carries an IP.
				if no_proto.starts_with('[') {
					continue;
				}
				// 2+ colons = ip:host:container (has IP): not flagged.
				if no_proto.chars().filter(|&c| c == ':').count() >= 2 {
					continue;
				}
				let mut parts = no_proto.split(':');
				let first = parts.next().unwrap_or("");
				match parts.next() {
					// `"9000"`: container port only; the engine picks the host port.
					None => {
						if !first.is_empty() {
							out.push(engine_assigned(service, first));
						}
					}
					// `":9000"`: the same, with the host side left empty.
					Some(cont) if first.is_empty() => {
						if !cont.is_empty() {
							out.push(engine_assigned(service, cont));
						}
					}
					// `host:container` with no IP: flagged. A bare `":"` falls
					// through the empty-host arm above and is skipped.
					Some(cont) => out.push(PortExposure {
						service: service.to_string(),
						host: first.to_string(),
						cont: Some(cont.to_string()),
					}),
				}
			}
			PortMapping::Long {
				published, host_ip, ..
			} => {
				let explicit = host_ip.as_deref().is_some_and(|s| !s.trim().is_empty());
				if explicit {
					continue;
				}
				let host = match published {
					Some(p) => p.as_str_val(),
					None => ENGINE_ASSIGNED.to_string(),
				};
				out.push(PortExposure {
					service: service.to_string(),
					host,
					cont: None,
				});
			}
		}
	}
	out
}

/// Enumerate every port published with an explicit wildcard host IP
/// (`0.0.0.0` or `::`). Companion to
/// [`ports_published_on_all_interfaces`]: the all-interfaces predicate
/// fires on "no IP given" (the operator let the runtime pick), and this
/// one fires on "the operator wrote a wildcard on purpose". The two are
/// disjoint on the same mapping: an IP-less form has no IP to compare,
/// and a wildcard form has an explicit IP that is not "all interfaces"
/// in the audit's no-IP sense, so a compose file can have both findings
/// raised for different mappings but never for the same one (#1881).
///
/// Threshold:
/// - Short form with 2+ colons, first segment `0.0.0.0`: flagged.
/// - Short form `[::]:host:container`: flagged. The `[::]` is the
///   IPv6 wildcard; the `[` is the IP marker, the body is `::`.
/// - Short form with 2+ colons and any other IP (`127.0.0.1`,
///   `192.168.1.10`, `[::1]`, `fd00::1`): not flagged. A specific IP
///   is a deliberate decision and is exactly the case the operator
///   opted into when they typed one.
/// - Short form with 1 colon (`"5432:5432"`): not flagged here. No IP,
///   so no wildcard to match; the all-interfaces check covers it.
/// - Short form with 0 colons (`"5432"`): not flagged. Container-only.
/// - Short form `0.0.0.0::9000` (wildcard IP, empty host port): flagged
///   with the host label [`ENGINE_ASSIGNED`].
/// - Long form with `host_ip` exactly `0.0.0.0` or `::`: flagged; with no
///   `published` the host label is [`ENGINE_ASSIGNED`].
/// - Long form with `host_ip` set to any other value: not flagged.
/// - Long form with no `host_ip` or empty `host_ip`: not flagged here.
///   The all-interfaces check covers "no IP".
/// - Long form with no `published`: not flagged. The port is exposed,
///   not published on the host.
pub(crate) fn ports_published_on_wildcard(file: &ComposeFile) -> Vec<PortExposure> {
	let mut out = Vec::new();
	for (service, def) in &file.services {
		out.extend(ports_published_on_wildcard_in(service, def));
	}
	out
}

/// The same predicate, scoped to one container. Companion of
/// [`ports_published_on_all_interfaces_in`]: the audit walks containers that
/// are not services of the file, and a step's ports are the step's own.
pub(crate) fn ports_published_on_wildcard_in(service: &str, def: &Service) -> Vec<PortExposure> {
	let mut out = Vec::new();
	for port in &def.ports {
		match port {
			PortMapping::Short(s) => {
				let no_proto = s.split('/').next().unwrap_or(s);
				let Some((host, cont)) = wildcard_short_port(no_proto) else {
					continue;
				};
				if cont.is_empty() {
					// Malformed port string; skip rather than emit a
					// finding with an empty label.
					continue;
				}
				// An empty host port under an explicit wildcard is still a
				// wildcard publication: the engine picks the host port.
				let host = if host.is_empty() {
					ENGINE_ASSIGNED.to_string()
				} else {
					host
				};
				out.push(PortExposure {
					service: service.to_string(),
					host,
					cont: Some(cont),
				});
			}
			PortMapping::Long {
				published,
				host_ip: Some(ip),
				..
			} => {
				if is_wildcard_long(ip) {
					let host = match published {
						Some(p) => p.as_str_val(),
						None => ENGINE_ASSIGNED.to_string(),
					};
					out.push(PortExposure {
						service: service.to_string(),
						host,
						cont: None,
					});
				}
			}
			PortMapping::Long { .. } => {
				// No `host_ip` set, or no `published`: not a wildcard.
				// `host_ip: ""` is empty and the long-form check treats
				// it as "no IP", which is the all-interfaces predicate's
				// case.
			}
		}
	}
	out
}

/// `Some((host_port, container_port))` when `no_proto` is a short-form
/// `ip:host:container` whose IP is a wildcard. `None` otherwise (no IP,
/// specific IP, container-only, malformed). The pair matches the
/// `PortExposure.host`/`PortExposure.cont` shape the all-interfaces
/// predicate populates so the audit message can name the port the
/// operator sees in the compose file (`#1881`).
fn wildcard_short_port(no_proto: &str) -> Option<(String, String)> {
	if no_proto.starts_with('[') {
		// `[::]:host:container` is the wildcard; `[::1]:host:container`
		// is a specific IPv6 loopback. The body between `[` and `]`
		// decides which one.
		if !no_proto.starts_with("[::]:") {
			return None;
		}
		let rest = &no_proto["[::]:".len()..];
		// `host:container` has 1 colon, exactly like the all-interfaces
		// predicate expects; anything else (no colon, two colons) is
		// not a publish of the `host:container` shape.
		if rest.chars().filter(|&c| c == ':').count() != 1 {
			return None;
		}
		let mut parts = rest.split(':');
		let host = parts.next().unwrap_or("").to_string();
		let cont = parts.next().unwrap_or("").to_string();
		return Some((host, cont));
	}
	// IPv4 form: `ip:host:container` has 2 colons, same as the
	// all-interfaces predicate's "has IP" branch uses to decide.
	let colon_count = no_proto.chars().filter(|&c| c == ':').count();
	if colon_count != 2 {
		return None;
	}
	let mut parts = no_proto.split(':');
	let ip = parts.next().unwrap_or("");
	let host = parts.next().unwrap_or("").to_string();
	let cont = parts.next().unwrap_or("").to_string();
	if ip != "0.0.0.0" {
		return None;
	}
	Some((host, cont))
}

/// `true` when the long-form `host_ip` value, trimmed, is exactly
/// `0.0.0.0` or `::`. Empty / whitespace-only values are not wildcards
/// here: the all-interfaces predicate owns the "no IP given" case so a
/// compose file with `host_ip: ""` does not double-fire (#1881).
fn is_wildcard_long(ip: &str) -> bool {
	let trimmed = ip.trim();
	trimmed == "0.0.0.0" || trimmed == "::"
}

/// Warn when a service publishes a port on every host interface. The
/// compose-spec short form (`"5432:5432"`) and the long form with no
/// `host_ip` both bind on all interfaces, which exposes services the
/// operator thought were local-only (databases, admin UIs) to anything
/// reachable on the host's network. An explicit `host_ip`, including
/// `0.0.0.0`, is a decision taken and is not flagged, so flagging it
/// would only train the reader to ignore the warning.
///
/// The warning text and the audit module's `port_published_on_all_interfaces`
/// check are both built from [`ports_published_on_all_interfaces`]; the
/// two surfaces share the same predicate so they cannot drift (#1835).
pub(super) fn port_published_on_all_interfaces(
	units: &super::ContainerUnits<'_>,
	out: &mut Vec<String>,
) {
	for (name, service) in units {
		for exposure in ports_published_on_all_interfaces_in(name, service) {
			let fix = match &exposure.cont {
				Some(cont) if exposure.host == ENGINE_ASSIGNED => {
					format!("\"127.0.0.1::{cont}\"")
				}
				Some(cont) => format!("\"127.0.0.1:{host}:{cont}\"", host = exposure.host),
				None => "host_ip: \"127.0.0.1\"".to_string(),
			};
			let what = match (exposure.host.as_str(), &exposure.cont) {
				(ENGINE_ASSIGNED, Some(cont)) => {
					format!("container port {cont} with an engine-assigned host port")
				}
				(ENGINE_ASSIGNED, None) => "an engine-assigned host port".to_string(),
				(host, _) => format!("port {host}"),
			};
			out.push(format!(
				"service '{service}': {what} is published on every \
				 interface; use {fix} to keep it on the host",
				service = exposure.service,
			));
		}
	}
}
