//! `raptor-cli complete` and `raptor-cli define`

use raptor_app::{
    Command, CompletionItem, CompletionList, CompletionTrigger, Definition, EventKind, ItemKind,
    LocalService, ProfileId, Setup,
    catalog::ObjectKind,
    catalog::test_support::{large, shop_and_billing, snapshot},
};

use crate::{Problem, connect};

#[derive(Default)]
struct Options {
    catalog: Option<String>,
    profile: Option<String>,
    uri: Option<String>,
    schema: Option<String>,
    json: bool,
    sql: Option<String>,
}

fn read(mut arguments: impl Iterator<Item = String>) -> Result<Options, Problem> {
    let mut options = Options::default();
    while let Some(argument) = arguments.next() {
        let mut value =
            || arguments.next().ok_or(Problem::Usage(format!("`{argument}` needs a value.")));
        match argument.as_str() {
            "--catalog" => options.catalog = Some(value()?),
            "--profile" => options.profile = Some(value()?),
            "--uri" => options.uri = Some(value()?),
            "--schema" => options.schema = Some(value()?),
            "--json" => options.json = true,
            other if other.starts_with("--") => {
                return Err(Problem::Usage(format!("There is no option `{other}`.")));
            }
            _ if options.sql.is_none() => options.sql = Some(argument),
            _ => return Err(Problem::Usage("Give the SQL as one quoted argument.".into())),
        }
    }
    Ok(options)
}

/// Prints suggestions, or what the name at the cursor stands for.
pub fn run(
    arguments: impl Iterator<Item = String>,
    folder: Option<String>,
    define: bool,
) -> Result<(), Problem> {
    let options = read(arguments)?;
    let usage = |text: &str| Problem::Usage(text.into());
    let sql = options.sql.ok_or_else(|| usage("The SQL is missing."))?;
    let (before, after) = sql.split_once('|').ok_or_else(|| usage("Mark the cursor with `|`."))?;
    let (service, profile, schema) = match (options.catalog, options.profile, options.uri) {
        (Some(name), None, None) => {
            let (delta, schema) = match name.as_str() {
                "shop" => (shop_and_billing(), "shop"),
                "large" => (large(), "app_0"),
                _ => return Err(usage("The sample catalogs are `shop` and `large`.")),
            };
            let profile = ProfileId(name);
            let catalogs = vec![(profile.clone(), snapshot(delta))];
            let service = LocalService::new(Setup { catalogs, ..Setup::default() });
            (service, profile, Some(schema.to_owned()))
        }
        (None, Some(name), None) => {
            let service = connect::service(folder)?;
            let profile = connect::saved(&service, &name)?;
            connect::connected(service, profile)?
        }
        (None, None, Some(uri)) => {
            let service = connect::service(folder)?;
            let profile = connect::from_uri(&service, &uri)?;
            connect::connected(service, profile)?
        }
        _ => return Err(usage("Choose one of --profile, --uri and --catalog.")),
    };
    let (schema, text) = (options.schema.or(schema), format!("{before}{after}"));
    let command = if define {
        Command::Define {
            profile: Some(profile.clone()),
            current_schema: schema,
            text: text.clone(),
            cursor: before.len(),
        }
    } else {
        Command::Complete {
            profile: Some(profile.clone()),
            current_schema: schema,
            text: text.clone(),
            cursor: before.len(),
            document_version: 1,
            trigger: CompletionTrigger::Invoked,
        }
    };
    let (mut list, mut definition) = (CompletionList::default(), None);
    connect::perform(&service, command, |event| match event {
        EventKind::Completed(found) => list = found,
        EventKind::Defined(found) => definition = found,
        _ => {}
    })?;
    // Waits until the schema is on disk, for the next time.
    connect::perform(&service, Command::Disconnect { profile }, |_| {})?;
    let json = if define {
        let Some(definition) = definition else {
            return Err(Problem::Failed("It is not certain what this name stands for.".into()));
        };
        if !options.json {
            println!("{}", describe(&definition, &text));
            return Ok(());
        }
        serde_json::to_string_pretty(&definition)
    } else {
        if !options.json {
            print(&list);
            return Ok(());
        }
        serde_json::to_string_pretty(&list)
    };
    println!("{}", json.map_err(|e| Problem::Failed(e.to_string()))?);
    Ok(())
}

fn describe(definition: &Definition, text: &str) -> String {
    match definition {
        Definition::Place(place) => {
            let before = &text[..place.start];
            let line = before.matches('\n').count() + 1;
            let column = before.chars().rev().take_while(|&c| c != '\n').count() + 1;
            format!("{} at line {line}, column {column}", &text[place.range()])
        }
        Definition::Object { schema, object, column: Some(column) } => {
            format!("column {schema}.{}.{column}", object.name)
        }
        Definition::Object { schema, object, column: None } => {
            let kind = match object.kind {
                ObjectKind::Table => "table",
                ObjectKind::View => "view",
                ObjectKind::Procedure => "procedure",
                ObjectKind::Function => "function",
                ObjectKind::Trigger => "trigger",
            };
            format!("{kind} {schema}.{}", object.name)
        }
    }
}

fn print(list: &CompletionList) {
    let width = |text: fn(&CompletionItem) -> usize| list.items.iter().map(text).max().unwrap_or(0);
    let labels = width(|i| i.label.chars().count()).min(40);
    for item in &list.items {
        let kind = kind(item.kind);
        let detail = item.detail.as_deref().unwrap_or_default();
        let line = format!("{:labels$}  {kind:14}  {detail}", item.label);
        println!("{}", line.trim_end());
    }
    if let Some(inline) = &list.inline {
        println!("inline: {inline}");
    }
}

fn kind(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Column => "column",
        ItemKind::KeyColumn => "key column",
        ItemKind::Table => "table",
        ItemKind::View => "view",
        ItemKind::QueryTable => "query table",
        ItemKind::Schema => "schema",
        ItemKind::Alias => "alias",
        ItemKind::Function => "function",
        ItemKind::Routine => "routine",
        ItemKind::Keyword => "keyword",
        ItemKind::Snippet => "snippet",
        ItemKind::Favorite => "favorite",
        ItemKind::Value => "value",
        ItemKind::JoinCondition => "join condition",
        ItemKind::AllColumns => "all columns",
    }
}
