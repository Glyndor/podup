//! Tests of the replica listing and reconciliation: the bulk project listing,
//! the sorted live replicas, the running replicas and the surplus removal.

mod bulk_listing;
mod inherited_labels;
mod live_replicas;
mod running_replicas;
mod surplus;
#[cfg(unix)]
mod unhashed_listing;
