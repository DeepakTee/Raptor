//! Prints the large catalog's memory and lookup times. Run with `--release`.
#![allow(unsafe_code)] // counting memory needs an allocator of our own

use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

use raptor_catalog::{SchemaChange, test_support};

struct Counting;
static USED: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call is passed on to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        USED.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        USED.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn main() {
    let delta = test_support::large();
    let used = || USED.load(Ordering::Relaxed);
    let before = used();
    let copy = delta.clone();
    let as_definitions = used() - before;

    let started = Instant::now();
    let catalog = test_support::snapshot(copy);
    let build = started.elapsed();
    let memory = used() - before; // `copy` is gone by now
    println!("build: {:.1} ms", build.as_secs_f64() * 1e3);
    println!(
        "memory: {:.1} MB (plain definitions take {:.1} MB)",
        memory as f64 / 1e6,
        as_definitions as f64 / 1e6
    );

    let schema = catalog.schema("app_0").expect("the main schema");
    let table = schema.objects().nth(2_000).expect("4,000 tables");
    let name = table.name();
    time("table by name", || schema.relation(black_box(name)).is_some() as usize);
    time("column of a table by name", || table.column(black_box("id")).is_some() as usize);
    time("tables by prefix `cus`", || schema.objects_with_prefix(black_box("cus")).count());
    time("tables by word start `ci`", || schema.objects_with_word_start(black_box("ci")).count());
    time("columns by prefix `cus`", || schema.columns_with_prefix(black_box("cus")).count());
    time("columns by word start `cca`", || {
        schema.columns_with_word_start(black_box("cca")).count()
    });
    time("columns by word start `c`", || schema.columns_with_word_start(black_box("c")).count());
    time("foreign keys to a table", || black_box(table).referenced_by().count());

    let Some(SchemaChange::Structure(one)) = delta.changes.into_iter().nth(1) else {
        unreachable!("the generator returns structures")
    };
    time("refresh of a 250-table schema", || {
        let change = SchemaChange::Structure(one.clone());
        let delta = raptor_catalog::CatalogDelta { settings: None, changes: vec![change] };
        black_box(catalog.apply(delta)).schemas().len()
    });
}

fn time(what: &str, mut work: impl FnMut() -> usize) {
    let mut times: Vec<_> = (0..200)
        .map(|_| {
            let started = Instant::now();
            black_box(work());
            started.elapsed()
        })
        .collect();
    times.sort();
    let us = |at: usize| times[at].as_secs_f64() * 1e6;
    println!("{what}: median {:.2} us, p95 {:.2} us ({} found)", us(100), us(190), work());
}
