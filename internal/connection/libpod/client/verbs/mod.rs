//! The HTTP verbs the client exposes.
//!
//! `ping` and the `HEAD` path-stat calls live here too: they were one
//! `misc.rs` until it split in two, and both belong to the same verb table as
//! `get`, `post`, `put` and `delete`. None of them owns connection handling:
//! every method builds its request with
//! [`Client::build_request`](super::Client::build_request) and hands it to the
//! buffered path ([`Client::send`](super::Client::send)) or to the streaming
//! path ([`Client::send_streaming`](super::Client::send_streaming)).

use super::{full, meets_minimum, read_timeout, Client, DrivenBody, PathStat, PodmanError, Result};

mod delete;
mod get;
mod head;
mod ping;
mod post;
#[cfg(test)]
#[path = "post_wait_tests.rs"]
mod post_wait_tests;
mod put;
