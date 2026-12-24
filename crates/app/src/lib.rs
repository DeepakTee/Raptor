//! The service layer and the only entry point for front ends. No UI dependency.

// Linked from the start so the pinned stack is built and checked as a whole.
// Remove a line once the crate uses that dependency for real.
use raptor_catalog as _;
use raptor_db as _;
use raptor_sql as _;
use raptor_store as _;

/// The product name. Every front end reads it from here.
pub const PRODUCT_NAME: &str = "Raptor";
