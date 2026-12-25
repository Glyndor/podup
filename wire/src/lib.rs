//! What the proxies podup places next to a service share: the log line and the
//! sink that writes it, the relay, host names, and the checks on a request head.

pub mod framing;
pub mod host;
pub mod log;
pub mod relay;
pub mod sink;
pub mod stop;
#[cfg(test)]
pub(crate) mod testkit;
