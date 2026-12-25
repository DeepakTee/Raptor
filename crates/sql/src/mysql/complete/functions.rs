//! Built-in functions with descriptions of our own.

use raptor_catalog::ServerVersion;

use super::super::words::reading_functions;

/// A built-in function.
#[derive(Clone, Copy)]
pub(super) struct Function {
    pub name: &'static str,
    /// Empty if it takes none.
    pub arguments: &'static str,
    pub about: &'static str,
    /// Worth showing before anything is typed.
    pub common: bool,
}

/// Every function that a server of this version has and that people call.
pub(super) fn all(version: ServerVersion) -> impl Iterator<Item = Function> {
    let described = COMMON
        .iter()
        .map(|f| (f, true))
        .chain(OTHERS.iter().map(|f| (f, false)))
        .map(|(&(name, arguments, about), common)| Function { name, arguments, about, common });
    let rest = reading_functions().iter().filter(|name| {
        // The server uses these for its own views.
        !name.starts_with("INTERNAL_")
            && !name.starts_with("CAN_ACCESS_")
            && !name.starts_with("GET_DD_")
            && !COMMON.iter().chain(OTHERS).any(|f| f.0 == **name)
    });
    described
        .chain(rest.map(|name| Function { name, arguments: "…", about: "", common: false }))
        .filter(move |f| version >= ServerVersion::new(9, 0, 0) || !is_new(f.name))
}

fn is_new(name: &str) -> bool {
    name.contains("VECTOR") || matches!(name, "DISTANCE" | "ETAG" | "JSON_DUALITY_OBJECT")
}

type Entry = (&'static str, &'static str, &'static str);

const COMMON: &[Entry] = &[
    ("COUNT", "expression", "How many rows, or how many values that are not NULL"),
    ("SUM", "number", "The total of a group"),
    ("AVG", "number", "The mean of a group"),
    ("MIN", "value", "The smallest value of a group"),
    ("MAX", "value", "The largest value of a group"),
    ("GROUP_CONCAT", "value", "The values of a group joined into one text"),
    ("COALESCE", "value, …", "The first value that is not NULL"),
    ("IFNULL", "value, fallback", "The value, or the fallback if it is NULL"),
    ("NULLIF", "a, b", "NULL if both are equal, otherwise a"),
    ("IF", "condition, yes, no", "One of two values, depending on a condition"),
    ("CAST", "value AS type", "The value converted to a type"),
    ("CONCAT", "text, …", "Texts joined together. NULL if any is NULL"),
    ("CONCAT_WS", "separator, text, …", "Texts joined with a separator. Skips NULL"),
    ("UPPER", "text", "The text in capitals"),
    ("LOWER", "text", "The text in small letters"),
    ("TRIM", "text", "The text without spaces around it"),
    ("SUBSTRING", "text, start, length", "Part of a text. Counts from 1"),
    ("REPLACE", "text, from, to", "The text with every match replaced"),
    ("CHAR_LENGTH", "text", "The length in characters"),
    ("ROUND", "number, decimals", "The number rounded"),
    ("NOW", "", "The date and time when the statement started"),
    ("CURDATE", "", "Today's date"),
    ("DATE", "value", "The date part of a date and time"),
    ("DATE_ADD", "date, INTERVAL n unit", "A date moved forward"),
    ("DATE_SUB", "date, INTERVAL n unit", "A date moved back"),
    ("DATE_FORMAT", "date, format", "A date written in a format such as '%Y-%m-%d'"),
    ("DATEDIFF", "later, earlier", "The days between two dates"),
    ("YEAR", "date", "The year of a date"),
    ("MONTH", "date", "The month of a date, from 1 to 12"),
    ("ROW_NUMBER", "", "The row's number within its window"),
    ("JSON_EXTRACT", "json, path", "A part of a JSON value"),
];

const OTHERS: &[Entry] = &[
    ("ABS", "number", "The number without its sign"),
    ("ADDDATE", "date, days", "A date moved forward"),
    ("ADDTIME", "time, amount", "A time moved forward"),
    ("ANY_VALUE", "value", "Some value of the group, without a promise which"),
    ("ASCII", "text", "The code of the first byte"),
    ("BIN", "number", "The number in binary digits"),
    ("BIN_TO_UUID", "bytes", "A UUID as text"),
    ("BIT_AND", "number", "All bits of a group combined with AND"),
    ("BIT_COUNT", "number", "How many bits are set"),
    ("BIT_OR", "number", "All bits of a group combined with OR"),
    ("CEIL", "number", "The next whole number up"),
    ("CEILING", "number", "The next whole number up"),
    ("CHAR", "code, …", "Characters from their codes"),
    ("CONNECTION_ID", "", "This session's id"),
    ("CONV", "number, from, to", "A number in another base"),
    ("CONVERT", "value USING charset", "A text in another character set, or a value as a type"),
    ("CONVERT_TZ", "time, from, to", "A time moved between time zones"),
    ("CRC32", "text", "A checksum"),
    ("CUME_DIST", "", "The share of rows up to this one in its window"),
    ("CURRENT_ROLE", "", "The roles in effect"),
    ("CURTIME", "", "The current time"),
    ("DATABASE", "", "The current schema"),
    ("DAY", "date", "The day of the month"),
    ("DAYNAME", "date", "The name of the weekday"),
    ("DAYOFMONTH", "date", "The day of the month"),
    ("DAYOFWEEK", "date", "The weekday from 1, which is Sunday, to 7"),
    ("DAYOFYEAR", "date", "The day of the year"),
    ("DENSE_RANK", "", "The rank within the window, without gaps"),
    ("ELT", "n, text, …", "The nth text"),
    ("EXP", "number", "e to the power of a number"),
    ("EXTRACT", "unit FROM date", "A part of a date, such as YEAR"),
    ("FIELD", "value, item, …", "The position of a value among the others"),
    ("FIND_IN_SET", "text, list", "The position in a list with commas"),
    ("FIRST_VALUE", "value", "The value in the window's first row"),
    ("FLOOR", "number", "The next whole number down"),
    ("FORMAT", "number, decimals", "A number with thousands separators"),
    ("FOUND_ROWS", "", "How many rows the last query found"),
    ("FROM_BASE64", "text", "Bytes from Base64 text"),
    ("FROM_UNIXTIME", "seconds", "A date from seconds since 1970"),
    ("GREATEST", "value, …", "The largest of its arguments"),
    ("GROUPING", "column", "1 in a total row of WITH ROLLUP"),
    ("HEX", "value", "A value in hexadecimal digits"),
    ("HOUR", "time", "The hour of a time"),
    ("INSERT", "text, start, length, new", "The text with a part replaced"),
    ("INSTR", "text, part", "Where a part starts, or 0"),
    ("ISNULL", "value", "1 if the value is NULL"),
    ("JSON_ARRAY", "value, …", "A JSON array"),
    ("JSON_ARRAYAGG", "value", "The values of a group as a JSON array"),
    ("JSON_CONTAINS", "json, candidate, path", "Whether a JSON value holds another"),
    ("JSON_KEYS", "json", "The keys of a JSON object"),
    ("JSON_LENGTH", "json, path", "How many elements a JSON value has"),
    ("JSON_OBJECT", "key, value, …", "A JSON object"),
    ("JSON_OBJECTAGG", "key, value", "The pairs of a group as a JSON object"),
    ("JSON_REMOVE", "json, path", "JSON without a part"),
    ("JSON_REPLACE", "json, path, value", "JSON with an existing part changed"),
    ("JSON_SEARCH", "json, 'one', text", "The path to a text"),
    ("JSON_SET", "json, path, value", "JSON with a part added or changed"),
    ("JSON_TYPE", "json", "The type of a JSON value"),
    ("JSON_UNQUOTE", "json", "A JSON text without its quotes"),
    ("JSON_VALID", "text", "Whether a text is valid JSON"),
    ("JSON_VALUE", "json, path", "A single value out of JSON"),
    ("LAG", "value, n", "The value n rows earlier in the window"),
    ("LAST_DAY", "date", "The last day of the date's month"),
    ("LAST_INSERT_ID", "", "The last id created by AUTO_INCREMENT"),
    ("LAST_VALUE", "value", "The value in the window's last row"),
    ("LEAD", "value, n", "The value n rows later in the window"),
    ("LEAST", "value, …", "The smallest of its arguments"),
    ("LEFT", "text, n", "The first n characters"),
    ("LENGTH", "text", "The length in bytes"),
    ("LN", "number", "The natural logarithm"),
    ("LOCATE", "part, text", "Where a part starts, or 0"),
    ("LOG", "number", "The natural logarithm"),
    ("LOG10", "number", "The logarithm to base 10"),
    ("LPAD", "text, length, fill", "The text filled up on the left"),
    ("LTRIM", "text", "The text without spaces before it"),
    ("MD5", "text", "An MD5 checksum"),
    ("MINUTE", "time", "The minute of a time"),
    ("MOD", "a, b", "What is left after dividing"),
    ("MONTHNAME", "date", "The name of the month"),
    ("NTH_VALUE", "value, n", "The value in the window's nth row"),
    ("NTILE", "n", "The row's share when the window is cut into n"),
    ("PERCENT_RANK", "", "The rank as a share from 0 to 1"),
    ("PI", "", "3.141593"),
    ("POSITION", "part IN text", "Where a part starts, or 0"),
    ("POW", "base, exponent", "A power"),
    ("POWER", "base, exponent", "A power"),
    ("QUARTER", "date", "The quarter of the year, from 1 to 4"),
    ("RAND", "", "A random number from 0 to 1"),
    ("RANK", "", "The rank within the window, with gaps"),
    ("REGEXP_LIKE", "text, pattern", "Whether a text matches a pattern"),
    ("REGEXP_REPLACE", "text, pattern, new", "The text with matches replaced"),
    ("REGEXP_SUBSTR", "text, pattern", "The part that matches a pattern"),
    ("REPEAT", "text, n", "The text n times"),
    ("REVERSE", "text", "The text backwards"),
    ("RIGHT", "text, n", "The last n characters"),
    ("ROW_COUNT", "", "How many rows the last statement changed"),
    ("RPAD", "text, length, fill", "The text filled up on the right"),
    ("RTRIM", "text", "The text without spaces after it"),
    ("SECOND", "time", "The second of a time"),
    ("SEC_TO_TIME", "seconds", "A time from seconds"),
    ("SHA2", "text, bits", "A SHA-2 checksum"),
    ("SIGN", "number", "-1, 0 or 1"),
    ("SLEEP", "seconds", "Waits, then returns 0"),
    ("SQRT", "number", "The square root"),
    ("STDDEV", "number", "The standard deviation of a group"),
    ("STR_TO_DATE", "text, format", "A date read from a text"),
    ("SUBDATE", "date, days", "A date moved back"),
    ("SUBSTR", "text, start, length", "Part of a text. Counts from 1"),
    ("SUBSTRING_INDEX", "text, separator, n", "The text before the nth separator"),
    ("TIME", "value", "The time part of a date and time"),
    ("TIMEDIFF", "later, earlier", "The time between two times"),
    ("TIMESTAMP", "value", "A date and time"),
    ("TIMESTAMPADD", "unit, n, time", "A time moved by n units"),
    ("TIMESTAMPDIFF", "unit, earlier, later", "The whole units between two times"),
    ("TIME_FORMAT", "time, format", "A time written in a format"),
    ("TO_BASE64", "bytes", "Base64 text"),
    ("TO_DAYS", "date", "The days since year 0"),
    ("TRUNCATE", "number, decimals", "The number cut off without rounding"),
    ("UNHEX", "text", "Bytes from hexadecimal digits"),
    ("UNIX_TIMESTAMP", "time", "The seconds since 1970"),
    ("USER", "", "The user and host of this session"),
    ("UTC_TIMESTAMP", "", "The date and time in UTC"),
    ("UUID", "", "A new UUID"),
    ("UUID_TO_BIN", "text", "A UUID as 16 bytes"),
    ("VALUES", "column", "The value that was to be inserted"),
    ("VARIANCE", "number", "The variance of a group"),
    ("VERSION", "", "The server's version"),
    ("WEEK", "date", "The week of the year"),
    ("WEEKDAY", "date", "The weekday from 0, which is Monday, to 6"),
    ("WEEKOFYEAR", "date", "The ISO week of the year"),
    ("YEARWEEK", "date", "The year and week as one number"),
];
