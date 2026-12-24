//! The proxy podup places next to a service that declares where it may
//! connect: it reads a list of hosts and ports and lets a connection through
//! only to one of them.

pub mod address;
pub mod head;
pub use podup_wire::log;
pub mod rules;
pub mod serve;
