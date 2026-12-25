use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use raptor_catalog::{
    CatalogDelta, CatalogSnapshot, LoadStage, SchemaChange, SchemaDef, SchemaNames, ServerSettings,
};
use serde::{Deserialize, Serialize};

use crate::{Folders, StoreError, files};

/// Change it whenever the format or any catalog type changes. Old files are then
/// deleted and the schema is read from the server again.
const VERSION: u32 = 1;
const MARK: &[u8; 8] = b"raptor\0c";
const HEADER: usize = MARK.len() + 4 + 4;

/// A schema from disk, ready to use.
#[derive(Clone, Debug)]
pub struct CachedCatalog {
    /// The schema.
    pub catalog: CatalogSnapshot,
    /// When it was read from the server.
    pub refreshed: SystemTime,
}

#[derive(Serialize, Deserialize)]
struct Contents<S> {
    settings: ServerSettings,
    /// Seconds since 1970.
    refreshed: u64,
    schemas: Vec<(LoadStage, S)>,
}

/// One file for each profile. Losing one costs only time.
#[derive(Debug)]
pub struct CacheStore {
    folder: PathBuf,
}

impl CacheStore {
    /// Uses the app's cache folder.
    pub fn new(folders: &Folders) -> Self {
        Self { folder: folders.cache.clone() }
    }

    fn path(&self, profile: &str) -> PathBuf {
        self.folder.join(files::file_name(profile, "catalog"))
    }

    /// Reads a profile's schema. A file that is damaged or from another version
    /// is deleted. Whatever is wrong, the answer is only `None`.
    pub fn load(&self, profile: &str) -> Option<CachedCatalog> {
        let path = self.path(profile);
        let bytes = files::read(&path).ok()??;
        let loaded = decode(&bytes);
        if loaded.is_none() {
            // If this fails too, the next save replaces it.
            let _ = files::remove(&path);
        }
        loaded
    }

    /// Writes a profile's schema.
    pub fn save(
        &self,
        profile: &str,
        catalog: &CatalogSnapshot,
        refreshed: SystemTime,
    ) -> Result<(), StoreError> {
        let contents = Contents {
            settings: catalog.settings().clone(),
            refreshed: refreshed.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            schemas: catalog.schemas().map(|s| (s.stage(), s.def())).collect::<Vec<_>>(),
        };
        let mut bytes = Vec::from(MARK);
        bytes.extend(VERSION.to_le_bytes());
        bytes.extend([0; 4]);
        let mut bytes = postcard::to_extend(&contents, bytes)
            .map_err(|_| StoreError::Damaged("The schema cannot be written.".into()))?;
        let sum = crc32fast::hash(&bytes[HEADER..]);
        bytes[HEADER - 4..HEADER].copy_from_slice(&sum.to_le_bytes());
        Ok(files::replace(&self.path(profile), &bytes)?)
    }

    /// Deletes a profile's schema.
    pub fn delete(&self, profile: &str) -> Result<(), StoreError> {
        Ok(files::remove(&self.path(profile))?)
    }
}

fn decode(bytes: &[u8]) -> Option<CachedCatalog> {
    let (header, body) = bytes.split_at_checked(HEADER)?;
    let number = |at: usize| Some(u32::from_le_bytes(header.get(at..at + 4)?.try_into().ok()?));
    if !header.starts_with(MARK)
        || number(MARK.len())? != VERSION
        || number(MARK.len() + 4)? != crc32fast::hash(body)
    {
        return None;
    }
    let contents: Contents<SchemaDef> = postcard::from_bytes(body).ok()?;
    let mut names = Vec::new();
    let mut structures = Vec::new();
    for (stage, def) in contents.schemas {
        let mut objects = Vec::new();
        if stage == LoadStage::Structure {
            structures.push(SchemaChange::Structure(def.clone()));
        } else {
            objects = def.objects.iter().map(|o| o.object_name()).collect();
        }
        names.push(SchemaNames { name: def.name, objects });
    }
    let mut changes = vec![SchemaChange::Names(names)];
    changes.append(&mut structures);
    let delta = CatalogDelta { settings: Some(contents.settings), changes };
    Some(CachedCatalog {
        catalog: CatalogSnapshot::default().apply(delta),
        refreshed: UNIX_EPOCH.checked_add(Duration::from_secs(contents.refreshed))?,
    })
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt};

    use proptest::prelude::*;
    use raptor_catalog::{
        ObjectKind, ObjectName,
        test_support::{shop_and_billing, snapshot},
    };

    use super::*;

    fn store() -> (tempfile::TempDir, CacheStore) {
        let root = tempfile::tempdir().unwrap();
        let store = CacheStore::new(&Folders::inside(root.path()).unwrap());
        (root, store)
    }

    fn sample() -> CatalogSnapshot {
        let other = SchemaNames {
            name: "names_only".into(),
            objects: vec![ObjectName { kind: ObjectKind::View, name: "v".into() }],
        };
        let shop = snapshot(shop_and_billing());
        let mut all: Vec<_> = shop
            .schemas()
            .map(|s| SchemaNames {
                name: s.name().into(),
                objects: s.def().objects.iter().map(|o| o.object_name()).collect(),
            })
            .collect();
        all.push(other);
        shop.apply(CatalogDelta { settings: None, changes: vec![SchemaChange::Names(all)] })
    }

    fn everything(catalog: &CatalogSnapshot) -> Vec<(LoadStage, SchemaDef)> {
        catalog.schemas().map(|s| (s.stage(), s.def())).collect()
    }

    #[test]
    fn a_schema_comes_back_as_it_was_saved() {
        let (_root, store) = store();
        assert!(store.load("a").is_none());
        let catalog = sample();
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        store.save("a", &catalog, now).unwrap();
        let loaded = store.load("a").unwrap();
        assert_eq!(everything(&loaded.catalog), everything(&catalog));
        assert_eq!(loaded.catalog.settings(), catalog.settings());
        assert_eq!(loaded.refreshed, now);
        assert!(everything(&catalog).iter().any(|s| s.0 == LoadStage::Names));
        assert!(store.load("b").is_none());
        let mode = fs::metadata(store.path("a")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        store.delete("a").unwrap();
        assert!(store.load("a").is_none());
    }

    #[test]
    fn a_bad_file_is_deleted() {
        let (_root, store) = store();
        store.save("a", &sample(), SystemTime::now()).unwrap();
        let good = fs::read(store.path("a")).unwrap();
        let changed = |at: usize| {
            let mut bytes = good.clone();
            bytes[at] ^= 1;
            bytes
        };
        let mut longer = good.clone();
        longer.push(0);
        for bad in [
            vec![],
            b"text".to_vec(),
            good[..HEADER].to_vec(),
            good[..good.len() / 2].to_vec(),
            good[..good.len() - 1].to_vec(),
            changed(0),
            changed(MARK.len()),
            changed(HEADER - 1),
            changed(good.len() - 1),
            longer,
        ] {
            fs::write(store.path("a"), &bad).unwrap();
            assert!(store.load("a").is_none());
            assert!(!store.path("a").exists());
        }
    }

    proptest! {
        #[test]
        fn no_content_stops_the_app(mut body in proptest::collection::vec(any::<u8>(), 0..200)) {
            let mut bytes = Vec::from(MARK);
            bytes.extend(VERSION.to_le_bytes());
            bytes.extend(crc32fast::hash(&body).to_le_bytes());
            bytes.append(&mut body);
            let _ = decode(&bytes);
        }
    }
}
