//! The Raptor window. Draws state and sends commands; holds no business rules.
#![warn(clippy::unwrap_used, clippy::expect_used)]

// Linked from the start so the pinned stack is built and checked as a whole.
// Remove a line once the crate uses that dependency for real.
use gpui_kit as _;
use raptor_app as _;
