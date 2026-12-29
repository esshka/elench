//! Removes keys and passwords from a text before a store keeps it. A store keeps old
//! generations, so a secret that is saved one time stays in the file.

use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::Value;

const HIDDEN: &str = "[REDACTED]";

static PRIVATE_KEY: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z)")
});
static URL: LazyLock<Regex> = LazyLock::new(|| regex(r"(://[^\s/:@]*:)([^\s/@]+)@"));
/// Keys that start with the mark of their service, and JSON web tokens.
static KNOWN: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"\b(?:(?:sk-|[sr]k_(?:live|test)_|gh[oprsu]_|github_pat_|glpat-|xox[a-z]-|xapp-|AIza",
        r"|npm_|pypi-|hf_|gsk_|xai-|dop_v1_|shp[a-z]{2}_|whsec_|SG\.)[\w.-]{15,}\w",
        r"|(?:AKIA|ASIA)[A-Z0-9]{16}\b|eyJ[\w-]{10,}\.[\w-]{10,}\.[\w-]+)"
    ))
});
static HEADER: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)\b(bearer|basic)(\s+)([\w.=+/~-]{16,})"));
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)([\w.-]*(?:password|passwd|passphrase|secret|token|(?:api|access|private|secret)[ _-]?key))",
        r#"(["']?\s*[:=]\s*|\s+)("[^"\n]*"|'[^'\n]*'|[^\s"',;`(){}\[\]]+)(\(?)"#
    ))
});
/// A field with this name has no other use. `token` alone is not here: it can be a coin.
static FIELD: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)(?:password|passwd|passphrase|secret|(?:api|access|private|secret)[ _-]?key",
        r"|(?:access|auth|bearer|refresh)[ _-]?token)$"
    ))
});

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern is correct")
}

fn has_digit(text: &str) -> bool {
    text.bytes().any(|byte| byte.is_ascii_digit())
}

/// A name for a value that is somewhere else, for example `$TOKEN` or `<your key>`.
fn is_placeholder(value: &str) -> bool {
    value.is_empty() || value.starts_with(['$', '<', '{', '[', '%', '*'])
}

/// `token: the next word` and `token = args.token` are not secrets.
fn is_secret(name: &str, separator: &str, value: &str) -> bool {
    let is_flag = name.starts_with("--");
    if value.len() < 6 || is_placeholder(value) || (separator.trim().is_empty() && !is_flag) {
        return false;
    }
    if name.to_lowercase().ends_with("token") && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    let is_variable = separator == "=" && !name.bytes().any(|byte| byte.is_ascii_lowercase());
    let is_word = |c: char| c.is_alphabetic() || matches!(c, '_' | '.' | ':' | '-' | '/' | '*');
    is_variable || has_digit(value) || !value.chars().all(is_word)
}

/// The text without its secrets, and how many there were.
#[must_use]
pub fn redact(text: &str) -> (String, usize) {
    let mut count = 0;
    let mut text = text.to_string();
    let mut replace = |pattern: &Regex, new: &dyn Fn(&Captures<'_>) -> Option<String>| {
        let changed = pattern.replace_all(&text, |found: &Captures<'_>| {
            let new = new(found);
            count += usize::from(new.is_some());
            new.unwrap_or_else(|| found[0].into())
        });
        text = changed.into_owned();
    };
    replace(&PRIVATE_KEY, &|_| Some(HIDDEN.into()));
    replace(&URL, &|found| {
        (!is_placeholder(&found[2])).then(|| format!("{}{HIDDEN}@", &found[1]))
    });
    replace(&KNOWN, &|found| has_digit(&found[0]).then(|| HIDDEN.into()));
    replace(&HEADER, &|found| {
        has_digit(&found[3]).then(|| format!("{}{}{HIDDEN}", &found[1], &found[2]))
    });
    replace(&NAMED, &|found| {
        let value = found[3].trim_matches(['"', '\'']);
        let is_call = !found[4].is_empty();
        (!is_call && is_secret(&found[1], &found[2], value)).then(|| {
            let quote = found[3].chars().next().filter(|c| matches!(c, '"' | '\''));
            let quote = quote.map_or_else(String::new, String::from);
            format!("{}{}{quote}{HIDDEN}{quote}", &found[1], &found[2])
        })
    });
    (text, count)
}

/// Removes the secrets from each text of a JSON value, and gives their number.
pub fn redact_json(value: &mut Value) -> usize {
    match value {
        Value::String(text) => {
            let (clean, count) = redact(text);
            *text = clean;
            count
        }
        Value::Array(items) => items.iter_mut().map(redact_json).sum(),
        Value::Object(fields) => fields
            .iter_mut()
            // A record keeps its identity.
            .filter(|(name, _)| *name != "id")
            .map(|(name, value)| match value {
                Value::String(text) if FIELD.is_match(name) => {
                    if text == HIDDEN || is_placeholder(text) {
                        return 0;
                    }
                    *text = HIDDEN.into();
                    1
                }
                value => redact_json(value),
            })
            .sum(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn secrets_are_removed_and_the_text_around_them_stays() {
        // The parts are joined here, so that no scanner takes this file for a leak.
        let key = |mark: &str| format!("{mark}{}", "a1B2c3D4e5F6g7H8i9J0");
        for (text, clean) in [
            (format!("use {} now", key("sk-")), "use [REDACTED] now"),
            (format!("({})", key("ghp_")), "([REDACTED])"),
            (format!("{}.", key("github_pat_")), "[REDACTED]."),
            (
                format!("AWS {}", "AKIA".to_string() + "ABCDEFGH12345678"),
                "AWS [REDACTED]",
            ),
            (
                "Authorization: Bearer abcdef0123456789xyz".into(),
                "Authorization: Bearer [REDACTED]",
            ),
            (
                "postgres://app:hunter2@db:5432/x".into(),
                "postgres://app:[REDACTED]@db:5432/x",
            ),
            (
                "DB_PASSWORD=letmein cargo run".into(),
                "DB_PASSWORD=[REDACTED] cargo run",
            ),
            (
                r#"{"password": "hunter2"}"#.into(),
                r#"{"password": "[REDACTED]"}"#,
            ),
            (
                "login --password hunter22 --user bob".into(),
                "login --password [REDACTED] --user bob",
            ),
            ("the api key: 8f3a99c1d2".into(), "the api key: [REDACTED]"),
            (
                "client_secret = 's3cr3t-value'".into(),
                "client_secret = '[REDACTED]'",
            ),
            (
                "a\n-----BEGIN RSA PRIVATE KEY-----\nabc\n-----END RSA PRIVATE KEY-----\nb".into(),
                "a\n[REDACTED]\nb",
            ),
            ("-----BEGIN PRIVATE KEY-----\ncut".into(), "[REDACTED]"),
        ] {
            assert_eq!(redact(&text), (clean.to_string(), 1), "{text}");
            assert_eq!(redact(clean), (clean.to_string(), 0), "a second pass");
        }
    }

    #[test]
    fn usual_text_stays_as_it_is() {
        for text in [
            "The token budget is 4000 and max_tokens=4096.",
            "token: 4096",
            "token = args.token",
            "let token = next_token(input);",
            "The password: ask the owner.",
            "API_TOKEN=$TOKEN",
            "Set LLM_API_KEY=<your key>",
            "secret handling is in src/redact.rs",
            "basic responsibilities of the team",
            "sk-learn-pipeline-with-many-steps",
            "commit 19e1f0f8a7b6c5d4e3f2a1b0c9d8e7f6a5b4c3d2",
            "http://localhost:4766/a@b",
            "The job has `id-token: write`, **token: read** and no more.",
            "primary_key=order_id2",
            "use the coin at So11111111111111111111111111111111111111112",
        ] {
            assert_eq!(redact(text), (text.to_string(), 0));
        }
    }

    #[test]
    fn a_record_loses_the_value_of_a_password_field() {
        let mut records = json!([{
            "id": "password=hunter22", "password": "abc", "token": "USDC", "price": 100,
            "nested": {"api_key": "k", "note": "PASSWORD=abcdef"}, "secret": "$VAULT", "apiKey": 5
        }]);
        assert_eq!(redact_json(&mut records), 3);
        let clean = json!([{
            "id": "password=hunter22", "password": HIDDEN, "token": "USDC", "price": 100,
            "nested": {"api_key": HIDDEN, "note": "PASSWORD=[REDACTED]"}, "secret": "$VAULT", "apiKey": 5
        }]);
        assert_eq!(records, clean);
        assert_eq!(redact_json(&mut records), 0);
    }
}
