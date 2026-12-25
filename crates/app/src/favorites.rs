//! The queries that the user keeps under a name.

use std::{fmt, sync::Arc};

use raptor_store::{Favorite, StoreError};
use serde::{Deserialize, Serialize};

use crate::{EventKind, JobId, ServiceError, core::Core, jobs::lock};

/// Why a favorite query cannot be kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FavoriteProblem {
    /// It has no name.
    NoName,
    /// Its alias is not one word, so completion could not find it.
    BadAlias,
    /// Another one has this alias.
    AliasTaken,
    /// There is no query.
    NoStatement,
}

impl fmt::Display for FavoriteProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoName => "The name is missing.",
            Self::BadAlias => "One word of letters, digits and _ that begins with a letter.",
            Self::AliasTaken => "Another favorite has this alias.",
            Self::NoStatement => "The query is missing.",
        })
    }
}

/// Removes the space around the texts, and says what is wrong with the rest.
fn check(favorite: &mut Favorite, others: &[Favorite]) -> Result<(), FavoriteProblem> {
    for text in [&mut favorite.name, &mut favorite.alias, &mut favorite.statement] {
        *text = text.trim().to_owned();
    }
    let Favorite { id, name, alias, statement, .. } = favorite;
    let is_word = alias.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && alias.chars().all(|c| c.is_alphanumeric() || c == '_');
    if name.is_empty() {
        Err(FavoriteProblem::NoName)
    } else if !is_word {
        Err(FavoriteProblem::BadAlias)
    } else if others.iter().any(|o| o.id != *id && o.alias.to_lowercase() == alias.to_lowercase()) {
        Err(FavoriteProblem::AliasTaken)
    } else if statement.is_empty() {
        Err(FavoriteProblem::NoStatement)
    } else {
        Ok(())
    }
}

fn files(error: StoreError) -> ServiceError {
    ServiceError::Files(error.to_string())
}

impl Core {
    /// The favorites, for completion. None if their file cannot be read: the user
    /// learns that from the list, not while typing.
    pub fn known_favorites(&self) -> Arc<Vec<Favorite>> {
        if let Some(known) = &*lock(&self.favorites) {
            return known.clone();
        }
        self.read_favorites().unwrap_or_default()
    }

    /// Reads the file again. Without one, the favorites last until the app closes.
    fn read_favorites(&self) -> Result<Arc<Vec<Favorite>>, ServiceError> {
        // Held while reading, so that an older list cannot replace a newer one.
        let mut known = lock(&self.favorites);
        if let Some(store) = &self.files {
            *known = None;
            *known = Some(Arc::new(store.favorites.list().map_err(files)?));
        }
        Ok(known.get_or_insert_default().clone())
    }

    pub fn list_favorites(&self, job: JobId) -> Result<(), ServiceError> {
        let favorites = self.read_favorites()?;
        self.jobs.emit(job, EventKind::Favorites(favorites.to_vec()));
        Ok(())
    }

    pub fn save_favorite(&self, job: JobId, mut favorite: Favorite) -> Result<(), ServiceError> {
        let mut all = self.read_favorites()?.to_vec();
        check(&mut favorite, &all).map_err(ServiceError::BadFavorite)?;
        if let Some(store) = &self.files {
            store.favorites.save(favorite).map_err(files)?;
        } else {
            match all.iter_mut().find(|f| f.id == favorite.id) {
                Some(old) => *old = favorite,
                None => all.push(favorite),
            }
            *lock(&self.favorites) = Some(Arc::new(all));
        }
        self.list_favorites(job)
    }

    pub fn delete_favorite(&self, job: JobId, id: &str) -> Result<(), ServiceError> {
        if let Some(store) = &self.files {
            store.favorites.delete(id).map_err(files)?;
        } else if let Some(known) = &mut *lock(&self.favorites) {
            Arc::make_mut(known).retain(|f| f.id != id);
        }
        self.list_favorites(job)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alias_is_one_word_that_only_one_has() {
        let other = Favorite::new("Other", "Sales", "SELECT 1");
        let check = |name, alias, text| {
            super::check(&mut Favorite::new(name, alias, text), std::slice::from_ref(&other))
        };
        for alias in ["top10", "_x", "größe", " padded "] {
            assert_eq!(check("n", alias, "SELECT 1"), Ok(()), "{alias}");
        }
        for alias in ["", "two words", "a-b", "1st", "a.b", "a;"] {
            assert_eq!(check("n", alias, "x"), Err(FavoriteProblem::BadAlias), "{alias}");
        }
        assert_eq!(check("n", "sALES", "x"), Err(FavoriteProblem::AliasTaken));
        assert_eq!(check(" ", "a", "x"), Err(FavoriteProblem::NoName));
        assert_eq!(check("n", "a", "\n"), Err(FavoriteProblem::NoStatement));
        assert_eq!(super::check(&mut other.clone(), &[other]), Ok(()), "it may keep its own");
    }
}
