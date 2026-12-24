//! Lexer, splitter, parser, scope and completion. Pure: no UI, Tokio, network or driver.

// Linked from the start so the pinned stack is built and checked as a whole.
// Remove a line once the crate uses that dependency for real.
use raptor_catalog as _;
