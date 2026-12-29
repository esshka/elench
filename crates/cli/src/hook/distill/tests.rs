use super::*;

fn prompt(text: &str) -> Vec<(String, String)> {
    distill(&[Event::Prompt(text.into())], "")
        .iter()
        .map(|note| {
            (
                note["kind"].as_str().unwrap().into(),
                note["title"].as_str().unwrap().into(),
            )
        })
        .collect()
}

fn passed(command: &str) -> Event {
    Event::Passed(command.into())
}

fn failed(command: &str) -> Event {
    Event::Failed {
        command: command.into(),
        error: "error: no\nhelp: yes".into(),
    }
}

fn edited(file: &str) -> Event {
    Event::Edited(file.into())
}

#[test]
fn a_lasting_order_is_a_preference() {
    for (text, title) in [
        ("Always use pnpm.", "Always use pnpm"),
        (
            "No, please never push to main without a review!",
            "never push to main without a review",
        ),
        (
            "Fix the tests. From now on, keep the names short.",
            "From now on, keep the names short",
        ),
        ("i prefer small commits", "i prefer small commits"),
        ("Use pnpm, not npm.", "Use pnpm, not npm"),
        (
            "use Math.round() instead of Math.floor",
            "use Math.round() instead of Math.floor",
        ),
        (
            "I don't want prisma here, it is slow",
            "I don't want prisma here, it is slow",
        ),
        (
            "commits always in conventional commits",
            "commits always in conventional commits",
        ),
        (
            "- We never edit generated files",
            "We never edit generated files",
        ),
        (
            "don't add comments to tests in this repo",
            "don't add comments to tests in this repo",
        ),
    ] {
        assert_eq!(
            prompt(text),
            [("preference".into(), title.into())],
            "{text}"
        );
    }
}

#[test]
fn a_decision_of_the_person_is_kept() {
    for (text, title) in [
        ("lets drop redis", "lets drop redis"),
        (
            "We decided to keep Redis for sessions.",
            "We decided to keep Redis for sessions",
        ),
        (
            "Ok, let's go with Postgres for jobs",
            "let's go with Postgres for jobs",
        ),
        (
            "It was slow; we're switching to SQLite.",
            "we're switching to SQLite",
        ),
    ] {
        assert_eq!(prompt(text), [("decision".into(), title.into())], "{text}");
    }
}

#[test]
fn a_question_a_doubt_or_a_single_task_gives_no_note() {
    for text in [
        "Should we always use pnpm?",
        "The tests never finish.",
        "Never mind, continue.",
        "I prefer the second one, it is short.",
        "i prefer option B because it is short",
        "We always get this error on Linux.",
        "Use the first file, not the second.",
        "I don't want to wait for the build.",
        "lets drop this test",
        "always the same error after the build",
        "Do not commit yet.",
        "Don't change the API.",
        "For now, never call the network.",
        "Use a map instead of this list.",
        "lets go with option A",
        "let's go with A, it is simple",
        "let's go with 2",
        "we will use that one then",
        "If it is slow, we will use Redis.",
        "The blog says we decided to use Kafka.",
        "Do you think we decided to keep Redis?",
        "Maybe we will use Redis for the queue.",
        "Add a test for the parser and run it.",
    ] {
        assert!(prompt(text).is_empty(), "{text}: {:?}", prompt(text));
    }
}

#[test]
fn a_repair_names_the_error_and_the_files() {
    let events = [
        failed("cd /work && cargo test -p a 2>&1 | tail -5"),
        passed("rg moved src"),
        edited("src/a.rs"),
        edited("src/b.rs"),
        edited("src/a.rs"),
        passed("cargo fmt && cargo test -p a"),
        passed("cargo test -p a"),
    ];
    let notes = distill(&events, "I cloned  the value.");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["kind"], "fix");
    assert_eq!(notes[0]["title"], "`cargo test -p a` failed: error: no");
    assert_eq!(
        notes[0]["text"],
        "Error:\nerror: no\nhelp: yes\nFiles changed before it passed: src/a.rs, src/b.rs.\n\
         The agent said: I cloned the value."
    );
}

#[test]
fn a_command_that_no_edit_repaired_gives_no_note() {
    for events in [
        vec![failed("make"), passed("make")],
        vec![failed("make a"), edited("a"), passed("make b")],
        vec![failed("grep x y"), edited("a"), passed("grep x y")],
        vec![edited("a"), failed("make"), passed("make")],
        vec![failed("make"), edited("a"), failed("make")],
        vec![
            failed("sh <<E\nmake\nE"),
            edited("a"),
            passed("sh <<E\nmake\nE"),
        ],
    ] {
        assert!(distill(&events, "").is_empty(), "{events:?}");
    }
}

#[test]
fn only_the_events_after_the_last_turn_make_notes() {
    let mut events = vec![
        Event::Prompt("Always use pnpm.".into()),
        failed("make"),
        Event::Done,
    ];
    assert!(distill(&events, "").is_empty());
    // The error is from the last turn, and the repair is from this one.
    events.extend([edited("a"), passed("make")]);
    assert_eq!(distill(&events, "").len(), 1);
    events.push(Event::Saved);
    assert!(distill(&events, "").is_empty());
}

#[test]
fn a_quote_hides_the_signs_of_the_shell() {
    assert_eq!(
        parts("git commit -m 'a; b && c' | cat"),
        ["git commit -m 'a; b && c'"]
    );
    assert_eq!(parts("cd a; X=1 make  all || echo no"), ["X=1 make all"]);
    assert_eq!(parts("git status && git push"), ["git push"]);
}
