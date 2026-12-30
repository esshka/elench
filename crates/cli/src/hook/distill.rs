//! Rules that make notes from the events of a session. They call no model. A wrong note
//! costs more than a missing one, so each rule gives nothing if there is a doubt.

use std::fmt::Write;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::event::Event;

const TITLE: usize = 160;
const ANSWER: usize = 600;
/// The most characters of the answers in a summary.
const RESULT: usize = 2000;
/// The most requests after the first one, and the most files, in a handoff. The agent cuts
/// the output of a hook at 10,000 characters.
const LAST: usize = 3;
const FILES: usize = 30;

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

/// A reply that continues the task before it, for example `yes`, `do it` or `A`.
fn is_reply(text: &str) -> bool {
    text.split_whitespace().count() < 3
}

/// The first event of each task. A prompt before the answer of the agent is a correction of
/// the task that runs.
fn tasks(events: &[Event]) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut is_running = false;
    for (i, event) in events.iter().enumerate() {
        let is_start = match event {
            Event::Prompt(text) => !is_reply(text),
            Event::Request(_) => true,
            Event::Answer(_) => {
                is_running = false;
                false
            }
            _ => false,
        };
        if is_start && !is_running {
            starts.push(i);
            is_running = true;
        }
    }
    starts
}

/// What the events of a task say.
#[derive(Default)]
struct Task<'a> {
    requests: Vec<&'a str>,
    answers: Vec<&'a str>,
    files: Vec<&'a str>,
    has_work: bool,
    /// The last command that does work, if it failed.
    failed: Option<String>,
}

impl<'a> Task<'a> {
    fn read(events: &'a [Event]) -> Self {
        let mut task = Self::default();
        for event in events {
            match event {
                Event::Prompt(text) | Event::Request(text)
                    if !is_reply(text) || task.requests.is_empty() =>
                {
                    task.requests.push(text);
                }
                Event::Edited(file) => {
                    task.has_work = true;
                    if !task.files.contains(&file.as_str()) {
                        task.files.push(file);
                    }
                }
                Event::Passed(line) | Event::Failed { command: line, .. } => {
                    if let Some(part) = parts(line).pop() {
                        task.has_work = true;
                        let is_failed = matches!(event, Event::Failed { .. });
                        task.failed = is_failed.then_some(part);
                    }
                }
                Event::Answer(text) if !text.trim().is_empty() => task.answers.push(text.trim()),
                _ => {}
            }
        }
        task
    }

    fn end(&self, files: &[&str]) -> String {
        let mut text = String::new();
        if !files.is_empty() {
            let _ = write!(text, "\nFiles changed: {}", files.join(", "));
            let more = self.files.len() - files.len();
            if more > 0 {
                let _ = write!(text, " and {more} more");
            }
            text.push('.');
        }
        if let Some(command) = &self.failed {
            let _ = write!(
                text,
                "\nNot verified: the last command, `{}`, failed.",
                short(command, TITLE)
            );
        }
        text
    }
}

/// The request, the results and the changed files of one task. `None` if the task did no
/// work: an answer to a question is not a change of the project.
fn summary(events: &[Event]) -> Option<Value> {
    let task = Task::read(events);
    let (requests, mut answers) = (&task.requests, task.answers.clone());
    if !task.has_work || answers.is_empty() {
        return None;
    }
    // The start and the end of a long task say the most.
    if answers.len() > 5 {
        answers.drain(1..answers.len() - 4);
    }
    // `Great. Always use pnpm. Now add the cart.` is about the cart.
    let mut first = sentences(requests.first()?);
    first.retain(|text| !text.is_empty());
    let title = first
        .iter()
        .find(|text| !is_reply(text) && kind(&OPENING.replace(text, "")).is_none())
        .or(first.first())?;
    let part = ANSWER / requests.len().min(3);
    let requests: Vec<String> = requests.iter().map(|text| short(text, part)).collect();
    let share = RESULT / answers.len();
    let results: Vec<String> = answers.iter().map(|text| short(text, share)).collect();
    let text = format!(
        "Request: {}\nResult: {}{}",
        requests.join("\nAlso: "),
        results.join("\nThen: "),
        task.end(&task.files)
    );
    Some(note("summary", title, &text))
}

/// The last task with work and all that came after it, for an agent that lost its context.
/// A task can be in progress, so an answer is not necessary.
pub fn handoff(events: &[Event]) -> Option<String> {
    let starts = tasks(events);
    let has_work = |start: &&usize| Task::read(&events[**start..]).has_work;
    let start = *starts.iter().rev().find(has_work).or(starts.last())?;
    let task = Task::read(&events[start..]);
    // The first request has the goal, and the last ones have the corrections.
    let (first, rest) = task.requests.split_first()?;
    let rest = &rest[rest.len().saturating_sub(LAST)..];
    let mut text = format!("Request: {}", short(first, ANSWER));
    for request in rest {
        let _ = write!(text, "\nAlso: {}", short(request, ANSWER));
    }
    if let Some(answer) = task.answers.last() {
        let _ = write!(text, "\nThe last answer: {}", short(answer, ANSWER));
    }
    // The newest files say where the work stopped.
    let files = &task.files[task.files.len().saturating_sub(FILES)..];
    text += &task.end(files);
    let is_open = events.iter().rev().find_map(|event| match event {
        Event::Prompt(_) | Event::Request(_) => Some(true),
        Event::Answer(_) => Some(false),
        _ => None,
    });
    if is_open == Some(true) {
        text += "\nThe agent did not complete the last turn.";
    }
    Some(text)
}

/// The wishes of the person and the repairs in some events of one session.
fn rules(events: &[Event], start: usize) -> Vec<Value> {
    // The agent knows more than these rules: if it saved a note, they give none.
    if events[start..]
        .iter()
        .any(|event| matches!(event, Event::Saved(_)))
    {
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
            Event::Passed(_) => {
                let answer = events[i..].iter().find_map(|event| match event {
                    Event::Answer(text) => Some(text.as_str()),
                    _ => None,
                });
                notes.extend(fix(events, i, answer.unwrap_or("")));
            }
            _ => {}
        }
    }
    notes
}

/// The place after the last `Done`.
fn turn(events: &[Event]) -> usize {
    let done = events.iter().rposition(|event| *event == Event::Done);
    done.map_or(0, |i| i + 1)
}

/// The IDs of the notes that the agent saved itself after the last `Done`.
pub fn saved(events: &[Event]) -> Vec<&str> {
    let ids = events[turn(events)..]
        .iter()
        .filter_map(|event| match event {
            Event::Saved(note) => note.as_deref(),
            _ => None,
        });
    ids.collect()
}

/// The notes of the events after the last `Done`. A summary has all events of its task.
pub fn distill(events: &[Event]) -> Vec<Value> {
    let start = turn(events);
    let mut notes = rules(events, start);
    let starts = tasks(events);
    let ends = starts.iter().skip(1).copied().chain([events.len()]);
    let changed = starts
        .iter()
        .copied()
        .zip(ends)
        .filter(|&(_, end)| end > start);
    notes.extend(changed.filter_map(|(first, end)| summary(&events[first..end])));
    notes
}

#[cfg(test)]
mod tests;
