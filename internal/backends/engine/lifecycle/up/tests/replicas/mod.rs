//! The tests of `up` for the replica count of a service: one file per subject,
//! as the rest of this folder keeps them.

#[cfg(all(test, unix))]
mod up_one;

#[cfg(all(test, unix))]
mod up_replica;

#[cfg(all(test, unix))]
mod up_scale_down;
