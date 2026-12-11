//! Prints the sessions p-orden would show on this machine: `cargo run -p porden-core --example scan`.
use porden_core::{default_sources, open_sessions, ScanOptions};
use std::time::Instant;

fn main() {
    let mut sources = default_sources();
    for s in &sources {
        for r in s.watch_roots() {
            println!("watch [{}] {}", s.kind(), r.display());
        }
    }
    let t = Instant::now();
    let open = open_sessions(&mut sources, &ScanOptions::new(30));
    let first = t.elapsed();
    let t = Instant::now();
    let again = open_sessions(&mut sources, &ScanOptions::new(30));
    let cached = t.elapsed();
    for s in &open {
        println!("{:8} {:40} {:45} {}", s.source, s.title.chars().take(40).collect::<String>(), s.project.clone().unwrap_or_default(), s.id);
    }
    println!("{} open; first scan {first:?}, cached scan {cached:?}; same={}", open.len(), open == again);
}
