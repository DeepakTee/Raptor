//! Times the disk cache with the large catalog (PRF: 200 ms to load).

use std::time::{Instant, SystemTime};

use raptor_catalog::test_support::{large, snapshot};
use raptor_store::{CacheStore, CatalogSource, Folders};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!("raptor-cache-{}", std::process::id()));
    let store = CacheStore::new(&Folders::inside(&root)?);
    let catalog = snapshot(large());
    let start = Instant::now();
    let source = CatalogSource { engine: "mysql".into(), database: None };
    store.save("large", &source, &catalog, SystemTime::now())?;
    println!("save: {:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
    let mut times: Vec<f64> = (0..50)
        .map(|_| {
            let start = Instant::now();
            let loaded = store.load("large").expect("it was just saved");
            let time = start.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(loaded.catalog.schemas().len(), catalog.schemas().len());
            time
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "load: median {:.1} ms, p95 {:.1} ms, worst {:.1} ms",
        times[25], times[47], times[49]
    );
    let size = std::fs::metadata(root.join("cache/large.catalog"))?.len();
    println!("file: {:.1} MB", size as f64 / 1e6);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
