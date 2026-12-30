//! The hook of Claude Code and Codex. It gives the notes of a project to a new session, and
//! it makes notes at the end of a turn. It never stops the agent: a fault goes into a file.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use elench_runtime::local::SharedLocalEngine;
use serde_json::{Value, json};

mod distill;
mod event;
mod index;
use event::Event;

const USAGE: &str = "usage: elench hook [--store STORE] <EVENT.json
The default store is .elench/local.redb. ELENCH_AUTO_SAVE=off saves no notes.";
/// The memory of the plugin, in the folder of the project.
pub const STORE: &str = ".elench/local.redb";
/// The largest output of a command that the hook reads.
const INPUT: u64 = 32 * 1024 * 1024;
const JOURNAL_DAYS: u64 = 7;

/// The last fault, for `elench doctor`.
pub fn fault_file(store: &Path) -> PathBuf {
    store.with_file_name("hook-error.txt")
}

pub fn is_auto_save_on() -> bool {
    std::env::var("ELENCH_AUTO_SAVE").map_or(true, |value| {
        !matches!(value.to_lowercase().as_str(), "off" | "0" | "false" | "no")
    })
}

pub fn run(mut args: impl Iterator<Item = String>) {
    let store = match (args.next().as_deref(), args.next(), args.next()) {
        (None, _, _) => PathBuf::from(STORE),
        (Some("--store"), Some(path), None) => path.into(),
        _ => return println!("{USAGE}"),
    };
    if let Err(message) = handle(&store) {
        let _ =
            private(&fault_file(&store), false).and_then(|mut file| writeln!(file, "{message}"));
    }
}

fn handle(store: &Path) -> Result<(), String> {
    let mut input = Vec::new();
    let read = io::stdin().lock().take(INPUT).read_to_end(&mut input);
    read.map_err(|error| format!("cannot read the event: {error}"))?;
    // The server makes this folder. Without it, the project has no memory.
    if store
        .parent()
        .is_some_and(|folder| folder != Path::new("") && !folder.is_dir())
    {
        return Ok(());
    }
    let input: Value = serde_json::from_slice(&input)
        .map_err(|error| format!("the event is not JSON: {error}"))?;
    let name = input["hook_event_name"].as_str().unwrap_or("");
    let journals = store.with_file_name("journal");
    let session = input["session_id"].as_str().unwrap_or("");
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    // The ID is the name of a file here.
    let journal =
        (is_auto_save_on() && (1..=100).contains(&session.len()) && session.chars().all(is_name))
            .then(|| journals.join(format!("{session}.jsonl")));
    if name == "SessionStart" {
        remove_old(&journals);
        if store.is_file() {
            let overview = SharedLocalEngine::open(store, false)
                .map_err(|error| error.to_string())?
                .run_command("overview", json!({}))?;
            print!("{}", index::text(&overview));
        }
        if input["source"] == "compact"
            && let Some(events) = journal.and_then(|journal| self::events(&journal))
            && let Some(task) = distill::handoff(&events)
        {
            let chat = input["transcript_path"].as_str();
            print!("{}", index::handoff(&task, chat));
        }
        return Ok(());
    }
    let Some(journal) = journal else {
        return Ok(());
    };
    if name == "Stop" {
        let answer = input["last_assistant_message"].as_str().unwrap_or("");
        return finish(store, &journal, session, answer);
    }
    let project = std::env::current_dir().unwrap_or_default();
    append(&journal, &event::read(&input, &project))
        .map_err(|error| format!("cannot write `{}`: {error}", journal.display()))
}

/// A file that only this user can read.
fn private(path: &Path, is_append: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options
        .create(true)
        .append(is_append)
        .write(true)
        .truncate(!is_append);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// One write for each call: the hooks of parallel tools write to one journal.
fn append(journal: &Path, events: &[Event]) -> io::Result<()> {
    if events.is_empty() {
        return Ok(());
    }
    if let Some(folder) = journal.parent() {
        fs::create_dir_all(folder)?;
    }
    let lines: Vec<String> = events
        .iter()
        .map(|event| event.to_json().to_string())
        .collect();
    let lines = lines.join("\n") + "\n";
    private(journal, true)?.write_all(lines.as_bytes())
}

/// `None` if the session has no event.
fn events(journal: &Path) -> Option<Vec<Event>> {
    let text = fs::read_to_string(journal).ok()?;
    let events = text
        .lines()
        .filter_map(|line| Event::from_json(&serde_json::from_str(line).ok()?));
    Some(events.collect())
}

fn finish(store: &Path, journal: &Path, session: &str, answer: &str) -> Result<(), String> {
    let Some(mut events) = self::events(journal) else {
        return Ok(());
    };
    if events.last().is_none_or(|event| *event == Event::Done) {
        return Ok(());
    }
    // Each later turn of the task needs this answer again.
    let answer = event::answer(answer);
    append(journal, std::slice::from_ref(&answer)).map_err(|error| error.to_string())?;
    events.push(answer);
    let notes = distill::distill(&events);
    let saved = distill::saved(&events);
    if !notes.is_empty() || !saved.is_empty() {
        SharedLocalEngine::open(store, false)
            .map_err(|error| error.to_string())?
            .run_command(
                "add_notes",
                json!({ "notes": notes, "session": session, "saved": saved }),
            )?;
    }
    // After the save: the next turn tries again if the save failed.
    append(journal, &[Event::Done]).map_err(|error| error.to_string())?;
    let _ = fs::remove_file(fault_file(store));
    Ok(())
}

fn remove_old(journals: &Path) {
    let limit = Duration::from_secs(JOURNAL_DAYS * 24 * 60 * 60);
    for file in fs::read_dir(journals).into_iter().flatten().flatten() {
        let changed = file.metadata().and_then(|data| data.modified());
        let age = changed
            .ok()
            .and_then(|time| SystemTime::now().duration_since(time).ok());
        if file.path().extension().is_some_and(|end| end == "jsonl")
            && age.is_some_and(|age| age > limit)
        {
            let _ = fs::remove_file(file.path());
        }
    }
}
