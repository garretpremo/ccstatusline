//! The reason a render left the fast path.
//!
//! Every function that can meet input this port does not reproduce byte for
//! byte returns [`Fast`]. The binary reacts to an [`Unsupported`] by running
//! the Node original with the same input, so declining is always safe.

use std::fmt;

/// Why the fast path declined a render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported(pub String);

/// Result of a fast-path step: a value, or the reason to delegate.
pub type Fast<T> = Result<T, Unsupported>;

/// Builds the declining result with a reason.
///
/// ```
/// use ccstatusline_rust::unsupported::{unsupported, Fast};
/// let declined: Fast<()> = unsupported("powerline mode");
/// assert_eq!(declined.unwrap_err().0, "powerline mode");
/// ```
pub fn unsupported<T>(reason: impl Into<String>) -> Fast<T> {
    Err(Unsupported(reason.into()))
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
