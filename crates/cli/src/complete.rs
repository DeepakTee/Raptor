//! `raptor-cli complete`

use raptor_app::{
    Actor, Command, CompletionItem, CompletionList, CompletionTrigger, EventKind, ItemKind, Limits,
    LocalService, ProfileId, Request, Service, Setup,
    catalog::test_support::{large, shop_and_billing, snapshot},
};

use crate::Problem;

#[derive(Default)]
struct Options {
    catalog: Option<String>,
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

pub fn run(arguments: impl Iterator<Item = String>) -> Result<(), Problem> {
    let options = read(arguments)?;
    let usage = |text: &str| Problem::Usage(text.into());
    let sql = options.sql.ok_or_else(|| usage("The SQL is missing."))?;
    let (before, after) = sql.split_once('|').ok_or_else(|| usage("Mark the cursor with `|`."))?;
    let name = options.catalog.ok_or_else(|| usage("Choose a catalog with --catalog."))?;
    let (delta, schema) = match name.as_str() {
        "shop" => (shop_and_billing(), "shop"),
        "large" => (large(), "app_0"),
        _ => return Err(usage("The sample catalogs are `shop` and `large`.")),
    };
    let profile = ProfileId(name);
    let service = LocalService::new(Setup {
        catalogs: vec![(profile.clone(), snapshot(delta))],
        ..Setup::default()
    });
    let command = Command::Complete {
        profile: Some(profile),
        current_schema: Some(options.schema.unwrap_or_else(|| schema.into())),
        text: format!("{before}{after}"),
        cursor: before.len(),
        document_version: 1,
        trigger: CompletionTrigger::Invoked,
    };
    let list = ask(&service, command)?;
    if options.json {
        let text = serde_json::to_string_pretty(&list);
        println!("{}", text.map_err(|e| Problem::Failed(e.to_string()))?);
    } else {
        print(&list);
    }
    Ok(())
}

fn ask(service: &dyn Service, command: Command) -> Result<CompletionList, Problem> {
    let events = service.events();
    let job = service.submit(Request { actor: Actor::Cli, command, limits: Limits::default() });
    while let Some(event) = events.next_blocking() {
        match event.kind {
            _ if event.job != job => {}
            EventKind::Completed(list) => return Ok(list),
            EventKind::Failed(error) => return Err(Problem::Failed(format!("Failed: {error:?}"))),
            _ => {}
        }
    }
    Err(Problem::Failed("The service stopped.".into()))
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
        ItemKind::Value => "value",
        ItemKind::JoinCondition => "join condition",
        ItemKind::AllColumns => "all columns",
    }
}
