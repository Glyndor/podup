//! The filter podup places in front of a service that asks for one: it reads a
//! policy and refuses the requests the service should never see.

pub mod flow;
mod header;
pub mod net;
pub mod packs;
pub mod policy;
pub mod request;
pub mod serve;

/// The most bytes of a head, of a trailer section of a chunked body, the filter reads, whatever the policy says: a
/// policy limit can only be lower than this, and `off` leaves this ceiling in place.
pub(crate) const HEAD_CAP: usize = 1_048_576;

/// Why a request is refused: the id of what refused it and the status the client gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
	/// The rule id, as the log names it.
	pub rule: String,
	/// The HTTP status.
	pub status: u16,
}

impl Refusal {
	/// A refusal by `rule` with `status`.
	pub fn new(rule: &str, status: u16) -> Refusal {
		Refusal {
			rule: rule.to_string(),
			status,
		}
	}
}
