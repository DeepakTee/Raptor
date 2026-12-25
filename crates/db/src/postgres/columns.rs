//! What a result's columns are. The numbers of built-in types never change.

use crate::ValueKind;

/// The name and kind of a built-in type. `None` for one that somebody has
/// defined, whose name only the server knows.
pub(super) fn built_in(oid: u32) -> Option<(&'static str, ValueKind)> {
    use ValueKind::*;
    Some(match oid {
        16 => ("boolean", Text),
        17 => ("bytea", Binary),
        18 => ("\"char\"", Text),
        19 => ("name", Text),
        20 => ("bigint", Integer),
        21 => ("smallint", Integer),
        23 => ("integer", Integer),
        25 => ("text", Text),
        26 => ("oid", Integer),
        114 => ("json", Json),
        142 => ("xml", Text),
        700 => ("real", Float),
        701 => ("double precision", Float),
        // Written with a currency sign, so not a number to sort or copy as one.
        790 => ("money", Text),
        1042 => ("character", Text),
        1043 => ("character varying", Text),
        1082 => ("date", Temporal),
        1083 => ("time", Temporal),
        1114 => ("timestamp", Temporal),
        1184 => ("timestamptz", Temporal),
        1186 => ("interval", Text),
        1266 => ("timetz", Temporal),
        1560 => ("bit", Text),
        1562 => ("bit varying", Text),
        1700 => ("numeric", Decimal),
        2950 => ("uuid", Text),
        3802 => ("jsonb", Json),
        _ => return None,
    })
}

/// The bytes behind a `bytea` as the server writes it with
/// `bytea_output = hex`. `None` if it is written in another way.
pub(super) fn bytes(text: &[u8]) -> Option<Vec<u8>> {
    let digits = text.strip_prefix(b"\\x")?;
    let digit = |byte: u8| (byte as char).to_digit(16).map(|d| d as u8);
    let (pairs, rest) = digits.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs.iter().map(|&[high, low]| Some(digit(high)? << 4 | digit(low)?)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_numbers_are_never_floats() {
        assert_eq!(built_in(1700), Some(("numeric", ValueKind::Decimal)));
        assert_eq!(built_in(20), Some(("bigint", ValueKind::Integer)));
        assert_eq!(built_in(999_999), None);
    }

    #[test]
    fn bytes_are_read_from_hex() {
        assert_eq!(bytes(b"\\x00ff10"), Some(vec![0, 255, 16]));
        assert_eq!(bytes(b"\\x"), Some(vec![]));
        for text in [&b"\\000abc"[..], b"\\x0", b"\\xzz", b""] {
            assert_eq!(bytes(text), None);
        }
    }
}
