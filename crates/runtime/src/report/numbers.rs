//! The numbers of a conclusion that none of its sources has.

use std::collections::{BTreeMap, BTreeSet};

use elench_core::{EvidenceGraph, NodeId};

/// The numbers in the text of `id` that are in no text of its manifest, sorted as text.
/// Such a number can be correct: a sum, or a number that a source writes as a word.
pub(super) fn unsourced(graph: &EvidenceGraph, id: NodeId) -> Vec<String> {
    let text_of = |id: NodeId| graph.get(id).map_or("", |node| node.text.as_str());
    let sources: BTreeSet<String> = graph
        .manifest(id)
        .unwrap_or_default()
        .into_iter()
        .flat_map(|source| numbers(text_of(source)).into_keys())
        .collect();
    let mut found: Vec<String> = numbers(text_of(id))
        .into_iter()
        .filter(|(value, _)| !sources.contains(value))
        .map(|(_, written)| written)
        .collect();
    found.sort_unstable();
    found
}

/// Each number of `text`: the form to compare, and the form in the text. `1,200` is equal
/// to `1200`, and `05` is equal to `5`.
///
/// ponytail: a comma is always a thousands separator, so `1,5` is not equal to `1.5`.
/// Read the language of the text if this gives too many false reports.
fn numbers(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .flat_map(|line| {
            without_list_marker(line)
                .split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',')))
        })
        .map(|run| run.trim_matches(['.', ',']))
        .filter(|run| !run.is_empty())
        .map(|run| {
            let value = run.replace(',', "");
            (value.trim_start_matches('0').to_string(), run.to_string())
        })
        .collect()
}

/// `2. Book a hotel` has no number: the `2.` is its place in a list.
fn without_list_marker(line: &str) -> &str {
    let line = line.trim_start();
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() < line.len() && (rest.starts_with(". ") || rest.starts_with(") ")) {
        &rest[2..]
    } else {
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unsourced_in(conclusion: &str, sources: &[&str]) -> Vec<String> {
        let mut graph = EvidenceGraph::new();
        let ids: Vec<NodeId> = sources
            .iter()
            .map(|text| graph.insert_fact(*text, "user", 1, 1.0).unwrap())
            .collect();
        let id = graph.insert_derived(conclusion, 2, &ids).unwrap();
        unsourced(&graph, id)
    }

    #[test]
    fn a_number_that_no_source_has_is_found() {
        let sources = ["The server port is 8080.", "The limit is 20 users."];
        assert_eq!(
            unsourced_in("Open port 9999 for 20 users.", &sources),
            ["9999"]
        );
        assert!(unsourced_in("Open port 8080 for 20 users.", &sources).is_empty());
        assert!(unsourced_in("Open the port.", &sources).is_empty());
        // A part of a number is a different number.
        assert_eq!(unsourced_in("Open port 80.", &sources), ["80"]);
    }

    #[test]
    fn two_forms_of_one_number_are_equal() {
        let sources = ["The rent is 1,200 euros from 2026-05-01, at 0.5 percent."];
        let conclusion = "Pay 1200 euros on May 1, 2026, with 0.5 percent.";
        assert!(unsourced_in(conclusion, &sources).is_empty());
    }

    #[test]
    fn the_number_of_a_list_item_is_not_a_number_of_the_text() {
        let plan = "1. Book a train.\n  2) Book 3 rooms.\n10.5 euros are left.";
        assert_eq!(unsourced_in(plan, &["Book a trip."]), ["10.5", "3"]);
    }

    #[test]
    fn zero_is_a_number() {
        assert_eq!(unsourced_in("0 errors.", &["No errors."]), ["0"]);
        assert!(unsourced_in("0 errors.", &["Errors: 0"]).is_empty());
    }
}
