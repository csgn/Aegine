//! Measures the engine and writes a report in Markdown.
//!
//! `cargo run --release -p engine-bench -- [--out FILE] [NAME]...`
//!
//! A `NAME` selects the scenarios that contain it. Without `--out`, the report
//! goes to standard output.

mod measure;
mod memory;
mod report;
mod scenarios;

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut out = None;
    let mut names = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg != "--out" {
            names.push(arg);
        } else if let Some(path) = args.next() {
            out = Some(path);
        } else {
            eprintln!("--out needs a file name");
            return ExitCode::FAILURE;
        }
    }
    let selected = |name: &str| names.is_empty() || names.iter().any(|n| name.contains(n.as_str()));
    let mut measurements = Vec::new();
    for scenario in scenarios::SCENARIOS.iter().filter(|s| selected(s.name)) {
        eprintln!("{}", scenario.name);
        measurements.push(measure::measure(scenario));
    }
    if measurements.is_empty() {
        eprintln!("no scenario matches");
        return ExitCode::FAILURE;
    }
    let text = report::report(&measurements);
    let Some(path) = out else {
        print!("{text}");
        return ExitCode::SUCCESS;
    };
    if let Err(e) = std::fs::write(&path, text) {
        eprintln!("cannot write {path}: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
