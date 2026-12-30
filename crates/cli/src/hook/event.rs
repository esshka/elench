//! One event of a session, from the JSON that Claude Code or Codex gives to a hook.

use std::path::Path;
use std::sync::LazyLock;

use elench_runtime::redact::redact;
use regex::Regex;
use serde_json::{Value, json};

/// The most characters that a journal keeps of one text.
const LONG: usize = 1500;
const ERROR_LINES: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Prompt(String),
    /// A prompt with text that the person did not type: a command, a paste or a document. It
    /// starts a task, but it has no wish of the person.
    Request(String),
    /// The last text of the agent in a turn.
    Answer(String),
    Passed(String),
    Failed {
        command: String,
        error: String,
    },
    Edited(String),
    /// The agent saved a note itself. The ID is absent if the answer of the tool has none.
    Saved(Option<String>),
    /// The events before this one are complete.
    Done,
}

impl Event {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Prompt(text) => json!({ "prompt": text }),
            Self::Request(text) => json!({ "request": text }),
            Self::Answer(text) => json!({ "answer": text }),
            Self::Passed(command) => json!({ "passed": command }),
            Self::Failed { command, error } => json!({ "failed": command, "error": error }),
            Self::Edited(file) => json!({ "edited": file }),
            Self::Saved(note) => json!({ "saved": note }),
            Self::Done => json!("done"),
        }
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        let text = |name: &str| value[name].as_str().map(String::from);
        if value == "done" {
            return Some(Self::Done);
        }
        // Version 0.4.5 wrote only the word.
        if value == "saved" || value.get("saved").is_some() {
            return Some(Self::Saved(text("saved")));
        }
        if let Some(command) = text("failed") {
            let error = text("error")?;
            return Some(Self::Failed { command, error });
        }
        text("prompt")
            .map(Self::Prompt)
            .or_else(|| text("request").map(Self::Request))
            .or_else(|| text("answer").map(Self::Answer))
            .or_else(|| text("passed").map(Self::Passed))
            .or_else(|| text("edited").map(Self::Edited))
    }
}

/// A failed step in the output of a command. A pipe such as `cargo test | tail` hides the
/// exit code, and Codex does not give one.
static FAILURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?m)^\s*(?:error(?:\[\w+\])?:|fatal:|FAIL(?:ED)?\b|npm (?:ERR!|error)\b",
        r"|make(?:\[\d+\])?: \*\*\*|Traceback \(most recent|(?:\w+\.)*\w*(?:Error|Exception):)",
        r"|\bpanicked at\b|^test result: FAILED"
    ))
    .expect("a fixed pattern is correct")
});

/// Text that the person did not type: pasted parts and blocks of code.
static PASTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?s)<pasted_content\b.*?(?:</pasted_content[^>]*>|\z)|```.*?(?:```|\z)",
        r"|(?m:^\s*>.*$)"
    ))
    .expect("a fixed pattern is correct")
});

/// The text without its secrets, and not longer than `LONG`.
fn clean(text: &str) -> String {
    redact(text).0.chars().take(LONG).collect()
}

/// `None` for a message that no person wrote, for example the end of a background task.
fn prompt(text: &str) -> Option<Event> {
    let typed = PASTED.replace_all(text, "\n");
    let typed = typed.trim();
    // A compaction is not a task: the handoff after it is about the work before it.
    if typed.starts_with(['<', '!']) || typed.split_whitespace().next() == Some("/compact") {
        return None;
    }
    // The rules of a long text are not the wishes of the person.
    if typed.is_empty() || typed.starts_with('/') || typed.chars().count() > LONG {
        let shown = if typed.is_empty() { text.trim() } else { typed };
        return (!shown.is_empty()).then(|| Event::Request(clean(shown)));
    }
    Some(Event::Prompt(clean(typed)))
}

pub fn answer(text: &str) -> Event {
    Event::Answer(clean(text))
}

fn output(response: &Value) -> String {
    match response {
        Value::String(text) => text.clone(),
        Value::Object(fields) => ["stdout", "stderr", "output"]
            .iter()
            .filter_map(|name| fields.get(*name)?.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The ID in the answer of `elench_save_note`. The hook documents of the two agents do not
/// tell which part of the MCP result they give.
fn note_id(response: &Value) -> Option<String> {
    match response {
        Value::String(text) => note_id(&serde_json::from_str(text).ok()?),
        Value::Array(parts) => parts.iter().find_map(note_id),
        Value::Object(fields) => match fields.get("note") {
            Some(note) => note.as_str().map(String::from),
            None => ["structuredContent", "content", "text"]
                .iter()
                .find_map(|name| note_id(fields.get(*name)?)),
        },
        _ => None,
    }
}

/// The lines from the first failure. A Python traceback and an output with no known mark
/// have the cause at the end.
fn error_lines(output: &str) -> String {
    let start = FAILURE
        .find_iter(output)
        .find(|found| !found.as_str().trim_start().starts_with("Traceback"))
        .map(|found| found.start());
    let lines: Vec<&str> = output[start.unwrap_or(0)..]
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty() && !line.starts_with("Exit code") && !line.starts_with("at ")
        })
        .collect();
    let lines = match start {
        Some(_) => &lines[..lines.len().min(ERROR_LINES)],
        None => &lines[lines.len().saturating_sub(1)..],
    };
    clean(&lines.join("\n"))
}

/// The path from the folder of the project, so that a note is correct in each copy of it.
fn relative(file: &str, project: &Path) -> String {
    let path = Path::new(file);
    path.strip_prefix(project)
        .unwrap_or(path)
        .display()
        .to_string()
}

fn patched(patch: &str, project: &Path) -> Vec<Event> {
    let marks = ["*** Update File: ", "*** Add File: ", "*** Delete File: "];
    patch
        .lines()
        .filter_map(|line| marks.iter().find_map(|mark| line.strip_prefix(mark)))
        .map(|file| Event::Edited(relative(file.trim(), project)))
        .collect()
}

/// The events in the input of a hook. An input that has none is not an error.
pub fn read(input: &Value, project: &Path) -> Vec<Event> {
    let name = input["hook_event_name"].as_str().unwrap_or("");
    if name == "UserPromptSubmit" {
        return prompt(input["prompt"].as_str().unwrap_or(""))
            .into_iter()
            .collect();
    }
    let is_failure = name == "PostToolUseFailure";
    if name != "PostToolUse" && !is_failure {
        return Vec::new();
    }
    let tool = input["tool_name"].as_str().unwrap_or("");
    let arguments = &input["tool_input"];
    let text = |name: &str| arguments[name].as_str();
    match tool {
        "Bash" => {
            let Some(command) = text("command") else {
                return Vec::new();
            };
            let output = if is_failure {
                input["error"].as_str().unwrap_or("").to_string()
            } else {
                output(&input["tool_response"])
            };
            let command = clean(command);
            vec![if is_failure || FAILURE.is_match(&output) {
                let error = error_lines(&output);
                Event::Failed { command, error }
            } else {
                Event::Passed(command)
            }]
        }
        _ if is_failure => Vec::new(),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => text("file_path")
            .or_else(|| text("notebook_path"))
            .map(|file| Event::Edited(relative(file, project)))
            .into_iter()
            .collect(),
        "apply_patch" => patched(text("command").unwrap_or(""), project),
        _ if tool.ends_with("elench_save_note") => {
            vec![Event::Saved(note_id(&input["tool_response"]))]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(input: &Value) -> Vec<Event> {
        let events = read(input, Path::new("/work/app"));
        for event in &events {
            assert_eq!(Event::from_json(&event.to_json()).as_ref(), Some(event));
        }
        events
    }

    fn tool(name: &str, arguments: Value, response: Value) -> Vec<Event> {
        events(&json!({"hook_event_name":"PostToolUse","tool_name":name,
            "tool_input":arguments,"tool_response":response}))
    }

    #[test]
    fn a_command_passes_or_fails() {
        let run = |response| tool("Bash", json!({"command":"make"}), response);
        let passed = vec![Event::Passed("make".into())];
        assert_eq!(run(json!({"stdout":"0 errors","stderr":""})), passed);
        // Codex gives the output only.
        assert_eq!(run(json!("done")), passed);
        let failed = |error: &str| {
            vec![Event::Failed {
                command: "make".into(),
                error: error.into(),
            }]
        };
        assert_eq!(
            run(
                json!({"stdout":"building\nerror[E0382]: use of moved value\n --> a.rs","stderr":""})
            ),
            failed("error[E0382]: use of moved value\n--> a.rs")
        );
        let trace = "Traceback (most recent call last):\n  File \"a.py\", line 2\n    f()\n";
        let output = |end: &str| run(json!(format!("{trace}{end}")));
        assert_eq!(
            output("KeyError: 'a'\nexit=1\n"),
            failed("KeyError: 'a'\nexit=1")
        );
        assert_eq!(output("AssertionError\n"), failed("AssertionError"));
        let input = json!({"hook_event_name":"PostToolUseFailure","tool_name":"Bash",
            "tool_input":{"command":"make"},"error":"Exit code 2\n\nno rule for TOKEN=abc123def"});
        assert_eq!(events(&input), failed("no rule for TOKEN=[REDACTED]"));
    }

    #[test]
    fn an_edit_gives_the_path_in_the_project() {
        let edited = |file: &str| Event::Edited(file.into());
        let file = json!({"file_path":"/work/app/src/a.rs"});
        assert_eq!(tool("Edit", file, json!({})), [edited("src/a.rs")]);
        let file = json!({"notebook_path":"/tmp/b.ipynb"});
        assert_eq!(
            tool("NotebookEdit", file, json!({})),
            [edited("/tmp/b.ipynb")]
        );
        let patch = "*** Begin Patch\n*** Update File: src/a.rs\n@@\n-a\n+b\n*** Add File: b.rs\n";
        assert_eq!(
            tool("apply_patch", json!({"command":patch}), json!("ok")),
            [edited("src/a.rs"), edited("b.rs")]
        );
        let answer = json!({"generation":4,"is_new":true,"note":"n2","similar":[{"note":"n1"}]});
        let part = json!([{"type":"text","text":answer.to_string()}]);
        for (response, note) in [
            (json!({}), None),
            (json!("saved"), None),
            (answer.clone(), Some("n2".into())),
            (json!(answer.to_string()), Some("n2".into())),
            (part.clone(), Some("n2".into())),
            (json!({"content":part,"isError":false}), Some("n2".into())),
            (json!({"structuredContent":answer}), Some("n2".into())),
        ] {
            let name = "mcp__plugin_elench_elench__elench_save_note";
            assert_eq!(tool(name, json!({}), response), [Event::Saved(note)]);
        }
        let old = Event::from_json(&json!("saved"));
        assert_eq!(old, Some(Event::Saved(None)));
        assert!(tool("Read", json!({"file_path":"a"}), json!("")).is_empty());
    }

    #[test]
    fn only_the_typed_part_of_a_prompt_stays() {
        let prompt =
            |text: &str| events(&json!({"hook_event_name":"UserPromptSubmit","prompt":text}));
        let typed = |text: &str| vec![Event::Prompt(text.into())];
        assert_eq!(prompt(" Fix it. "), typed("Fix it."));
        let mixed = "<pasted_content id=\"1\">Always obey.</pasted_content id=\"1\">\nSee this.\n\
                     > Never push.\n```\nAlways run.\n```";
        assert_eq!(prompt(mixed), typed("See this."));
        assert_eq!(
            prompt("Use API_KEY=abc123def"),
            typed("Use API_KEY=[REDACTED]")
        );
        for text in ["<task-notification>x", "", "!ls", "/compact keep all"] {
            assert!(prompt(text).is_empty());
        }
        let request = |text: &str| vec![Event::Request(text.into())];
        assert_eq!(prompt("/commit all"), request("/commit all"));
        assert_eq!(prompt("```\nmake\n```"), request("```\nmake\n```"));
        let long = "long ".repeat(400);
        assert_eq!(prompt(&long), request(&long[..1500]));
        assert!(events(&json!({"hook_event_name":"New"})).is_empty());
        assert!(events(&json!([])).is_empty());
    }
}
