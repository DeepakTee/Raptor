//! Keeping queries under a name, and finding them while typing.

use std::{path::Path, time::Duration};

use raptor_app::*;
use raptor_db::{block_on, timeout};

struct App {
    service: LocalService,
    events: EventStream,
}

fn app(folder: Option<&Path>) -> App {
    let folders = folder.map(|folder| Folders::inside(folder).unwrap());
    let service = LocalService::new(Setup { folders, ..Setup::default() });
    App { events: service.events(), service }
}

impl App {
    fn all(&self, command: Command) -> Vec<EventKind> {
        let request = Request { actor: Actor::User, command, limits: Limits::default() };
        let job = self.service.submit(request);
        let mut found = Vec::new();
        while !matches!(found.last(), Some(EventKind::Finished { .. } | EventKind::Failed(_))) {
            let next = block_on(timeout(Duration::from_secs(10), self.events.next()));
            let event = next.expect("something happens").expect("the service runs");
            if event.job == job {
                found.push(event.kind);
            }
        }
        found
    }

    fn list(&self, command: Command) -> Vec<Favorite> {
        match self.all(command).swap_remove(0) {
            EventKind::Favorites(all) => all,
            other => panic!("{other:?}"),
        }
    }

    fn save(&self, favorite: &Favorite) -> Vec<Favorite> {
        self.list(Command::SaveFavorite { favorite: Box::new(favorite.clone()) })
    }

    /// The favorites that completion offers after this text.
    fn offered(&self, text: &str) -> Vec<String> {
        let command = Command::Complete {
            profile: None,
            current_schema: None,
            text: text.into(),
            cursor: text.len(),
            document_version: 1,
            trigger: CompletionTrigger::Typed,
        };
        let EventKind::Completed(list) = self.all(command).swap_remove(0) else { panic!() };
        let found = list.items.into_iter().filter(|item| item.kind == ItemKind::Favorite);
        found.map(|item| item.insert).collect()
    }
}

#[test]
fn a_change_counts_at_once_and_after_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    for folder in [Some(folder.path()), None] {
        let app = app(folder);
        assert_eq!(app.offered("top"), [""; 0]);
        let mut top = Favorite::new(" Top ", " top ", "\nSELECT 1\n");
        let saved = app.save(&top);
        assert_eq!(
            (&*saved[0].name, &*saved[0].alias, &*saved[0].statement),
            ("Top", "top", "SELECT 1")
        );
        assert_eq!(app.offered("top"), ["SELECT 1"]);
        top.statement = "SELECT 2".into();
        assert_eq!(app.save(&top).len(), 1);
        assert_eq!(app.offered("top"), ["SELECT 2"]);
        let taken = Command::SaveFavorite { favorite: Box::new(Favorite::new("x", "TOP", "x")) };
        let problem = ServiceError::BadFavorite(FavoriteProblem::AliasTaken);
        assert_eq!(app.all(taken), [EventKind::Failed(problem)]);
        if folder.is_some() {
            assert_eq!(self::app(folder).offered("to"), ["SELECT 2"]);
        }
        assert_eq!(app.list(Command::DeleteFavorite { id: top.id }), []);
        assert_eq!(app.offered("top"), [""; 0]);
        assert_eq!(app.list(Command::ListFavorites), []);
    }
}

#[test]
fn a_damaged_file_stops_neither_typing_nor_its_repair() {
    let folder = tempfile::tempdir().unwrap();
    let app = app(Some(folder.path()));
    app.save(&Favorite::new("Top", "top", "SELECT 1"));
    let file = folder.path().join("config/favorites.toml");
    let good = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, "version = ").unwrap();
    let failed = app.all(Command::ListFavorites);
    assert!(matches!(&failed[..], [EventKind::Failed(ServiceError::Files(_))]), "{failed:?}");
    assert_eq!(app.offered("top"), [""; 0]);
    let more = Command::SaveFavorite { favorite: Box::new(Favorite::new("a", "a", "a")) };
    assert!(matches!(&app.all(more)[..], [EventKind::Failed(_)]));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "version = ");
    std::fs::write(&file, good).unwrap();
    assert_eq!(app.offered("top"), ["SELECT 1"]);
}
