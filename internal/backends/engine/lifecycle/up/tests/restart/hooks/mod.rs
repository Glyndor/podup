//! The lifecycle hooks: the transport of a hook's stream, its deadlines, and the budget
//! a `pre_stop` shares among one container's hooks.

#[cfg(all(test, unix))]
mod hook_transport;
#[cfg(all(test, unix))]
mod post_start_deadlines;
#[cfg(all(test, unix))]
mod pre_stop_shared;
