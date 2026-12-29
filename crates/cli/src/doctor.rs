//! Finds the usual faults of an installation, and tells what to do.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use elench_runtime::local::SharedLocalEngine;
use serde_json::{Value, json};

use crate::hook::{self, STORE};

const USAGE: &str = "usage: elench doctor [--store STORE]
The default store is .elench/local.redb.";
const VERSION: &str = env!("CARGO_PKG_VERSION");

enum State {
    Good,
    /// Not a fault, but a thing that the person can want to know.
    Note,
    Fault,
}
use State::{Fault, Good, Note};

type Check = (State, &'static str, String);

fn server() -> Check {
    let near = std::env::current_exe()
        .ok()
        .map(|path| path.with_file_name("elench-mcp"));
    let program = near
        .filter(|path| path.is_file())
        .unwrap_or_else(|| "elench-mcp".into());
    let output = Command::new(program).arg("--help").output();
    if output.is_ok_and(|output| output.status.success()) {
        return (Good, "Programs", format!("version {VERSION}"));
    }
    let text = "the server `elench-mcp` does not start: run `cargo install --locked elench-mcp`";
    (Fault, "Programs", text.into())
}

fn folder(variable: &str, name: &str) -> PathBuf {
    std::env::var_os(variable)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(name)))
        .unwrap_or_default()
}

/// The version of the plugin in Claude Code.
fn claude_plugin(folder: &Path) -> Option<String> {
    let text = std::fs::read_to_string(folder.join("plugins/installed_plugins.json")).ok()?;
    let installed: Value = serde_json::from_str(&text).ok()?;
    let plugins = installed["plugins"].as_object()?;
    let (_, entry) = plugins
        .iter()
        .find(|(name, _)| name.starts_with("elench@"))?;
    Some(entry[0]["version"].as_str()?.into())
}

/// The version of the plugin in Codex: the newest folder in its cache.
fn codex_plugin(folder: &Path) -> Option<String> {
    let versions = std::fs::read_dir(folder.join("plugins/cache/elench/elench")).ok()?;
    let newest = versions
        .flatten()
        .max_by_key(|entry| entry.metadata().and_then(|data| data.modified()).ok())?;
    newest.file_name().into_string().ok()
}

fn plugins() -> Vec<Check> {
    let claude = folder("CLAUDE_CONFIG_DIR", ".claude");
    let codex = folder("CODEX_HOME", ".codex");
    let agents = [
        (
            "Claude Code",
            claude_plugin(&claude),
            claude,
            "claude plugin update elench@elench",
        ),
        (
            "Codex",
            codex_plugin(&codex),
            codex,
            "codex plugin add elench@elench",
        ),
    ];
    agents
        .into_iter()
        .filter(|(_, _, folder, _)| folder.is_dir())
        .map(|(agent, version, _, update)| match version {
            Some(version) if version == VERSION => (Good, agent, format!("plugin {version}")),
            Some(version) => {
                let text = format!(
                    "the plugin is {version}, but the programs are {VERSION}: run `{update}`"
                );
                (Fault, agent, text)
            }
            None => (
                Note,
                agent,
                "the plugin is not installed: see docs/plugin.md".into(),
            ),
        })
        .collect()
}

fn memory(store: &Path) -> Check {
    if !store.is_file() {
        let text = format!(
            "no file {}: start a session in the folder of the project",
            store.display()
        );
        return (Note, "Memory", text);
    }
    let opened = SharedLocalEngine::open(store, false).map_err(|error| error.to_string());
    match opened.and_then(|engine| engine.run_command("overview", json!({}))) {
        Err(message) => (
            Fault,
            "Memory",
            format!("cannot read {}: {message}", store.display()),
        ),
        Ok(found) => {
            let count = |name: &str| match &found[name] {
                Value::Array(items) => items.len(),
                Value::Object(items) => items.len(),
                _ => 0,
            };
            let text = format!(
                "generation {}, {} notes, {} documents, {} outputs",
                found["generation"].as_u64().unwrap_or(0),
                count("notes"),
                count("documents"),
                found["outputs"]
            );
            match count("dirty") {
                0 => (Good, "Memory", text),
                dirty => (
                    Note,
                    "Memory",
                    format!("{text}, {dirty} out of date: ask the agent for a recompute"),
                ),
            }
        }
    }
}

/// A memory can have private data.
fn privacy(store: &Path) -> Option<Check> {
    let git = |arguments: &[&str]| {
        let mut command = Command::new("git");
        command.args(arguments).arg(store);
        command.output().ok()?.status.code()
    };
    // 0 is an ignored file, 1 is not ignored, and 128 is no repository.
    match git(&["check-ignore", "-q", "--"])? {
        0 => Some((Good, "Private", "git ignores the memory".into())),
        1 => {
            let folder = store.parent().unwrap_or(Path::new("."));
            let text = format!(
                "git does not ignore the memory: run `echo '*' >{}/.gitignore`",
                folder.display()
            );
            Some((Fault, "Private", text))
        }
        _ => None,
    }
}

fn automatic_save(store: &Path) -> Check {
    const NAME: &str = "Auto save";
    if let Ok(fault) = std::fs::read_to_string(hook::fault_file(store)) {
        return (
            Fault,
            NAME,
            format!("the last hook had a fault: {}", fault.trim()),
        );
    }
    if !hook::is_auto_save_on() {
        return (Note, NAME, "ELENCH_AUTO_SAVE has switched it off".into());
    }
    let journals = std::fs::read_dir(store.with_file_name("journal"));
    let last = journals
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|file| file.metadata().ok()?.modified().ok())
        .max();
    let age = last.and_then(|time| SystemTime::now().duration_since(time).ok());
    age.map_or_else(
        || {
            let text = "no event yet: send a prompt to the agent. In Codex, first permit the hooks with /hooks";
            (Note, NAME, text.into())
        },
        |age| (Good, NAME, format!("the last event was {} minutes ago", age.as_secs() / 60)),
    )
}

/// `true` if there is no fault.
pub fn run(mut args: impl Iterator<Item = String>) -> Result<bool, String> {
    let store = match (args.next().as_deref(), args.next(), args.next()) {
        (None, _, _) => PathBuf::from(STORE),
        (Some("--store"), Some(path), None) => path.into(),
        _ => return Err(USAGE.into()),
    };
    let mut checks = vec![server()];
    checks.extend(plugins());
    checks.push(memory(&store));
    if store.is_file() {
        checks.extend(privacy(&store));
        checks.push(automatic_save(&store));
    }
    let mut is_good = true;
    for (state, name, text) in checks {
        let mark = match state {
            Good => "ok   ",
            Note => "note ",
            Fault => {
                is_good = false;
                "FAULT"
            }
        };
        println!("{mark}  {name:<11}  {text}");
    }
    Ok(is_good)
}
