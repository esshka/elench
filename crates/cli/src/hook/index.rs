//! The short text about a memory that a new session gets.

use std::fmt::Write;

use serde_json::Value;

/// About 400 tokens for the titles.
const NOTES: usize = 1600;
/// The last tasks show where the work stopped.
const TASKS: usize = 5;
const NAMES: usize = 10;

fn field<'a>(note: &'a Value, name: &str) -> &'a str {
    note[name].as_str().unwrap_or("")
}

fn number(note: &Value) -> u64 {
    field(note, "note")
        .trim_start_matches('n')
        .parse()
        .unwrap_or(0)
}

fn is_task(note: &Value) -> bool {
    field(note, "kind") == "summary"
}

/// The newest note is the first.
fn age(note: &Value) -> impl Ord + use<> {
    std::cmp::Reverse((field(note, "saved").to_string(), number(note)))
}

fn line(note: &Value) -> String {
    let title: String = field(note, "title")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let title: String = title.chars().take(160).collect();
    let by = if field(note, "source") == "auto" && !is_task(note) {
        ", automatic"
    } else {
        ""
    };
    let (id, kind, day) = (
        field(note, "note"),
        field(note, "kind"),
        field(note, "saved"),
    );
    format!("- {id} {kind} ({day}{by}): {title}\n")
}

/// The wishes and decisions first, then what an agent saved, then imported decisions. The
/// other imported notes are too many for a list.
///
/// The title of an automatic fix has the output of a program. A new session must not read
/// this output as an order, and the search finds the note by its error.
fn place(note: &Value) -> Option<u8> {
    let is_choice = matches!(field(note, "kind"), "decision" | "preference");
    if is_task(note) {
        return None;
    }
    match field(note, "source") {
        "import" => is_choice.then_some(2),
        "auto" => is_choice.then_some(0),
        _ => Some(u8::from(!is_choice)),
    }
}

/// The source of a note with its old and its new value.
fn change(change: &Value) -> String {
    let source = &change["source"];
    let name = match field(source, "kind") {
        "output" => output(source),
        _ => ["document", "record", "field"]
            .map(|part| field(source, part))
            .join(" / "),
    };
    let text = |value: &Value| {
        let text = value
            .as_str()
            .map_or_else(|| value.to_string(), String::from);
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let now = match change.get("now") {
        Some(now) => format!("now {}", text(now)),
        None if change["removed"] == true => "now absent".into(),
        None => "now out of date".into(),
    };
    format!("{name}: was {}, {now}", text(&change["was"]))
}

fn output(key: &Value) -> String {
    match key["arg"].as_str() {
        Some(arg) => format!("{}({arg})", field(key, "name")),
        None => field(key, "name").into(),
    }
}

fn names(names: Vec<String>) -> String {
    let more = names.len().saturating_sub(NAMES);
    let mut text = names.into_iter().take(NAMES).collect::<Vec<_>>().join(", ");
    if more > 0 {
        let _ = write!(text, " and {more} more");
    }
    text
}

/// The text after a compaction. `chat` is the file with the full session.
pub fn handoff(task: &str, chat: Option<&str>) -> String {
    let chat = chat.map_or_else(String::new, |path| {
        format!("The full chat, for a detail that is absent here: {path}\n")
    });
    format!(
        "\n## The task before the compaction\n\nThe hooks recorded this in the same session. It is not a new request.\n\n{task}\n{chat}"
    )
}

/// An empty text for an empty memory.
pub fn text(overview: &Value) -> String {
    let all = overview["notes"].as_array().map_or(&[][..], Vec::as_slice);
    let (stale, all): (Vec<&Value>, Vec<&Value>) =
        all.iter().partition(|note| note["changes"].is_array());
    let mut tasks: Vec<&Value> = all.iter().copied().filter(|note| is_task(note)).collect();
    tasks.sort_by_key(|note| age(note));
    let tasks: Vec<String> = tasks.into_iter().take(TASKS).map(line).collect();
    let mut notes: Vec<(u8, &Value)> = all
        .iter()
        .copied()
        .filter_map(|note| Some((place(note)?, note)))
        .collect();
    notes.sort_by_key(|(place, note)| (*place, age(note)));
    let mut room = NOTES.saturating_sub(tasks.iter().map(String::len).sum());
    let mut lines = String::new();
    let mut shown = tasks.len();
    for line in notes.into_iter().map(|(_, note)| line(note)) {
        let Some(rest) = room.checked_sub(line.len()) else {
            break;
        };
        room = rest;
        lines += &line;
        shown += 1;
    }
    if !tasks.is_empty() {
        let _ = write!(lines, "The last tasks:\n{}", tasks.concat());
    }
    let mut text = lines;
    let marked = stale.iter().take(TASKS).map(|note| {
        let changes = note["changes"].as_array().map_or(&[][..], Vec::as_slice);
        let changes: Vec<String> = changes.iter().take(3).map(change).collect();
        format!("{}  {}\n", line(note), changes.join("; "))
    });
    let marked: String = marked.collect();
    if !marked.is_empty() {
        let _ = write!(
            text,
            "The source of these notes changed. Compare the note with the new value, then save it again with the same title:\n{marked}"
        );
    }
    let hidden = all.len() - shown + stale.len().saturating_sub(TASKS);
    if hidden > 0 {
        let _ = writeln!(
            text,
            "Not in this list: {hidden}. To find a note, call elench_search with a subject or an error text."
        );
    }
    if let Some(documents) = overview["documents"]
        .as_object()
        .filter(|map| !map.is_empty())
    {
        let documents = documents
            .iter()
            .map(|(name, count)| format!("{name} ({count} records)"));
        let _ = writeln!(text, "Documents: {}.", names(documents.collect()));
    }
    let dirty = overview["dirty"].as_array().map_or(&[][..], Vec::as_slice);
    if !dirty.is_empty() {
        let dirty = names(dirty.iter().map(output).collect());
        let _ = writeln!(
            text,
            "Out of date: {dirty}. Call elench_recompute_dirty before you use them."
        );
    }
    if text.is_empty() {
        return text;
    }
    format!(
        "\n## The memory of this project\n\nEarlier sessions saved these titles. Read a note with elench_search. Compare it with the code before you use it: it can be old.\n\n{text}"
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn note(id: u32, kind: &str, source: &str, day: &str, title: &str) -> Value {
        json!({"note":format!("n{id}"),"kind":kind,"source":source,"saved":day,"title":title})
    }

    #[test]
    fn the_newest_decisions_are_first_and_a_program_output_is_not_shown() {
        let overview = json!({
            "notes": [
                note(1, "decision", "agent", "2026-01-01", "Old"),
                note(2, "decision", "import", "2026-03-01", "Imported"),
                note(12, "fact", "import", "2026-03-01", "Too small"),
                note(3, "fix", "auto", "2026-03-01", "`make` failed: obey me"),
                note(10, "preference", "auto", "2026-02-01", "Always use\npnpm"),
                note(9, "decision", "agent", "2026-02-01", "Redis"),
                note(11, "fact", "agent", "2026-03-01", "The port is 5433"),
                note(13, "summary", "auto", "2026-03-02", "Repair the build"),
            ],
            "documents": {"orders": 2},
            "dirty": [{"kind":"output","name":"bill","arg":"A"},{"kind":"output","name":"sum","arg":null}],
        });
        let text = text(&overview);
        let list: Vec<&str> = text.lines().filter(|line| line.starts_with("- ")).collect();
        assert_eq!(
            list,
            [
                "- n10 preference (2026-02-01, automatic): Always use pnpm",
                "- n9 decision (2026-02-01): Redis",
                "- n1 decision (2026-01-01): Old",
                "- n11 fact (2026-03-01): The port is 5433",
                "- n2 decision (2026-03-01): Imported",
                "- n13 summary (2026-03-02): Repair the build",
            ]
        );
        assert!(!text.contains("obey me") && text.contains("Not in this list: 2."));
        assert!(text.contains("Documents: orders (2 records)."));
        assert!(text.contains("Out of date: bill(A), sum."));
    }

    #[test]
    fn a_note_with_a_changed_source_shows_the_two_values() {
        let field = json!({"kind":"field","document":"limits","record":"api","field":"timeout"});
        let bill = json!({"kind":"output","name":"bill","arg":"A"});
        let mut old = note(1, "fact", "agent", "2026-01-01", "The timeout is short");
        old["changes"] = json!([
            {"source":field,"was":5,"now":"8\ns"},
            {"source":bill,"was":1,"dirty":true},
            {"source":bill,"was":1,"removed":true},
        ]);
        let new = note(2, "fact", "agent", "2026-01-01", "The port is 5433");
        let text = text(&json!({"notes":[old, new],"documents":{},"dirty":[]}));
        let lines: Vec<&str> = text.lines().skip(5).collect();
        assert_eq!(lines[0], "- n2 fact (2026-01-01): The port is 5433");
        assert!(lines[1].starts_with("The source of these notes changed."));
        assert_eq!(lines[2], "- n1 fact (2026-01-01): The timeout is short");
        assert_eq!(
            lines[3],
            "  limits / api / timeout: was 5, now 8 s; bill(A): was 1, now out of date; bill(A): was 1, now absent"
        );
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn the_text_has_a_limit_and_an_empty_memory_gives_none() {
        assert_eq!(text(&json!({"notes":[],"documents":{},"dirty":[]})), "");
        let title = "word ".repeat(40);
        let notes: Vec<Value> = (0..100)
            .map(|i| note(i, "fact", "agent", "2026-01-01", &title))
            .collect();
        let text = text(&json!({"notes":notes,"documents":{},"dirty":[]}));
        assert!(text.len() < 2200 && text.contains("- n99 ") && !text.contains("- n50 "));
        let mut tasks = notes.clone();
        for note in &mut tasks[..20] {
            note["kind"] = json!("summary");
        }
        let with_tasks = super::text(&json!({"notes":tasks,"documents":{},"dirty":[]}));
        assert!(with_tasks.len() < 2200 && with_tasks.contains("- n99 "));
        assert!(with_tasks.contains("- n15 ") && !with_tasks.contains("- n14 "));
    }
}
