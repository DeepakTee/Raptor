//! `raptor-cli complete`

use raptor_app::{
    Command, CompletionItem, CompletionList, CompletionTrigger, EventKind, ItemKind, LocalService,
    ProfileId, Setup,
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

pub fn run(arguments: impl Iterator<Item = String>, folder: Option<String>) -> Result<(), Problem> {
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
    let command = Command::Complete {
        profile: Some(profile.clone()),
        current_schema: options.schema.or(schema),
        text: format!("{before}{after}"),
        cursor: before.len(),
        document_version: 1,
        trigger: CompletionTrigger::Invoked,
    };
    let mut found = None;
    connect::perform(&service, command, |event| {
        if let EventKind::Completed(list) = event {
            found = Some(list);
        }
    })?;
    // Waits until the schema is on disk, for the next time.
    connect::perform(&service, Command::Disconnect { profile }, |_| {})?;
    let list = found.unwrap_or_default();
    if options.json {
        let text = serde_json::to_string_pretty(&list);
        println!("{}", text.map_err(|e| Problem::Failed(e.to_string()))?);
    } else {
        print(&list);
    }
    Ok(())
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
