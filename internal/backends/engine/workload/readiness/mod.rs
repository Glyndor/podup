//! Knowing a container is ready: health and completion polling, and the
//! lifecycle hooks run inside it.

mod health;
mod lifecycle_hooks;
pub(in crate::backends::engine) mod sidecar;
mod stability;
