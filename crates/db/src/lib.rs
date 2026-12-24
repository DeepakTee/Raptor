//! Sessions, tunnels and introspection. The only crate that owns Tokio.

// Linked from the start so the pinned stack is built and checked as a whole.
// Remove a line once the crate uses that dependency for real.
use mysql_async as _;
use raptor_catalog as _;
use russh as _;
