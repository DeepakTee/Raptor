//! Every action, once: its name, shortcut and command (UI-7). The menu bar, the
//! palette and the right-click menus read this list.

use gpui_kit::{
    Action, App, KeyBinding, KeyBindingContextPredicate, Menu, MenuItem, OsAction,
    base::input::{Copy, Cut, Paste, Redo, SelectAll, Undo},
};
use raptor_app::PRODUCT_NAME;

/// The menu that an action is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The menu with the app's name.
    App,
    /// Files and tabs.
    File,
    /// Changing text.
    Edit,
    /// What is shown.
    View,
    /// Running queries.
    Query,
    /// Connections and schemas.
    Connection,
    /// About the app itself.
    Help,
}

/// One action.
pub struct Entry {
    /// What the user calls it.
    pub name: &'static str,
    /// Its menu.
    pub place: Place,
    /// Its shortcuts. The first one is shown.
    pub keys: &'static [&'static str],
    /// The command.
    pub action: fn() -> Box<dyn Action>,
}

macro_rules! entries {
    ($($(#[$doc:meta])* $action:ident, $name:literal, $place:ident, [$($key:literal),*];)*) => {
        gpui_kit::actions!(raptor, [$($(#[$doc])* $action),*]);

        /// Every action, in the order of the menus.
        pub static ENTRIES: &[Entry] = &[$(Entry {
            name: $name,
            place: Place::$place,
            keys: &[$($key),*],
            action: || Box::new($action),
        }),*];
    };
}

entries! {
    /// Shows every action.
    ShowPalette, "Command Palette…", App, ["cmd-shift-p"];
    /// Lists the themes.
    ChooseTheme, "Choose Theme…", App, [];
    /// Lists the fonts for the editor and the results.
    ChooseFont, "Choose Font…", App, [];
    /// Hides the app.
    Hide, "Hide Raptor", App, ["cmd-h"];
    /// Ends the app.
    Quit, "Quit Raptor", App, ["cmd-q"];

    /// Opens an empty scratch file.
    NewTab, "New Tab", File, ["cmd-t", "cmd-n"];
    /// Opens a file.
    OpenFile, "Open…", File, ["cmd-o"];
    /// Writes the file.
    Save, "Save", File, ["cmd-s"];
    /// Writes to another file.
    SaveAs, "Save As…", File, ["cmd-shift-s"];
    /// Closes the tab.
    CloseTab, "Close Tab", File, ["cmd-w"];
    /// Closes every tab but the one in front.
    CloseOtherTabs, "Close Other Tabs", File, [];
    /// Opens the tab again that was closed last.
    ReopenTab, "Reopen Closed Tab", File, ["cmd-shift-t"];
    /// Lists the closed scratch files.
    ShowClosed, "Closed Queries…", File, [];

    /// Searches in the query.
    Find, "Find…", Edit, ["cmd-f"];
    /// Turns lines into comments and back.
    ToggleComment, "Toggle Comment", Edit, ["cmd-/"];
    /// Shows suggestions.
    ShowCompletion, "Show Completion", Edit, ["ctrl-space", "alt-escape"];
    /// Shows what the name at the cursor stands for.
    GoToDefinition, "Go to Definition", Edit, ["f12"];

    /// Shows or hides the schema tree.
    ToggleTree, "Show or Hide Schema", View, ["cmd-b"];
    /// Moves to the schema tree.
    FocusTree, "Go to Schema", View, ["cmd-1"];
    /// Moves to the editor.
    FocusEditor, "Go to Editor", View, ["cmd-2"];
    /// Moves to the results.
    FocusResults, "Go to Results", View, ["cmd-3"];
    /// Moves to the tab on the right.
    NextTab, "Next Tab", View, ["ctrl-tab", "cmd-shift-]"];
    /// Moves to the tab on the left.
    PreviousTab, "Previous Tab", View, ["ctrl-shift-tab", "cmd-shift-["];
    /// Makes text bigger.
    BiggerText, "Bigger Text", View, ["cmd-=", "cmd-+"];
    /// Makes text smaller.
    SmallerText, "Smaller Text", View, ["cmd--"];
    /// Makes text as big as usual.
    UsualText, "Usual Text Size", View, ["cmd-0"];

    /// Runs the current statement or the selection.
    Run, "Run", Query, ["cmd-enter"];
    /// Runs every statement in the file.
    RunFile, "Run Whole File", Query, ["cmd-shift-enter"];
    /// Shows the plan of the current statement, without running it.
    Explain, "Explain", Query, ["cmd-alt-enter"];
    /// Runs the current statement and shows its plan with measured times.
    ExplainAndRun, "Explain and Run", Query, [];
    /// Changes between the tree and the server's text of a plan.
    ShowPlanText, "Show Plan as Tree or Text", Query, [];
    /// Stops the query.
    CancelQuery, "Cancel Query", Query, ["cmd-."];
    /// Lists the statements that were run.
    ShowHistory, "Query History…", Query, ["cmd-y"];
    /// Forgets the statements that were run.
    ClearHistory, "Clear Query History…", Query, [];
    /// Keeps the current statement or the selection under a name.
    AddFavorite, "Add to Favorites…", Query, ["cmd-d"];
    /// Lists the favorite queries.
    ShowFavorites, "Favorites…", Query, ["cmd-shift-d"];
    /// Changes or deletes a favorite query.
    EditFavorite, "Edit Favorite…", Query, [];
    /// Chooses how many rows a query may return.
    ChooseLimit, "Row Limit…", Query, [];
    /// Runs the query of the result again, without a limit.
    LoadAllRows, "Load All Rows…", Query, [];
    /// Moves to the result on the right.
    NextResult, "Next Result", Query, ["cmd-alt-]"];
    /// Moves to the result on the left.
    PreviousResult, "Previous Result", Query, ["cmd-alt-["];
    /// Shows the whole value of the cell, or closes it.
    ShowValue, "Show Value", Query, [];
    /// Sorts the loaded rows by the column of the cell.
    SortColumn, "Sort by Column", Query, [];
    /// Searches in the loaded rows.
    FindInResults, "Find in Results…", Query, [];
    /// Moves to the next match in the rows.
    FindNext, "Next Match in Results", Query, ["cmd-g"];
    /// Moves to the match before.
    FindPrevious, "Previous Match in Results", Query, ["cmd-shift-g"];
    /// Hides the rows without a match, or shows every row again.
    FilterResults, "Filter Results", Query, [];
    /// Shows only the rows that have the value of the cell in its column.
    FilterByValue, "Filter by This Value", Query, [];
    /// Reads the row that the value of the cell points to.
    GoToReferenced, "Go to Referenced Row", Query, [];
    /// Reads the rows that point to the row of the cell.
    ShowReferencing, "Show Referencing Rows…", Query, [];
    /// Copies the selected cells in a format to choose.
    CopyAs, "Copy As…", Query, ["cmd-shift-c"];
    /// Copies the whole result in a format to choose.
    CopyAllAs, "Copy Whole Result As…", Query, [];
    /// Copies the selected cells as CSV.
    CopyCsv, "Copy as CSV", Query, [];
    /// Copies the selected cells as statements.
    CopyInsert, "Copy as INSERT", Query, [];
    /// Writes the result to a file in a format to choose.
    ExportAs, "Export As…", Query, [];
    /// Keeps the result when the next statement runs, or no longer.
    PinResult, "Pin or Unpin Result", Query, ["cmd-alt-p"];
    /// Opens the statement of the result in a new tab.
    OpenStatement, "Open Statement of Result", Query, [];
    /// Frees the memory of the result.
    CloseResult, "Close Result", Query, [];

    /// Lists every table.
    GoToTable, "Go to Table…", Connection, ["cmd-p"];
    /// Chooses the tab's connection.
    ChooseConnection, "Choose Connection…", Connection, ["cmd-k"];
    /// Chooses the tab's default schema.
    ChooseSchema, "Choose Schema…", Connection, ["cmd-shift-k"];
    /// Opens an empty connection form.
    NewConnection, "New Connection…", Connection, [];
    /// Opens the form with the tab's connection.
    EditConnection, "Edit Connection…", Connection, [];
    /// Connects the tab's connection.
    Connect, "Connect", Connection, [];
    /// Stops connecting, or reading the schema.
    StopConnecting, "Stop Connecting or Loading", Connection, [];
    /// Closes the tab's connection.
    Disconnect, "Disconnect", Connection, [];
    /// Reads the schema again.
    RefreshSchema, "Refresh Schema", Connection, ["cmd-r"];
    /// Copies the name of what is selected in the tree.
    CopyName, "Copy Name", Connection, [];
    /// Shows the comment and definition of what is selected in the tree.
    ShowDetails, "Show Details", Connection, [];

    /// Opens the page with all versions. The app never looks by itself.
    OpenReleases, "Check for New Versions", Help, [];
}

/// The page with all versions. Only a release knows it
/// (`scripts/release/build.sh`); other builds leave the action out.
pub const RELEASES: Option<&str> = match option_env!("RAPTOR_RELEASES_URL") {
    Some(url) if !url.is_empty() => Some(url),
    _ => None,
};

/// The entry of an action.
pub fn entry(action: &dyn Action) -> Option<&'static Entry> {
    ENTRIES.iter().find(|entry| (entry.action)().partial_eq(action))
}

/// Shows a shortcut as macOS writes it, such as `⇧⌘P`.
pub fn shown_keys(keys: &str) -> String {
    let mut parts: Vec<&str> = keys.split('-').collect();
    // `cmd--` ends with the key `-`.
    if keys.ends_with("--") {
        parts.truncate(parts.len() - 2);
        parts.push("-");
    }
    let key = parts.pop().unwrap_or_default();
    let mut shown = String::new();
    for (name, sign) in [("ctrl", '⌃'), ("alt", '⌥'), ("shift", '⇧'), ("cmd", '⌘')] {
        if parts.contains(&name) {
            shown.push(sign);
        }
    }
    match key {
        "enter" => shown.push('↩'),
        "escape" => shown.push('⎋'),
        "tab" => shown.push('⇥'),
        "space" => shown.push_str("Space"),
        key => shown.push_str(&key.to_uppercase()),
    }
    shown
}

/// Binds the shortcuts and fills the menu bar. Call it after `gpui_kit::init`.
pub fn install(cx: &mut App) {
    for entry in ENTRIES {
        for keys in entry.keys {
            // Text fields have shortcuts of their own, such as Cmd+Enter. A
            // binding for them that comes later wins.
            for context in [None, KeyBindingContextPredicate::parse("Input").ok()] {
                let (action, context) = ((entry.action)(), context.map(Into::into));
                // A test loads them all.
                if let Ok(binding) = KeyBinding::load(keys, action, context, false, None, cx) {
                    cx.bind_keys([binding]);
                }
            }
        }
    }
    if let Some(page) = RELEASES {
        cx.on_action(move |_: &OpenReleases, cx| cx.open_url(page));
    }
    cx.set_menus(menus());
}

fn menus() -> Vec<Menu> {
    let group = |place| {
        let entries = ENTRIES.iter().filter(move |entry| entry.place == place);
        entries.map(|entry| MenuItem::Action {
            name: entry.name.into(),
            action: (entry.action)(),
            os_action: None,
            checked: false,
            disabled: false,
        })
    };
    let mut edit = vec![
        MenuItem::os_action("Undo", Undo, OsAction::Undo),
        MenuItem::os_action("Redo", Redo, OsAction::Redo),
        MenuItem::separator(),
        MenuItem::os_action("Cut", Cut, OsAction::Cut),
        MenuItem::os_action("Copy", Copy, OsAction::Copy),
        MenuItem::os_action("Paste", Paste, OsAction::Paste),
        MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        MenuItem::separator(),
    ];
    edit.extend(group(Place::Edit));
    let mut menus = vec![
        Menu::new(PRODUCT_NAME).items(group(Place::App)),
        Menu::new("File").items(group(Place::File)),
        Menu::new("Edit").items(edit),
        Menu::new("View").items(group(Place::View)),
        Menu::new("Query").items(group(Place::Query)),
        Menu::new("Connection").items(group(Place::Connection)),
    ];
    if RELEASES.is_some() {
        menus.push(Menu::new("Help").items(group(Place::Help)));
    }
    menus
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use gpui_kit::Keystroke;

    use super::*;

    #[test]
    fn every_action_is_complete_and_unique() {
        let (mut names, mut keys) = (HashSet::new(), HashSet::new());
        for entry in ENTRIES {
            assert!(names.insert(entry.name), "{} is there twice", entry.name);
            assert_eq!(super::entry(&*(entry.action)()).unwrap().name, entry.name);
            for key in entry.keys {
                assert!(keys.insert(key), "{key} is there twice");
                Keystroke::parse(key).unwrap();
            }
        }
    }

    #[test]
    fn the_shortcuts_are_those_of_the_prd() {
        for (name, keys) in [
            ("Run", "cmd-enter"),
            ("Run Whole File", "cmd-shift-enter"),
            ("Explain", "cmd-alt-enter"),
            ("Cancel Query", "cmd-."),
            ("Show Completion", "ctrl-space"),
            ("Show Completion", "alt-escape"),
            ("Go to Definition", "f12"),
            ("Pin or Unpin Result", "cmd-alt-p"),
            ("New Tab", "cmd-t"),
            ("Close Tab", "cmd-w"),
            ("Reopen Closed Tab", "cmd-shift-t"),
            ("Save", "cmd-s"),
            ("Save As…", "cmd-shift-s"),
            ("Open…", "cmd-o"),
            ("Go to Table…", "cmd-p"),
            ("Command Palette…", "cmd-shift-p"),
            ("Find…", "cmd-f"),
            ("Toggle Comment", "cmd-/"),
            ("Show or Hide Schema", "cmd-b"),
        ] {
            let entry = ENTRIES.iter().find(|entry| entry.name == name).unwrap();
            assert!(entry.keys.contains(&keys), "{name}");
        }
    }

    #[test]
    fn shortcuts_look_like_on_a_mac() {
        for (keys, shown) in [
            ("cmd-shift-p", "⇧⌘P"),
            ("ctrl-space", "⌃Space"),
            ("cmd--", "⌘-"),
            ("cmd-.", "⌘."),
            ("cmd-enter", "⌘↩"),
        ] {
            assert_eq!(shown_keys(keys), shown);
        }
    }
}
