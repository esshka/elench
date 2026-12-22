//! The configuration of the server, from the command line and the environment. A flag
//! has precedence over its variable. A variable with no text is the same as no variable.

use std::path::PathBuf;

use elench_runtime::{EmbedConfig, EngineConfig, JevConfig, LlmConfig};
use thiserror::Error;

pub const USAGE: &str = "\
Usage: elench-mcp [--store <path>] [--cache <path>] [--local | --mock]

An MCP server for the Elench memory engine. It reads JSON-RPC messages from stdin and
writes the answers to stdout.

  --store <path>   The store file. Variable: ELENCH_STORE. Default: elench.redb
  --cache <path>   A file for the answers of the model calls, apart from the store.
                   Variable: ELENCH_CACHE
  --strict         Use a separate strict store with --local.
  --local          Local documents and calculations. No API keys or models.
                   Variable: ELENCH_MODE=local. Default store: elench-local.redb
  --mock           Mock oracles that make no network call, for a test with no API key.
                   Variable: ELENCH_MODE=mock

In HTTP mode, these variables set the two model clients:
  TYPESAFE_API_KEY        The key for Jev (System 1). Necessary if ELENCH_S1_MODEL has
                          no value.
  ELENCH_JEV_MODEL        Default: jev-1.16.0. The server refuses an alias: jev-latest.
  ELENCH_JEV_BASE_URL     Default: https://api.typesafe.ai
  LLM_API_KEY             Necessary. The key for System 2. If it has no value, the
                          server uses OPEN_ROUTER_API_KEY, then OPENAI_API_KEY.
  ELENCH_LLM_MODEL        Necessary. A pinned model id.
  ELENCH_LLM_BASE_URL     Default: https://api.openai.com/v1
  ELENCH_LLM_EXTRA_BODY   A JSON object that goes into each System 2 request.

System 1 with no Jev key, on a server with the OpenAI chat completions API:
  ELENCH_S1_MODEL         A pinned model id. With a value, the server does not use Jev.
  ELENCH_S1_MODE          `jev` or `openai`. Default: `openai` if ELENCH_S1_MODEL has a
                          value, and `jev` if not.
  ELENCH_S1_API_KEY       Default: the key for System 2.
  ELENCH_S1_BASE_URL      Default: the value of ELENCH_LLM_BASE_URL.
  ELENCH_S1_EXTRA_BODY    A JSON object that goes into each System 1 request.

Retrieval with BM25 and embeddings, on a server with the OpenAI embeddings API:
  ELENCH_EMBED_MODEL        A pinned model id. Default: BM25 only. With --mock, each
                            vector is zero, so the order is that of BM25.
  ELENCH_EMBED_API_KEY      Default: the key for System 2.
  ELENCH_EMBED_BASE_URL     Default: the value of ELENCH_LLM_BASE_URL.
  ELENCH_EMBED_DIMENSIONS   The length of each vector. Default: the length that the model gives.
  ELENCH_EMBED_MIN_COSINE   -1 to 1. Default: 0.25. The lowest cosine similarity of a candidate.
  ELENCH_EMBED_RRF_K        0 or more. Default: 60. The score of a node is 1 / (this + its rank).

Thresholds of the engine (default: the value of the engine):
  ELENCH_EARLY_CUTOFF_THRESHOLD   0 to 1
  ELENCH_UCB_BETA                 0 or more
  ELENCH_CONTEXT_TOP_K            a count
  ELENCH_INGEST_TOP_K             a count
  ELENCH_RECENCY_HALF_LIFE        seconds, more than 0";

const LLM_KEYS: [&str; 3] = ["LLM_API_KEY", "OPEN_ROUTER_API_KEY", "OPENAI_API_KEY"];

pub struct Config {
    pub store: PathBuf,
    pub cache: Option<PathBuf>,
    pub oracles: Oracles,
    pub retrieval: Retrieval,
    pub engine: EngineConfig,
}

pub enum Retrieval {
    Bm25,
    /// BM25 and the embeddings of a server. `None` is the default of the retriever.
    Hybrid {
        embed: EmbedConfig,
        min_cosine: Option<f64>,
        rrf_k: Option<f64>,
    },
    /// BM25 and the mock embedder, which makes no network call.
    MockHybrid,
}

#[allow(
    clippy::large_enum_variant,
    reason = "a process has one value of this type"
)]
pub enum Oracles {
    Local,
    StrictLocal,
    Mock,
    Http { system1: System1, llm: LlmConfig },
}

pub enum System1 {
    Jev(JevConfig),
    /// A server with the `OpenAI` chat completions API.
    OpenAi(LlmConfig),
}

#[derive(Debug, Error, PartialEq)]
pub enum ConfigError {
    /// The caller asked for the usage text.
    #[error("{USAGE}")]
    Help,
    #[error("`{0}` is not an argument of elench-mcp. See --help.")]
    UnknownArgument(String),
    #[error("{0} must have a value")]
    NoValue(String),
    #[error("{0} is necessary. Set the variable, or start the server with --mock.")]
    Missing(&'static str),
    #[error("{name} is `{value}`: it must be {permitted}")]
    Invalid {
        name: &'static str,
        value: String,
        permitted: &'static str,
    },
}

/// `arguments` are the arguments after the program name. `variable` gives the value of
/// an environment variable.
pub fn parse(
    arguments: impl IntoIterator<Item = String>,
    variable: impl Fn(&str) -> Option<String>,
) -> Result<Config, ConfigError> {
    let variable = |name: &str| variable(name).filter(|value| !value.is_empty());
    let mut store = variable("ELENCH_STORE");
    let mut cache = None;
    let mode = variable("ELENCH_MODE");
    if let Some(value) = mode.as_deref()
        && !matches!(value, "http" | "mock" | "local")
    {
        return Err(invalid("ELENCH_MODE", value, "`local`, `mock` or `http`"));
    }
    let mut mock = false;
    let mut local = false;
    let mut strict = false;
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--store" | "--cache" => {
                let dst = if argument == "--store" {
                    &mut store
                } else {
                    &mut cache
                };
                *dst = Some(
                    arguments
                        .next()
                        .filter(|s| !s.is_empty() && !s.starts_with("--"))
                        .ok_or(ConfigError::NoValue(argument))?,
                );
            }
            "--mock" => mock = true,
            "--local" => local = true,
            "--strict" => strict = true,
            "--help" | "-h" => return Err(ConfigError::Help),
            _ => return Err(ConfigError::UnknownArgument(argument)),
        }
    }

    if local && mock {
        return Err(invalid("mode", "--local --mock", "only one mode"));
    }
    if !local && !mock {
        local = mode.as_deref() == Some("local");
        mock = mode.as_deref() == Some("mock");
    }
    if strict && !local {
        return Err(invalid("option", "--strict", "only in local mode"));
    }
    if local {
        if cache.is_some() {
            return Err(invalid("option", "--cache", "omitted in local mode"));
        }
        return Ok(Config {
            store: store.unwrap_or_else(|| "elench-local.redb".into()).into(),
            cache: None,
            oracles: if strict {
                Oracles::StrictLocal
            } else {
                Oracles::Local
            },
            retrieval: Retrieval::Bm25,
            engine: EngineConfig::default(),
        });
    }
    let cache = cache.or_else(|| variable("ELENCH_CACHE"));
    let oracles = if mock {
        Oracles::Mock
    } else {
        http_oracles(&variable)?
    };
    let retrieval = retrieval(&variable, mock)?;

    Ok(Config {
        store: store.unwrap_or_else(|| "elench.redb".into()).into(),
        cache: cache.map(PathBuf::from),
        oracles,
        retrieval,
        engine: thresholds(variable)?,
    })
}

fn http_oracles(variable: &impl Fn(&str) -> Option<String>) -> Result<Oracles, ConfigError> {
    let necessary = |name| variable(name).ok_or(ConfigError::Missing(name));
    let key = LLM_KEYS.iter().find_map(|name| variable(name));
    let openai = match variable("ELENCH_S1_MODE").as_deref() {
        None => variable("ELENCH_S1_MODEL").is_some(),
        Some("jev") => false,
        Some("openai") => true,
        Some(value) => return Err(invalid("ELENCH_S1_MODE", value, "`jev` or `openai`")),
    };
    let system1 = if openai {
        let key = variable("ELENCH_S1_API_KEY").or_else(|| key.clone());
        let mut client = LlmConfig::new(
            key.ok_or(ConfigError::Missing("LLM_API_KEY"))?,
            necessary("ELENCH_S1_MODEL")?,
        );
        let base_url = variable("ELENCH_S1_BASE_URL");
        if let Some(base_url) = base_url.or_else(|| variable("ELENCH_LLM_BASE_URL")) {
            client.base_url = base_url;
        }
        // Not the options of System 2: the two servers can be different.
        if let Some(extra_body) = json_object(variable, "ELENCH_S1_EXTRA_BODY")? {
            client.extra_body = extra_body;
        }
        System1::OpenAi(client)
    } else {
        let mut jev = JevConfig::new(necessary("TYPESAFE_API_KEY")?);
        if let Some(model) = variable("ELENCH_JEV_MODEL") {
            jev.model = model;
        }
        if let Some(base_url) = variable("ELENCH_JEV_BASE_URL") {
            jev.base_url = base_url;
        }
        System1::Jev(jev)
    };
    let mut llm = LlmConfig::new(
        key.ok_or(ConfigError::Missing("LLM_API_KEY"))?,
        necessary("ELENCH_LLM_MODEL")?,
    );
    if let Some(base_url) = variable("ELENCH_LLM_BASE_URL") {
        llm.base_url = base_url;
    }
    if let Some(extra_body) = json_object(variable, "ELENCH_LLM_EXTRA_BODY")? {
        llm.extra_body = extra_body;
    }
    Ok(Oracles::Http { system1, llm })
}

fn invalid(name: &'static str, value: &str, permitted: &'static str) -> ConfigError {
    ConfigError::Invalid {
        name,
        value: value.into(),
        permitted,
    }
}

/// The retriever of the engine. An embedding model selects the hybrid retriever.
fn retrieval(
    variable: &impl Fn(&str) -> Option<String>,
    mock: bool,
) -> Result<Retrieval, ConfigError> {
    Ok(match variable("ELENCH_EMBED_MODEL") {
        None => Retrieval::Bm25,
        Some(_) if mock => Retrieval::MockHybrid,
        Some(model) => {
            let key = variable("ELENCH_EMBED_API_KEY")
                .or_else(|| LLM_KEYS.iter().find_map(|name| variable(name)));
            let mut embed =
                EmbedConfig::new(key.ok_or(ConfigError::Missing("LLM_API_KEY"))?, model);
            let base_url = variable("ELENCH_EMBED_BASE_URL");
            if let Some(base_url) = base_url.or_else(|| variable("ELENCH_LLM_BASE_URL")) {
                embed.base_url = base_url;
            }
            embed.dimensions = threshold(
                variable,
                "ELENCH_EMBED_DIMENSIONS",
                |dimensions: u32| dimensions > 0,
                "a whole number, more than 0",
            )?;
            let unit = |limit: f64| (-1.0..=1.0).contains(&limit);
            let min_cosine = threshold(variable, "ELENCH_EMBED_MIN_COSINE", unit, "in [-1, 1]")?;
            let finite = |rrf_k: f64| rrf_k >= 0.0 && rrf_k.is_finite();
            let rrf_k = threshold(variable, "ELENCH_EMBED_RRF_K", finite, "0 or more")?;
            Retrieval::Hybrid {
                embed,
                min_cosine,
                rrf_k,
            }
        }
    })
}

/// The JSON object of a variable, if it is set.
fn json_object(
    variable: &impl Fn(&str) -> Option<String>,
    name: &'static str,
) -> Result<Option<serde_json::Map<String, serde_json::Value>>, ConfigError> {
    let object = |text: String| {
        serde_json::from_str(&text).map_err(|_| invalid(name, &text, "a JSON object"))
    };
    variable(name).map(object).transpose()
}

/// The value of a variable, if it is set: it must parse and obey `permitted`.
fn threshold<T: std::str::FromStr + Copy>(
    variable: &impl Fn(&str) -> Option<String>,
    name: &'static str,
    permitted: impl Fn(T) -> bool,
    range: &'static str,
) -> Result<Option<T>, ConfigError> {
    let Some(value) = variable(name) else {
        return Ok(None);
    };
    match value.trim().parse::<T>() {
        Ok(number) if permitted(number) => Ok(Some(number)),
        _ => Err(invalid(name, &value, range)),
    }
}

// The ranges are those of the Python module (`Thresholds::into_config`).
fn thresholds(variable: impl Fn(&str) -> Option<String>) -> Result<EngineConfig, ConfigError> {
    let mut config = EngineConfig::default();
    let unit = |value: f64| (0.0..=1.0).contains(&value);
    if let Some(value) = threshold(
        &variable,
        "ELENCH_EARLY_CUTOFF_THRESHOLD",
        unit,
        "in [0, 1]",
    )? {
        config.early_cutoff_threshold = value;
    }
    let beta = |value: f64| value >= 0.0 && value.is_finite();
    if let Some(value) = threshold(&variable, "ELENCH_UCB_BETA", beta, "0 or more")? {
        config.ucb_beta = value;
    }
    let count = "a whole number, 0 or more";
    if let Some(value) = threshold(&variable, "ELENCH_CONTEXT_TOP_K", |_: usize| true, count)? {
        config.context_top_k = value;
    }
    if let Some(value) = threshold(&variable, "ELENCH_INGEST_TOP_K", |_: usize| true, count)? {
        config.ingest_top_k = value;
    }
    let positive = |value: i64| value > 0;
    let half_life = threshold(
        &variable,
        "ELENCH_RECENCY_HALF_LIFE",
        positive,
        "a whole number of seconds, more than 0",
    )?;
    if half_life.is_some() {
        config.recency_half_life = half_life;
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn parsed(arguments: &[&str], variables: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let variables: BTreeMap<String, String> = variables
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect();
        parse(arguments.iter().map(ToString::to_string), |name| {
            variables.get(name).cloned()
        })
    }

    fn fault(arguments: &[&str], variables: &[(&str, &str)]) -> ConfigError {
        parsed(arguments, variables)
            .err()
            .expect("a bad configuration")
    }

    const KEYS: [(&str, &str); 3] = [
        ("TYPESAFE_API_KEY", "jev-key"),
        ("LLM_API_KEY", "llm-key"),
        ("ELENCH_LLM_MODEL", "model-2026-01-01"),
    ];

    #[test]
    fn mock_mode_needs_no_key_and_has_the_defaults() {
        let config = parsed(&["--mock"], &[]).unwrap_or_else(|error| panic!("{error}"));

        assert_eq!(config.store, PathBuf::from("elench.redb"));
        assert_eq!(config.cache, None);
        assert!(matches!(config.oracles, Oracles::Mock));
        let default = EngineConfig::default();
        assert_eq!(config.engine.context_top_k, default.context_top_k);
        assert_eq!(config.engine.recency_half_life, None);

        let from_variable = parsed(&[], &[("ELENCH_MODE", "mock")]);
        assert!(matches!(
            from_variable.map(|c| c.oracles),
            Ok(Oracles::Mock)
        ));
    }

    #[test]
    fn a_flag_has_precedence_over_its_variable() {
        let variables = [("ELENCH_STORE", "a.redb"), ("ELENCH_CACHE", "c.redb")];
        let from_variables = parsed(&["--mock"], &variables).expect("a configuration");
        assert_eq!(from_variables.store, PathBuf::from("a.redb"));
        assert_eq!(from_variables.cache, Some(PathBuf::from("c.redb")));

        let arguments = ["--mock", "--store", "b.redb", "--cache", "d.redb"];
        let from_flags = parsed(&arguments, &variables).expect("a configuration");
        assert_eq!(from_flags.store, PathBuf::from("b.redb"));
        assert_eq!(from_flags.cache, Some(PathBuf::from("d.redb")));
    }

    #[test]
    fn http_mode_reads_the_two_clients() {
        let mut variables = KEYS.to_vec();
        variables.extend([
            ("ELENCH_JEV_MODEL", "jev-1.13.0"),
            ("ELENCH_JEV_BASE_URL", "http://jev.test"),
            ("ELENCH_LLM_BASE_URL", "http://llm.test/v1"),
            ("ELENCH_LLM_EXTRA_BODY", r#"{"provider": {"only": ["a"]}}"#),
            ("ELENCH_CACHE", ""),
        ]);
        let config = parsed(&[], &variables).expect("a configuration");

        let Oracles::Http {
            system1: System1::Jev(jev),
            llm,
        } = config.oracles
        else {
            panic!("HTTP mode with Jev is the default");
        };
        assert_eq!(
            (jev.api_key.as_str(), jev.model.as_str()),
            ("jev-key", "jev-1.13.0")
        );
        assert_eq!(jev.base_url, "http://jev.test");
        assert_eq!(
            (llm.api_key.as_str(), llm.model.as_str()),
            ("llm-key", "model-2026-01-01")
        );
        assert_eq!(llm.base_url, "http://llm.test/v1");
        assert_eq!(llm.extra_body["provider"]["only"][0], "a");
        // A variable with no text is not set.
        assert_eq!(config.cache, None);
    }

    #[test]
    fn the_key_of_system_2_has_two_fallback_variables() {
        let key = |variables: &[(&str, &str)]| {
            let mut all = vec![("TYPESAFE_API_KEY", "k"), ("ELENCH_LLM_MODEL", "m")];
            all.extend_from_slice(variables);
            match parsed(&[], &all).map(|config| config.oracles) {
                Ok(Oracles::Http { llm, .. }) => llm.api_key,
                _ => panic!("HTTP mode"),
            }
        };
        assert_eq!(key(&[("OPENAI_API_KEY", "c")]), "c");
        assert_eq!(
            key(&[("OPENAI_API_KEY", "c"), ("OPEN_ROUTER_API_KEY", "b")]),
            "b"
        );
        assert_eq!(
            key(&[("OPEN_ROUTER_API_KEY", "b"), ("LLM_API_KEY", "a")]),
            "a"
        );
    }

    /// The System 1 client of an HTTP configuration, as (kind, key, model, base URL).
    fn system1(variables: &[(&str, &str)]) -> (&'static str, String, String, String) {
        let mut all = vec![("LLM_API_KEY", "llm-key"), ("ELENCH_LLM_MODEL", "m")];
        all.extend_from_slice(variables);
        match parsed(&[], &all).map(|config| config.oracles) {
            Ok(Oracles::Http {
                system1: System1::Jev(jev),
                ..
            }) => ("jev", jev.api_key, jev.model, jev.base_url),
            Ok(Oracles::Http {
                system1: System1::OpenAi(llm),
                ..
            }) => ("openai", llm.api_key, llm.model, llm.base_url),
            _ => panic!("HTTP mode"),
        }
    }

    #[test]
    fn a_system_1_model_selects_the_openai_client() {
        let model = ("ELENCH_S1_MODEL", "small-2026-01-01");
        let openai = "https://api.openai.com/v1";

        // With no other variable, the client uses the key and the server of System 2.
        let (kind, key, id, base_url) = system1(&[model]);
        assert_eq!(
            (kind, key.as_str(), id.as_str()),
            ("openai", "llm-key", model.1)
        );
        assert_eq!(base_url, openai);
        let shared = system1(&[model, ("ELENCH_LLM_BASE_URL", "http://llm.test/v1")]);
        assert_eq!(shared.3, "http://llm.test/v1");
        let own = system1(&[
            model,
            ("ELENCH_S1_API_KEY", "s1-key"),
            ("ELENCH_S1_BASE_URL", "http://s1.test/v1"),
            ("ELENCH_LLM_BASE_URL", "http://llm.test/v1"),
        ]);
        assert_eq!(
            (own.1.as_str(), own.3.as_str()),
            ("s1-key", "http://s1.test/v1")
        );

        // A Jev key does not change the selection. The mode does.
        let jev_key = ("TYPESAFE_API_KEY", "jev-key");
        assert_eq!(system1(&[model, jev_key]).0, "openai");
        let jev = system1(&[model, jev_key, ("ELENCH_S1_MODE", "jev")]);
        assert_eq!((jev.0, jev.1.as_str()), ("jev", "jev-key"));
        assert_eq!(system1(&[jev_key]).0, "jev");
        assert_eq!(system1(&[model, ("ELENCH_S1_MODE", "openai")]).0, "openai");
    }

    #[test]
    fn a_bad_system_1_configuration_is_an_error() {
        let llm = [("LLM_API_KEY", "k"), ("ELENCH_LLM_MODEL", "m")];
        let with = |variables: &[(&'static str, &'static str)]| {
            let mut all = llm.to_vec();
            all.extend_from_slice(variables);
            fault(&[], &all)
        };

        assert_eq!(
            with(&[("ELENCH_S1_MODE", "openai")]),
            ConfigError::Missing("ELENCH_S1_MODEL")
        );
        assert_eq!(
            with(&[("ELENCH_S1_MODE", "jev"), ("ELENCH_S1_MODEL", "small")]),
            ConfigError::Missing("TYPESAFE_API_KEY")
        );
        assert!(matches!(
            with(&[("ELENCH_S1_MODE", "local")]),
            ConfigError::Invalid {
                name: "ELENCH_S1_MODE",
                ..
            }
        ));
        // No key of its own and no key of System 2.
        assert_eq!(
            fault(
                &[],
                &[("ELENCH_S1_MODEL", "small"), ("ELENCH_LLM_MODEL", "m")]
            ),
            ConfigError::Missing("LLM_API_KEY")
        );
        // Mock mode reads no client variable.
        assert!(parsed(&["--mock"], &[("ELENCH_S1_MODE", "local")]).is_ok());
    }

    #[test]
    fn the_extra_body_of_system_1_has_its_own_variable() {
        let bodies = |variables: &[(&'static str, &'static str)]| {
            let mut all = vec![
                ("LLM_API_KEY", "k"),
                ("ELENCH_LLM_MODEL", "m"),
                ("ELENCH_S1_MODEL", "small"),
            ];
            all.extend_from_slice(variables);
            match parsed(&[], &all).map(|config| config.oracles) {
                Ok(Oracles::Http {
                    system1: System1::OpenAi(system1),
                    llm,
                }) => Ok((system1.extra_body, llm.extra_body)),
                Ok(_) => panic!("the OpenAI client for System 1"),
                Err(error) => Err(error),
            }
        };
        let provider = r#"{"provider": {"only": ["a"]}}"#;

        let (system1, llm) = bodies(&[("ELENCH_S1_EXTRA_BODY", provider)]).unwrap();
        assert_eq!(system1["provider"]["only"][0], "a");
        assert!(llm.is_empty());
        // The options of System 2 do not go to System 1.
        let (system1, llm) = bodies(&[("ELENCH_LLM_EXTRA_BODY", provider)]).unwrap();
        assert!(system1.is_empty());
        assert_eq!(llm["provider"]["only"][0], "a");

        for not_an_object in ["[1]", "7", "{not json"] {
            let error = bodies(&[("ELENCH_S1_EXTRA_BODY", not_an_object)]).err();
            let expected = invalid("ELENCH_S1_EXTRA_BODY", not_an_object, "a JSON object");
            assert_eq!(error, Some(expected));
        }
        // The Jev client has no extra body, so the variable is not read for it.
        let mut jev = KEYS.to_vec();
        jev.push(("ELENCH_S1_EXTRA_BODY", "[1]"));
        assert!(parsed(&[], &jev).is_ok());
    }

    #[test]
    fn an_embedding_model_selects_the_hybrid_retrieval() {
        let retrieval = |variables: &[(&'static str, &'static str)]| {
            let mut all = KEYS.to_vec();
            all.extend_from_slice(variables);
            parsed(&[], &all).map(|config| config.retrieval)
        };
        let hybrid = |variables: &[(&'static str, &'static str)]| match retrieval(variables) {
            Ok(Retrieval::Hybrid {
                embed,
                min_cosine,
                rrf_k,
            }) => (embed, min_cosine, rrf_k),
            _ => panic!("an embedding model gives the hybrid retrieval"),
        };
        let model = ("ELENCH_EMBED_MODEL", "embed-2026-01-01");

        assert!(matches!(retrieval(&[]), Ok(Retrieval::Bm25)));
        // With no other variable, the client uses the key and the server of System 2,
        // and the retriever uses its defaults.
        let (embed, min_cosine, rrf_k) = hybrid(&[model]);
        assert_eq!(
            (embed.api_key.as_str(), embed.model.as_str()),
            ("llm-key", model.1)
        );
        assert_eq!(embed.base_url, "https://api.openai.com/v1");
        assert_eq!((embed.dimensions, min_cosine, rrf_k), (None, None, None));
        let (shared, _, _) = hybrid(&[model, ("ELENCH_LLM_BASE_URL", "http://llm.test/v1")]);
        assert_eq!(shared.base_url, "http://llm.test/v1");
        let (own, min_cosine, rrf_k) = hybrid(&[
            model,
            ("ELENCH_EMBED_API_KEY", "embed-key"),
            ("ELENCH_EMBED_BASE_URL", "http://embed.test/v1"),
            ("ELENCH_LLM_BASE_URL", "http://llm.test/v1"),
            ("ELENCH_EMBED_DIMENSIONS", "256"),
            ("ELENCH_EMBED_MIN_COSINE", "-0.5"),
            ("ELENCH_EMBED_RRF_K", "0"),
        ]);
        assert_eq!(
            (own.api_key.as_str(), own.base_url.as_str()),
            ("embed-key", "http://embed.test/v1")
        );
        assert_eq!(own.dimensions, Some(256));
        assert_eq!((min_cosine, rrf_k), (Some(-0.5), Some(0.0)));

        for (name, value) in [
            ("ELENCH_EMBED_DIMENSIONS", "0"),
            ("ELENCH_EMBED_DIMENSIONS", "-1"),
            ("ELENCH_EMBED_DIMENSIONS", "1.5"),
            ("ELENCH_EMBED_DIMENSIONS", "many"),
            ("ELENCH_EMBED_MIN_COSINE", "1.5"),
            ("ELENCH_EMBED_MIN_COSINE", "-2"),
            ("ELENCH_EMBED_MIN_COSINE", "NaN"),
            ("ELENCH_EMBED_MIN_COSINE", "high"),
            ("ELENCH_EMBED_RRF_K", "-1"),
            ("ELENCH_EMBED_RRF_K", "inf"),
            ("ELENCH_EMBED_RRF_K", "NaN"),
            ("ELENCH_EMBED_RRF_K", "many"),
        ] {
            let error = retrieval(&[model, (name, value)]).err();
            assert!(
                matches!(&error, Some(ConfigError::Invalid { name: found, .. }) if *found == name),
                "{name}={value}"
            );
        }
        // Mock mode uses the mock embedder, and reads no other variable of the client.
        let variables = [
            model,
            ("ELENCH_EMBED_DIMENSIONS", "0"),
            ("ELENCH_EMBED_MIN_COSINE", "2"),
        ];
        let mock = parsed(&["--mock"], &variables).map(|config| config.retrieval);
        assert!(matches!(mock, Ok(Retrieval::MockHybrid)));
        let plain = parsed(&["--mock"], &[]).map(|config| config.retrieval);
        assert!(matches!(plain, Ok(Retrieval::Bm25)));
    }

    #[test]
    fn a_missing_key_or_model_is_an_error() {
        assert_eq!(fault(&[], &[]), ConfigError::Missing("TYPESAFE_API_KEY"));
        assert_eq!(
            fault(&[], &[("TYPESAFE_API_KEY", "k"), ("ELENCH_LLM_MODEL", "m")]),
            ConfigError::Missing("LLM_API_KEY")
        );
        assert_eq!(
            fault(&[], &[("TYPESAFE_API_KEY", "k"), ("LLM_API_KEY", "k")]),
            ConfigError::Missing("ELENCH_LLM_MODEL")
        );
    }

    #[test]
    fn the_thresholds_come_from_the_variables() {
        let variables = [
            ("ELENCH_EARLY_CUTOFF_THRESHOLD", "0.9"),
            ("ELENCH_UCB_BETA", "0.3"),
            ("ELENCH_CONTEXT_TOP_K", "10"),
            ("ELENCH_INGEST_TOP_K", "4"),
            ("ELENCH_RECENCY_HALF_LIFE", "86400"),
        ];
        let engine = parsed(&["--mock"], &variables)
            .expect("a configuration")
            .engine;

        assert!((engine.early_cutoff_threshold - 0.9).abs() < 1e-12);
        assert!((engine.ucb_beta - 0.3).abs() < 1e-12);
        assert_eq!((engine.context_top_k, engine.ingest_top_k), (10, 4));
        assert_eq!(engine.recency_half_life, Some(86400));
    }

    #[test]
    fn a_bad_value_is_an_error_with_its_name() {
        for (name, value) in [
            ("ELENCH_EARLY_CUTOFF_THRESHOLD", "1.5"),
            ("ELENCH_EARLY_CUTOFF_THRESHOLD", "NaN"),
            ("ELENCH_UCB_BETA", "-1"),
            ("ELENCH_CONTEXT_TOP_K", "many"),
            ("ELENCH_INGEST_TOP_K", "-2"),
            ("ELENCH_RECENCY_HALF_LIFE", "0"),
            ("ELENCH_MODE", "live"),
        ] {
            let error = fault(&["--mock"], &[(name, value)]);
            assert!(
                matches!(&error, ConfigError::Invalid { name: found, .. } if *found == name),
                "{name}={value}: {error}"
            );
        }
        let mut variables = KEYS.to_vec();
        variables.push(("ELENCH_LLM_EXTRA_BODY", "[1]"));
        assert!(fault(&[], &variables).to_string().contains("a JSON object"));
    }

    #[test]
    fn a_bad_argument_is_an_error() {
        assert_eq!(fault(&["--help"], &[]), ConfigError::Help);
        assert_eq!(
            fault(&["--stor"], &[]),
            ConfigError::UnknownArgument("--stor".into())
        );
        assert_eq!(
            fault(&["--store"], &[]),
            ConfigError::NoValue("--store".into())
        );
    }
}
