//! Files, profiles, catalog cache and Keychain.

// Linked from the start so the pinned stack is built and checked as a whole.
// Remove a line once the crate uses that dependency for real.
use keyring as _;
use raptor_catalog as _;
