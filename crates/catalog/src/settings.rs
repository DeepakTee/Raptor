use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

/// A server's version number.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct ServerVersion {
    /// The 8 in 8.4.3.
    pub major: u16,
    /// The 4 in 8.4.3.
    pub minor: u16,
    /// The 3 in 8.4.3.
    pub patch: u16,
}

impl ServerVersion {
    /// Builds a version from its parts.
    pub const fn new(major: u16, minor: u16, patch: u16) -> Self {
        Self { major, minor, patch }
    }
}

impl fmt::Display for ServerVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl FromStr for ServerVersion {
    type Err = std::num::ParseIntError;

    /// Reads the leading numbers and ignores a build suffix, as in `8.0.36-28.1`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let numbers =
            text.split(|c: char| !c.is_ascii_digit() && c != '.').next().unwrap_or_default();
        let mut parts = numbers.split('.');
        let major = parts.next().unwrap_or_default().parse()?;
        let mut rest = || parts.next().map_or(Ok(0), str::parse);
        Ok(Self::new(major, rest()?, rest()?))
    }
}

/// How the server compares schema and table names (CAT-5).
///
/// Column, index and routine names ignore case whatever this says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NameCase {
    /// `Orders` and `orders` are two tables.
    #[default]
    Sensitive,
    /// Names are stored in lower case and compared without case.
    StoredLower,
    /// Names keep their case and are compared without it.
    ComparedLower,
}

impl NameCase {
    /// Whether two spellings that differ only in case name the same table.
    pub fn ignores_case(self) -> bool {
        self != Self::Sensitive
    }
}

/// Server settings that change how SQL is read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerSettings {
    /// The server's version.
    pub version: ServerVersion,
    /// How schema and table names are compared.
    pub name_case: NameCase,
    /// The names of the SQL modes in effect, in upper case.
    pub sql_modes: Vec<String>,
}

impl ServerSettings {
    /// Whether a SQL mode, given in upper case, is in effect.
    pub fn has_mode(&self, mode: &str) -> bool {
        self.sql_modes.iter().any(|m| m == mode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_parse_with_and_without_a_suffix() {
        for (text, expected) in [
            ("8.0.36", ServerVersion::new(8, 0, 36)),
            ("8.4.3-0ubuntu1", ServerVersion::new(8, 4, 3)),
            ("8.0.36-28.1", ServerVersion::new(8, 0, 36)),
            ("9.7", ServerVersion::new(9, 7, 0)),
        ] {
            assert_eq!(text.parse(), Ok(expected), "{text}");
        }
        assert!("".parse::<ServerVersion>().is_err());
        assert!("unknown".parse::<ServerVersion>().is_err());
        assert!(ServerVersion::new(8, 0, 36) < ServerVersion::new(8, 4, 0));
    }
}
