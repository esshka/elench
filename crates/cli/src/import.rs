//! Copies the notes of a different memory program into a store.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use elench_runtime::local::SharedLocalEngine;
use serde_json::{Value, json};

use crate::hook::STORE;

const USAGE: &str =
    "usage: elench import claude-mem [--project NAME] [--from DATABASE] [--store STORE]
Without --project: the name of this folder. Without --from: ~/.claude-mem/claude-mem.db.
The default store is .elench/local.redb. The import does not change the database.";

/// The database can be in use, so the program opens it to read only.
// ponytail: this needs the program `sqlite3`, which macOS has. Link a SQLite library if many
// persons on Linux do not have it.
fn query(database: &Path, sql: &str) -> Result<Vec<String>, String> {
    let done = Command::new("sqlite3")
        .args([
            "-batch",
            "-init",
            "/dev/null",
            "-readonly",
            "-list",
            "-noheader",
        ])
        .arg(database)
        .arg(sql)
        .output()
        .map_err(|_| "this command needs the program `sqlite3`: install it, then try again")?;
    if !done.status.success() {
        let error = String::from_utf8_lossy(&done.stderr);
        return Err(format!(
            "cannot read `{}`: {}",
            database.display(),
            error.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&done.stdout)
        .lines()
        .map(String::from)
        .collect())
}

/// `None` for a row with no title or no text.
fn note(row: &Value) -> Option<Value> {
    let text = |name: &str| {
        row[name]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let kind = match text("type")? {
        "decision" => "decision",
        "bugfix" => "fix",
        _ => "fact",
    };
    let facts: Vec<String> = text("facts")
        .and_then(|facts| serde_json::from_str(facts).ok())
        .unwrap_or_default();
    let body = [
        text("narrative")
            .or(text("text"))
            .or(text("subtitle"))
            .unwrap_or(""),
        &facts.join("\n"),
    ]
    .join("\n");
    let day = text("created_at")?.get(..10)?;
    (!body.trim().is_empty()).then_some(json!({
        "title": text("title")?,
        "text": body.trim(),
        "kind": kind,
        "source": "import",
        "saved": day,
    }))
}

/// The newest note of each title, the oldest note first.
fn notes(rows: &[String]) -> Vec<Value> {
    let mut found: Vec<Value> = Vec::new();
    let rows = rows
        .iter()
        .rev()
        .filter_map(|row| note(&serde_json::from_str(row).ok()?));
    let mut titles = std::collections::BTreeSet::new();
    for note in rows {
        if titles.insert(note["title"].to_string().to_lowercase()) {
            found.push(note);
        }
    }
    found.reverse();
    found
}

fn unknown(database: &Path, project: &str) -> Result<String, String> {
    let sql = "SELECT project FROM observations GROUP BY project ORDER BY count(*) DESC LIMIT 20";
    let names = query(database, sql)?;
    Ok(format!(
        "claude-mem has no notes for the project `{project}`. Give one of its projects with --project: {}",
        names.join(", ")
    ))
}

pub fn run(mut args: impl Iterator<Item = String>) -> Result<String, String> {
    if args.next().as_deref() != Some("claude-mem") {
        return Err(USAGE.into());
    }
    let (mut store, mut project, mut database) = (PathBuf::from(STORE), None, None);
    while let Some(name) = args.next() {
        let value = args.next().filter(|value| !value.is_empty()).ok_or(USAGE)?;
        match name.as_str() {
            "--store" => store = value.into(),
            "--project" => project = Some(value),
            "--from" => database = Some(PathBuf::from(value)),
            _ => return Err(USAGE.into()),
        }
    }
    let database = database
        .or_else(|| Some(std::env::home_dir()?.join(".claude-mem/claude-mem.db")))
        .filter(|path| path.is_file())
        .ok_or("there is no claude-mem database: give its path with --from")?;
    let project = project
        .or_else(|| {
            let folder = std::env::current_dir().ok()?;
            Some(folder.file_name()?.to_str()?.to_string())
        })
        .ok_or("give the name of the project with --project")?;
    // `sensitive` is a note that claude-mem itself keeps out of its results.
    let rows = query(
        &database,
        &format!(
            "SELECT json_object('type',type,'title',title,'subtitle',subtitle,'narrative',narrative,
             'text',text,'facts',facts,'created_at',created_at) FROM observations
             WHERE project = '{}' AND type <> 'sensitive' ORDER BY created_at_epoch, id",
            project.replace('\'', "''")
        ),
    )?;
    let notes = notes(&rows);
    if notes.is_empty() {
        return Err(unknown(&database, &project)?);
    }
    if let Some(folder) = store
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty() && !folder.exists())
    {
        let made = std::fs::create_dir_all(folder);
        // The memory can have private data, so git must ignore it.
        made.and_then(|()| std::fs::write(folder.join(".gitignore"), "*\n"))
            .map_err(|error| format!("cannot make `{}`: {error}", folder.display()))?;
    }
    let result = SharedLocalEngine::open(&store, false)
        .map_err(|error| format!("cannot open `{}`: {error}", store.display()))?
        .run_command("add_notes", json!({ "notes": notes }))?;
    let added = result["added"].as_array().map_or(0, Vec::len);
    let mut text = format!(
        "Project `{project}`: {added} notes added to {}, {} not added because the memory has or had their titles.",
        store.display(),
        result["skipped"]
    );
    if let Some(count) = result["redacted"].as_u64().filter(|_| added > 0) {
        let _ = write!(text, " Secrets removed: {count}.");
    }
    Ok(text)
}
