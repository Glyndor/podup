//! The restart cascade tests of `up`: the cascade through `up`, the outcome of
//! `up_one_service`, the order of the cascade, and the fixtures they share.

#[cfg(unix)]
mod egress_no_deps;
#[cfg(unix)]
mod egress_no_deps_more;
mod egress_owner;
mod restart_fixtures;
mod up_restart_dependents;
mod up_restart_order;
mod up_restart_outcomes;
