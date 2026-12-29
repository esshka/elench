//! Rules that make notes from the events of a session. They call no model. A wrong note
//! costs more than a missing one, so each rule gives nothing if there is a doubt.

use std::fmt::Write;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::event::Event;

const TITLE: usize = 160;
const ANSWER: usize = 600;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern is correct")
}

/// Words before an order that are not a part of it.
static OPENING: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)^(?:[-*•]\s+|\d+[.)]\s+|(?:please|ok|okay|also|and|but|so|no|yes|well|btw)\b[,:.]?\s+)+",
    )
});
/// A question, a doubt, or an order for this turn only.
static DOUBT: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)\?|\b(?:for now|this time|until|right now|maybe|perhaps|not sure|yet|today",
        r"|for this (?:task|change|pr|commit|branch|session))\b"
    ))
});
/// An order for all the subsequent work.
static LASTING: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)^(?:always|never)\s+\w+",
        r"|\b(?:from now on|going forward)\b",
        r"|^i (?:always |really |strongly )?prefer\b|^i (?:never|don't|do not) want\b",
        r"|^\w+ always (?:in|with|as|use)\b",
        r"|\b(?:must|should) (?:always|never)\b|^we (?:always|never)\s+\w+",
        r"|^in this (?:project|repo|repository|codebase),? (?:we|always|never|use|do not|don't)\b",
        r"|^(?:we )?(?:use|do not|don't)\b.*\bin this (?:project|repo|repository|codebase)\b",
        r"|^use (?:\S+ ){1,4}?(?:not|instead of|rather than) \S+"
    ))
});
/// Text that has the words of an order, but reports something or is about one place.
static REPORT: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)^never (?:mind|seen|saw|heard|had|got|was|been|worked)\b",
        r"|^always (?:the same|fails?|failed|gets?|got|has|had|is|was|returns?|shows?|crash\w*)\b",
        r"|^use .*\b(?:here|this|that|these|those|it)\b",
        r"|^i (?:don't|do not) want (?:to|it|this|that|you|these|those)\b",
        r"|^we (?:always|never) (?:g[eo]t|ha(?:d|ve)|see|saw|seen|was|were|need(?:ed)?)\b",
        r"|\bthe (?:first|second|third|last|other|same)\b",
        r"|\bprefer (?:it|this|that|(?:option|variant|plan) \w+|[a-e]|\d+)\b"
    ))
});
static DECISION: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)\b(?:we(?:'ve| have)? (?:decided|agreed) (?:to|on|that|against)",
        r"|(?:we(?:'re| are)|let'?s|we(?:'ll| will)) (?:go|going) with",
        r"|(?:we(?:'ll| will)|let'?s) use|let'?s (?:drop|switch to|move to)|we(?:'re| are) (?:switching|moving) to",
        r"|we (?:chose|picked|switched to|moved to)|decision:)\s+(\S.*)"
    ))
});
/// A choice from a list that the note does not have, for example `option A` or `the first one`.
static NO_SUBJECT: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)^(?:(?:option|variant|plan|approach|choice|number)\s+)?(?:[a-e]|\d+)(?:[^\w].*)?$",
        r"|^(?:it|that|this|them|these|those|you|your|yours|both|all",
        r"|the (?:first|second|third|last|other|same|recommended))\b|\bhere\b"
    ))
});
/// Someone else said it, or it is not yet true.
static NOT_DECIDED: LazyLock<Regex> = LazyLock::new(|| {
    regex(r#"(?i)["“]|\b(?:if|should|could|might|would|whether|said|says|suggests?|before|you)\b"#)
});

fn short(text: &str, limit: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text,
    }
}

fn sentences(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for line in text.lines() {
        let mut start = 0;
        for (i, c) in line.char_indices() {
            let end = i + c.len_utf8();
            let part = &line[start..end];
            // A point in `Math.round` or after `e.g.` does not end a sentence.
            if matches!(c, '.' | '!' | '?' | ';')
                && line[end..].starts_with(' ')
                && !part.ends_with("e.g.")
                && !part.ends_with("i.e.")
            {
                found.push(part.trim());
                start = end;
            }
        }
        found.push(line[start..].trim());
    }
    found
}

/// The kind of the note that a sentence of the person is, if it is one.
fn kind(sentence: &str) -> Option<&'static str> {
    let length = sentence.chars().count();
    if !(12..=300).contains(&length) || DOUBT.is_match(sentence) {
        return None;
    }
    if let Some(found) = DECISION.captures(sentence) {
        let before = &sentence[..found.get(0)?.start()];
        let is_decided = !NOT_DECIDED.is_match(before) && !NO_SUBJECT.is_match(&found[1]);
        return is_decided.then_some("decision");
    }
    (LASTING.is_match(sentence) && !REPORT.is_match(sentence)).then_some("preference")
}

fn note(kind: &str, title: &str, text: &str) -> Value {
    let title = short(title.trim_end_matches(['.', '!', ';']), TITLE);
    json!({ "kind": kind, "title": title, "text": text, "source": "auto" })
}

/// Programs that only look around, and words of the shell.
const QUIET: &[&str] = &[
    "", "cd", "ls", "cat", "echo", "printf", "pwd", "export", "source", "sleep", "set", "mkdir",
    "grep", "rg", "find", "test", "[", "diff", "sed", "awk", "head", "tail", "jq", "which", "wc",
    "true", "for", "do", "done", "if", "then", "fi",
];
const QUIET_GIT: &[&str] = &["status", "diff", "log", "show", "grep", "branch", "add"];

/// The parts of a command line that do work. Two lines with the same part are the same
/// command for a person, for example `cd a && make 2>&1 | tail` and `make`.
fn parts(command: &str) -> Vec<String> {
    if command.contains("<<") {
        return Vec::new();
    }
    let (mut parts, mut part, mut quote) = (Vec::new(), String::new(), None);
    let mut in_pipe = false;
    let mut characters = command.chars().peekable();
    while let Some(c) = characters.next() {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if quote.is_none() {
            let is_double = characters.peek() == Some(&c);
            if matches!(c, ';' | '\n') || (matches!(c, '&' | '|') && is_double) {
                if is_double {
                    characters.next();
                }
                parts.push(std::mem::take(&mut part));
                in_pipe = false;
                continue;
            }
            // Only the first program of a pipe is the subject.
            in_pipe |= c == '|';
        }
        if !in_pipe {
            part.push(c);
        }
    }
    parts.push(part);
    parts
        .iter()
        .map(|part| {
            let words = part.split_whitespace();
            let words =
                words.filter(|word| !matches!(*word, "2>&1" | "2>/dev/null" | ">/dev/null"));
            words.collect::<Vec<_>>()
        })
        .filter(|words| {
            let first = words.first().copied().unwrap_or("");
            let second = words.get(1).copied().unwrap_or("");
            let is_quiet_git = first == "git" && QUIET_GIT.contains(&second);
            !QUIET.contains(&first) && !is_quiet_git
        })
        .map(|words| words.join(" "))
        .collect()
}

/// A command that failed, then passed after a change of files.
fn fix(events: &[Event], passed: usize, answer: &str) -> Option<Value> {
    let Event::Passed(line) = &events[passed] else {
        return None;
    };
    let done = parts(line);
    let (failed, command, error) =
        events[..passed]
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, event)| {
                let (Event::Passed(line) | Event::Failed { command: line, .. }) = event else {
                    return None;
                };
                // The exit code of a line comes from its last part.
                let part = parts(line).pop().filter(|part| done.contains(part))?;
                match event {
                    Event::Failed { error, .. } => Some(Some((i, part, error))),
                    // It passed before this run too: there is no new repair.
                    _ => Some(None),
                }
            })??;
    let mut files: Vec<&str> = Vec::new();
    for event in &events[failed..passed] {
        if let Event::Edited(file) = event
            && !files.contains(&file.as_str())
        {
            files.push(file);
        }
    }
    if files.is_empty() {
        return None;
    }
    let first = error.lines().next().unwrap_or("");
    let mut text = format!(
        "Error:\n{error}\nFiles changed before it passed: {}.",
        files.join(", ")
    );
    if !answer.trim().is_empty() {
        let _ = write!(text, "\nThe agent said: {}", short(answer, ANSWER));
    }
    Some(note(
        "fix",
        &format!("`{}` failed: {first}", short(&command, TITLE / 2)),
        &text,
    ))
}

/// The notes of the events after the last `Done`. `answer` is the last text of the agent.
pub fn distill(events: &[Event], answer: &str) -> Vec<Value> {
    let start = events
        .iter()
        .rposition(|event| *event == Event::Done)
        .map_or(0, |i| i + 1);
    // The agent knows more than these rules: if it saved a note, they give none.
    if events[start..].contains(&Event::Saved) {
        return Vec::new();
    }
    let mut notes = Vec::new();
    for (i, event) in events.iter().enumerate().skip(start) {
        match event {
            Event::Prompt(text) => {
                for sentence in sentences(text) {
                    let sentence = OPENING.replace(sentence, "");
                    if let Some(kind) = kind(&sentence) {
                        notes.push(note(kind, &sentence, &sentence));
                    }
                }
            }
            Event::Passed(_) => notes.extend(fix(events, i, answer)),
            _ => {}
        }
    }
    notes
}

#[cfg(test)]
mod tests;
