//! The egress proxies under `up`: the `--no-recreate` refusal, the restart an owner gets, and
//! the lookups of a targeted run.

#[cfg(unix)]
mod egress_no_deps;
#[cfg(unix)]
mod egress_no_deps_more;
mod egress_owner;
