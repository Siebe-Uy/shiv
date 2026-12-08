//! The complock-watch gate: the fresh pack-data, its gameinfo and the
//! downloaded parts, checked with the same typed model Shiv uses.
//!
//! `cargo run --release -p shiv-core --example complock_watch -- FRESH_JSON
//! GAMEINFO LAST_GOOD_JSON PARTS_DIR REPORT_MD [BASELINE_GAMEINFO]`
//!
//! Exit 0 and no report when the update is valid at the same data model;
//! exit 3 with model-change lines written to REPORT_MD when valid data
//! introduces or drops keys/options (requiring a `model` bump); exit 1
//! with failure lines written to REPORT_MD on hard failures; exit 2 on
//! bad arguments or unreadable inputs.

use std::borrow::Cow;
use std::process::ExitCode;

use shiv_core::complock;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (fresh, gameinfo, last_good, parts, report, baseline_gameinfo_path) = match args.as_slice()
    {
        [fresh, gameinfo, last_good, parts, report] => {
            (fresh, gameinfo, last_good, parts, report, None)
        }
        [fresh, gameinfo, last_good, parts, report, baseline_gameinfo] => (
            fresh,
            gameinfo,
            last_good,
            parts,
            report,
            Some(baseline_gameinfo.as_str()),
        ),
        _ => {
            eprintln!(
                "usage: complock_watch FRESH_JSON GAMEINFO LAST_GOOD_JSON PARTS_DIR REPORT_MD [BASELINE_GAMEINFO]"
            );
            return ExitCode::from(2);
        }
    };
    let read = |path: &str| {
        std::fs::read_to_string(path).map_err(|e| eprintln!("cannot read {path}: {e}"))
    };
    let (Ok(fresh), Ok(gameinfo), Ok(last_good)) = (read(fresh), read(gameinfo), read(last_good))
    else {
        return ExitCode::from(2);
    };
    let baseline_gameinfo: Cow<'_, str> = match baseline_gameinfo_path {
        Some(path) => match read(path) {
            Ok(text) => Cow::Owned(text),
            Err(()) => return ExitCode::from(2),
        },
        None => Cow::Borrowed(include_str!("../assets/complock-gameinfo.gi")),
    };
    let mut problems = complock::check_pack(&fresh, &gameinfo, &last_good);
    problems.extend(complock::check_gameinfo_unmapped_changes(
        &gameinfo,
        &baseline_gameinfo,
    ));
    if !problems
        .iter()
        .any(|p| matches!(p, complock::PackProblem::Unparsed(_)))
    {
        problems.extend(complock::check_parts(&fresh, std::path::Path::new(parts)));
    }
    let (model_changes, hard): (Vec<_>, Vec<_>) = problems
        .into_iter()
        .partition(complock::PackProblem::is_model_change);
    if !hard.is_empty() {
        let lines: String = hard.iter().map(|p| format!("- {p}\n")).collect();
        print!("{lines}");
        if let Err(e) = std::fs::write(report, &lines) {
            eprintln!("cannot write {report}: {e}");
            return ExitCode::from(2);
        }
        return ExitCode::FAILURE;
    }
    if !model_changes.is_empty() {
        let lines: String = model_changes.iter().map(|p| format!("- {p}\n")).collect();
        print!("{lines}");
        if let Err(e) = std::fs::write(report, &lines) {
            eprintln!("cannot write {report}: {e}");
            return ExitCode::from(2);
        }
        return ExitCode::from(3);
    }
    println!("pack-data, gameinfo and every part check clean");
    ExitCode::SUCCESS
}
