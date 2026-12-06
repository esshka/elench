//! Reads the Jev answer for pairs of statements from the API cache of a store. It makes
//! no paid request. A pair that is not in the cache was not sent to Jev at ingest: the
//! retriever did not select the old statement as a candidate for the new one.
//!
//! ```bash
//! cargo run -p elench-runtime --example edge_probe -- pairs.json
//! ```
//!
//! `pairs.json` is a list of `{"store": "<file>.redb", "new": "...", "old": "..."}`.
//! The output has one JSON line for each pair.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use elench_runtime::{Cached, JevConfig, System1Oracle, TypeSafeJevClient};
use elench_store::Store;
use serde_json::{Value, json};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("give the path of the pairs file")?;
    let pairs: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path)?)?;

    let mut oracles = BTreeMap::new();
    for pair in pairs {
        let field = |name: &str| pair[name].as_str().unwrap_or_default().to_string();
        let (store, new, old) = (field("store"), field("new"), field("old"));
        if !oracles.contains_key(&store) {
            // The client gives the version for the cache key. A cache miss goes to this
            // address, where no server is, so it is an error and not a paid request.
            let mut config = JevConfig::new("no key");
            config.base_url = "http://127.0.0.1:9".into();
            config.max_retries = 0;
            // Many pairs are not in the cache. Do not wait for the rate limit of the API.
            config.requests_per_second = NonZeroU32::MAX;
            config.timeout = Duration::from_secs(2);
            let client = TypeSafeJevClient::new(config)?;
            let cached = Cached::new(client, Arc::new(Store::open(&store)?));
            oracles.insert(store.clone(), cached);
        }
        let answer = oracles[&store]
            .classify_edges(&new, std::slice::from_ref(&old))
            .await;
        let line = match answer {
            Ok(answers) => json!({ "asked": true, "answer": answers[0], "new": new, "old": old }),
            Err(_) => json!({ "asked": false, "new": new, "old": old }),
        };
        println!("{line}");
    }
    Ok(())
}
