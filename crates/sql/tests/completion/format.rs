//! Reads case files. The format is described in `README.md`.

use std::collections::HashSet;

use raptor_catalog::ServerVersion;
use raptor_sql::{CompletionTrigger, DiagnosticKind, ItemKind};

/// One query and what must be suggested at its cursor.
#[derive(Debug)]
pub struct Case {
    pub name: String,
    /// `file:line`, to find it again.
    pub place: String,
    pub rules: Vec<String>,
    /// Without the cursor mark.
    pub sql: String,
    /// `None` for cases about underlined errors.
    pub cursor: Option<usize>,
    pub catalog: String,
    pub schema: Option<String>,
    pub server: Option<ServerVersion>,
    pub modes: Vec<String>,
    pub ignore_case: bool,
    pub recent: Vec<String>,
    pub trigger: CompletionTrigger,
    /// PostgreSQL instead of MySQL.
    pub postgres: bool,
    pub pending: bool,
    pub expect: Vec<Expect>,
}

/// Refers to a suggestion.
#[derive(Debug, PartialEq, Eq)]
pub enum Item {
    /// By what the popup shows.
    Label(String),
    /// Any of a kind, written `[kind]`.
    Kind(ItemKind),
}

/// One expectation.
#[derive(Debug, PartialEq, Eq)]
pub enum Expect {
    First(Vec<Item>),
    Exactly(Vec<Item>),
    Include(Vec<Item>),
    Exclude(Vec<Item>),
    Before(Vec<Item>),
    Inserts(Item, String),
    Result(Item, String),
    Detail(Item, String),
    Comment(Item, String),
    Kind(Item, ItemKind),
    Count(usize),
    NoPopup,
    Inline(Option<String>),
    Errors(Vec<(DiagnosticKind, String)>),
}

fn kind(name: &str) -> Result<ItemKind, String> {
    Ok(match name {
        "column" => ItemKind::Column,
        "key column" => ItemKind::KeyColumn,
        "table" => ItemKind::Table,
        "view" => ItemKind::View,
        "query table" => ItemKind::QueryTable,
        "schema" => ItemKind::Schema,
        "alias" => ItemKind::Alias,
        "function" => ItemKind::Function,
        "routine" => ItemKind::Routine,
        "keyword" => ItemKind::Keyword,
        "snippet" => ItemKind::Snippet,
        "favorite" => ItemKind::Favorite,
        "value" => ItemKind::Value,
        "join condition" => ItemKind::JoinCondition,
        "all columns" => ItemKind::AllColumns,
        _ => return Err(format!("no kind of suggestion is called `{name}`")),
    })
}

fn item(text: &str) -> Result<Item, String> {
    match text.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        Some(name) => kind(name).map(Item::Kind),
        None if text.is_empty() => Err("a name is missing".into()),
        None => Ok(Item::Label(text.into())),
    }
}

fn items(text: &str) -> Result<Vec<Item>, String> {
    text.split(", ").map(|part| item(part.trim())).collect()
}

fn words(text: &str) -> Vec<String> {
    text.split(", ").map(|part| part.trim().to_owned()).collect()
}

fn pair(text: &str) -> Result<(Item, String), String> {
    let (left, right) = text.split_once(" => ").ok_or("write it as `name => text`")?;
    Ok((item(left.trim())?, right.trim().to_owned()))
}

fn errors(text: &str) -> Result<Vec<(DiagnosticKind, String)>, String> {
    if text == "none" {
        return Ok(Vec::new());
    }
    text.split(", ")
        .map(|part| match part.trim().split_once(' ') {
            Some(("table", name)) => Ok((DiagnosticKind::UnknownTable, name.to_owned())),
            Some(("column", name)) => Ok((DiagnosticKind::UnknownColumn, name.to_owned())),
            _ => Err("write `none`, `table NAME` or `column NAME`".to_owned()),
        })
        .collect()
}

fn expectation(key: &str, value: &str) -> Result<Option<Expect>, String> {
    Ok(Some(match key {
        "first" => Expect::First(items(value)?),
        "exactly" => Expect::Exactly(items(value)?),
        "include" => Expect::Include(items(value)?),
        "exclude" => Expect::Exclude(items(value)?),
        "before" => Expect::Before(items(value)?),
        "inserts" => pair(value).map(|(item, text)| Expect::Inserts(item, text))?,
        "result" => pair(value).map(|(item, text)| Expect::Result(item, text))?,
        "detail" => pair(value).map(|(item, text)| Expect::Detail(item, text))?,
        "comment" => pair(value).map(|(item, text)| Expect::Comment(item, text))?,
        "kind" => {
            let (item, name) = pair(value)?;
            Expect::Kind(item, kind(&name)?)
        }
        "count" => Expect::Count(value.parse().map_err(|_| "a count is a number")?),
        "popup" if value == "none" => Expect::NoPopup,
        "popup" => return Err("the only choice is `popup: none`".into()),
        "inline" if value == "none" => Expect::Inline(None),
        "inline" => Expect::Inline(Some(value.into())),
        "errors" => Expect::Errors(errors(value)?),
        _ => return Ok(None),
    }))
}

impl Case {
    fn new(name: &str, place: String, pending: bool) -> Self {
        Self {
            name: name.into(),
            place,
            rules: Vec::new(),
            sql: String::new(),
            cursor: None,
            catalog: "shop".into(),
            schema: Some("shop".into()),
            server: None,
            modes: Vec::new(),
            ignore_case: false,
            recent: Vec::new(),
            trigger: CompletionTrigger::Invoked,
            postgres: false,
            pending,
            expect: Vec::new(),
        }
    }

    fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        match key {
            "rule" => self.rules = words(value),
            "sql" => {
                if !self.sql.is_empty() {
                    self.sql.push('\n');
                }
                self.sql.push_str(value);
            }
            "catalog" if crate::catalogs::NAMES.contains(&value) => self.catalog = value.into(),
            "catalog" => return Err(format!("no catalog is called `{value}`")),
            "schema" => self.schema = (value != "none").then(|| value.into()),
            "server" => {
                self.server = Some(value.parse().map_err(|_| "a version looks like `8.4`")?);
            }
            "modes" => self.modes = words(value),
            "table names" if value == "ignore case" => self.ignore_case = true,
            "table names" => return Err("the only choice is `table names: ignore case`".into()),
            "recent" => self.recent = words(value),
            "trigger" if value == "typed" => self.trigger = CompletionTrigger::Typed,
            "trigger" => return Err("the only choice is `trigger: typed`".into()),
            "pending" => self.pending = true,
            _ => match expectation(key, value)? {
                Some(expect) => self.expect.push(expect),
                None => return Err(format!("`{key}` is not a known word")),
            },
        }
        Ok(())
    }

    /// Takes the cursor out of the query and checks that nothing is missing.
    fn finish(&mut self) -> Result<(), String> {
        if self.rules.is_empty() {
            return Err("it has no `rule`".into());
        }
        if self.expect.is_empty() {
            return Err("it expects nothing".into());
        }
        let about_errors = self.expect.iter().filter(|e| matches!(e, Expect::Errors(_))).count();
        if about_errors > 0 {
            if about_errors < self.expect.len() {
                return Err("`errors` cannot be mixed with other expectations".into());
            }
            if self.sql.contains('|') {
                return Err("a case about errors has no cursor".into());
            }
            return Ok(());
        }
        if self.sql.matches('|').count() != 1 {
            return Err("the query needs exactly one cursor, written `|`".into());
        }
        self.cursor = self.sql.find('|');
        self.sql = self.sql.replace('|', "");
        Ok(())
    }
}

/// Reads one file. Reports every mistake, not only the first.
pub fn parse(file: &str, text: &str) -> Result<Vec<Case>, Vec<String>> {
    let mut cases: Vec<Case> = Vec::new();
    let mut mistakes = Vec::new();
    let mut names = HashSet::new();
    let mut all_pending = false;
    let mut all_postgres = false;
    for (number, line) in text.lines().enumerate() {
        let place = format!("{file}:{}", number + 1);
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            mistakes.push(format!("{place}: a line looks like `word: value`"));
            continue;
        };
        let value = value.strip_prefix(' ').unwrap_or(value);
        // Spaces at the end of a query matter.
        let value = if key == "sql" { value } else { value.trim() };
        match (key, cases.last_mut()) {
            ("case", _) => {
                if !names.insert(value.to_owned()) {
                    mistakes.push(format!("{place}: another case is called `{value}`"));
                }
                cases.push(Case { postgres: all_postgres, ..Case::new(value, place, all_pending) });
            }
            ("pending", None) => all_pending = true,
            ("language", None) if value == "postgres" => all_postgres = true,
            (_, None) => mistakes.push(format!("{place}: a case starts with `case: name`")),
            (_, Some(case)) => {
                if let Err(mistake) = case.set(key, value) {
                    mistakes.push(format!("{place}: {mistake}"));
                }
            }
        }
    }
    for case in &mut cases {
        if let Err(mistake) = case.finish() {
            mistakes.push(format!("{}: {}: {mistake}", case.place, case.name));
        }
    }
    if mistakes.is_empty() { Ok(cases) } else { Err(mistakes) }
}
