//! Tests against the servers in `testlab`. Run them with `scripts/db-tests.sh`.
#![cfg(feature = "db-tests")]
#![allow(dead_code)] // each test file uses a part of the lab's helpers

mod introspection;
#[path = "../../../../testlab/lab.rs"]
mod lab;
mod origins;
mod postgres;
mod running;
mod servers;
mod sessions;
mod tunnel;
