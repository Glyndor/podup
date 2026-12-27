//! The Podman objects a project owns besides its containers: networks, volumes and their mounts, and secrets.

pub(in crate::backends::engine) mod definition;
pub(in crate::backends::engine) mod network;
pub(in crate::backends::engine) mod ownership;
pub(in crate::backends::engine) mod secrets;
pub(in crate::backends::engine) mod volume;
pub(crate) mod volume_mounts;
pub(in crate::backends::engine) mod working_dir;
