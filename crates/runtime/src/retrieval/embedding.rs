//! Text embeddings: the oracle trait, and a client for a server with the `OpenAI`
//! embeddings API.

use std::future::Future;
use std::num::NonZeroU32;
use std::time::Duration;

use serde_json::{Value, json};

use crate::http::{DEFAULT_RATE, Sender, invalid};
use crate::oracle::OracleError;

// The client kind keeps these cache entries apart from the entries of a chat client of
// the same server.
const KIND: &str = "openai-embed";
// ponytail: a limit on the number of texts only. One request also has a token limit
// (300k tokens on `OpenAI`): count the tokens if a server refuses a request for its size.
const REQUEST_TEXTS: usize = 256;

/// A model that gives one vector for a text. Texts with a similar meaning have vectors
/// with a high cosine similarity.
pub trait EmbeddingOracle: Send + Sync {
    /// The pinned model id and each setting that changes a vector. It is part of each
    /// cache key.
    fn version(&self) -> &str;

    /// One vector for each text, in the order of the texts. The vector of a text must
    /// not change with the other texts of the call.
    fn embed(
        &self,
        texts: &[String],
    ) -> impl Future<Output = Result<Vec<Vec<f32>>, OracleError>> + Send;
}

pub struct EmbedConfig {
    pub api_key: String,
    /// The caller must give a pinned model id, as for `LlmConfig`.
    pub model: String,
    /// The URL before `/embeddings`.
    pub base_url: String,
    /// The length of each vector, for a model that can give shorter vectors.
    pub dimensions: Option<u32>,
    pub requests_per_second: NonZeroU32,
    pub max_concurrency: usize,
    pub max_retries: u32,
    pub timeout: Duration,
}

impl EmbedConfig {
    pub fn new(api_key: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            model: model.into(),
            base_url: "https://api.openai.com/v1".into(),
            dimensions: None,
            requests_per_second: DEFAULT_RATE,
            max_concurrency: 4,
            max_retries: 4,
            timeout: Duration::from_secs(60),
        }
    }
}

pub struct OpenAiEmbeddingClient {
    sender: Sender,
    model: String,
    url: String,
    version: String,
    dimensions: Option<u32>,
}

impl OpenAiEmbeddingClient {
    pub fn new(config: EmbedConfig) -> Result<Self, OracleError> {
        if config.model.trim().is_empty() {
            return Err(OracleError::Config("the model id is empty".into()));
        }
        if config.dimensions == Some(0) {
            return Err(OracleError::Config(
                "`dimensions` must be more than 0".into(),
            ));
        }
        let base_url = config.base_url.trim_end_matches('/');
        let dimensions = config
            .dimensions
            .map(|dimensions| format!("+d{dimensions}"));
        let version = format!(
            "{KIND}+{base_url}+{}{}",
            config.model,
            dimensions.unwrap_or_default()
        );
        Ok(Self {
            sender: Sender::new(
                config.api_key,
                config.requests_per_second,
                config.max_concurrency,
                config.max_retries,
                config.timeout,
            )?,
            url: format!("{base_url}/embeddings"),
            version,
            model: config.model,
            dimensions: config.dimensions,
        })
    }
}

impl EmbeddingOracle for OpenAiEmbeddingClient {
    fn version(&self) -> &str {
        &self.version
    }

    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, OracleError> {
        let mut vectors = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(REQUEST_TEXTS) {
            let body = request_body(&self.model, self.dimensions, chunk);
            let response = self.sender.post_json(&self.url, &body).await?;
            vectors.extend(vectors_of(&response, chunk.len())?);
        }
        same_length(&vectors, self.dimensions)?;
        Ok(vectors)
    }
}

fn request_body(model: &str, dimensions: Option<u32>, texts: &[String]) -> Value {
    let mut body = json!({ "model": model, "input": texts, "encoding_format": "float" });
    if let Some(dimensions) = dimensions {
        body["dimensions"] = json!(dimensions);
    }
    body
}

/// The vectors of one response, in the order of the texts of its request.
fn vectors_of(response: &str, count: usize) -> Result<Vec<Vec<f32>>, OracleError> {
    let body: Value = serde_json::from_str(response).map_err(invalid)?;
    let data = body["data"]
        .as_array()
        .ok_or_else(|| invalid("the response has no `data` list"))?;
    if data.len() != count {
        return Err(invalid(format!("{} vectors for {count} texts", data.len())));
    }
    let mut vectors = vec![Vec::new(); count];
    for item in data {
        // A server can give the vectors in a different order. `index` is the position
        // of the text.
        let free = item["index"]
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| vectors.get_mut(index))
            .filter(|vector| vector.is_empty())
            .ok_or_else(|| invalid(format!("vector index {} is not valid", item["index"])))?;
        *free = vector(&item["embedding"])?;
    }
    Ok(vectors)
}

fn vector(value: &Value) -> Result<Vec<f32>, OracleError> {
    let numbers = value
        .as_array()
        .filter(|numbers| !numbers.is_empty())
        .ok_or_else(|| invalid("an embedding is not a list of numbers"))?;
    numbers
        .iter()
        .map(|number| {
            // A large number becomes infinite in the cast, so the check comes after it.
            #[allow(
                clippy::cast_possible_truncation,
                reason = "a vector has 32-bit numbers"
            )]
            let number = number.as_f64().map(|number| number as f32);
            number
                .filter(|number| number.is_finite())
                .ok_or_else(|| invalid("an embedding has a value that is not a finite number"))
        })
        .collect()
}

fn same_length(vectors: &[Vec<f32>], dimensions: Option<u32>) -> Result<(), OracleError> {
    let Some(first) = vectors.first() else {
        return Ok(());
    };
    let expected = dimensions.map_or(first.len(), |dimensions| dimensions as usize);
    match vectors.iter().find(|vector| vector.len() != expected) {
        Some(other) => Err(invalid(format!(
            "a vector has {} numbers, not {expected}",
            other.len()
        ))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::TestServer;

    const MODEL: &str = "embed-small-2026-01-01";

    fn texts(items: &[&str]) -> Vec<String> {
        items.iter().map(ToString::to_string).collect()
    }

    fn config(url: &str) -> EmbedConfig {
        let mut config = EmbedConfig::new("key", MODEL);
        config.base_url = format!("{url}/v1");
        config.requests_per_second = NonZeroU32::MAX;
        config.max_retries = 0;
        config
    }

    /// A server that gives each text the vector `[length of the text, 1]`, in the
    /// reverse order of the texts.
    fn by_length(request: &Value) -> String {
        let mut data: Vec<Value> = request["input"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(index, text)| {
                let length = text.as_str().unwrap().len();
                json!({ "object": "embedding", "index": index, "embedding": [length, 1] })
            })
            .collect();
        data.reverse();
        json!({ "object": "list", "data": data, "model": MODEL }).to_string()
    }

    #[test]
    fn the_version_has_the_kind_the_server_the_model_and_the_dimensions() {
        let version = |change: fn(&mut EmbedConfig)| {
            let mut config = EmbedConfig::new("key", MODEL);
            change(&mut config);
            OpenAiEmbeddingClient::new(config)
                .unwrap()
                .version()
                .to_string()
        };
        let default = version(|_| {});

        assert_eq!(
            default,
            "openai-embed+https://api.openai.com/v1+embed-small-2026-01-01"
        );
        assert_eq!(version(|config| config.base_url.push('/')), default);
        assert_eq!(
            version(|config| config.dimensions = Some(256)),
            format!("{default}+d256")
        );
        assert_ne!(
            version(|config| config.base_url = "http://localhost:8000/v1".into()),
            default
        );
    }

    #[test]
    fn a_bad_configuration_is_an_error() {
        let empty = OpenAiEmbeddingClient::new(EmbedConfig::new("key", " "));
        assert!(matches!(empty, Err(OracleError::Config(_))));
        let mut config = EmbedConfig::new("key", MODEL);
        config.dimensions = Some(0);
        let no_length = OpenAiEmbeddingClient::new(config);
        assert!(matches!(no_length, Err(OracleError::Config(_))));
    }

    #[tokio::test]
    async fn the_vectors_come_back_in_the_order_of_the_texts() {
        let server = TestServer::start(by_length);
        let mut config = config(&server.url);
        config.dimensions = Some(2);
        let client = OpenAiEmbeddingClient::new(config).unwrap();

        let vectors = client.embed(&texts(&["a", "abc", "ab"])).await.unwrap();

        assert_eq!(
            vectors,
            vec![vec![1.0, 1.0], vec![3.0, 1.0], vec![2.0, 1.0]]
        );
        assert_eq!(
            server.requests(),
            vec![json!({
                "model": MODEL, "input": ["a", "abc", "ab"], "encoding_format": "float",
                "dimensions": 2,
            })]
        );
        assert!(client.embed(&[]).await.unwrap().is_empty());
        assert_eq!(server.requests().len(), 1);
    }

    #[tokio::test]
    async fn many_texts_go_into_requests_of_a_limited_size() {
        let server = TestServer::start(by_length);
        let client = OpenAiEmbeddingClient::new(config(&server.url)).unwrap();
        let many: Vec<String> = (0..REQUEST_TEXTS + 3)
            .map(|number| "x".repeat(number + 1))
            .collect();

        let vectors = client.embed(&many).await.unwrap();

        assert_eq!(vectors.len(), many.len());
        assert!(vectors.iter().zip(&many).all(|(vector, text)| {
            let length = f32::from(u16::try_from(text.len()).unwrap());
            (vector[0] - length).abs() < f32::EPSILON
        }));
        let sizes: Vec<usize> = server
            .requests()
            .iter()
            .map(|request| request["input"].as_array().unwrap().len())
            .collect();
        assert_eq!(sizes, [REQUEST_TEXTS, 3]);
        assert!(server.requests()[0].get("dimensions").is_none());
    }

    #[test]
    fn a_bad_response_is_an_error() {
        let data = |data: Value| json!({ "data": data }).to_string();
        let one = |embedding: Value| data(json!([{ "index": 0, "embedding": embedding }]));

        assert!(vectors_of(&one(json!([0.5, 0.25])), 1).is_ok());
        for bad in [
            "not json".to_string(),
            json!({ "error": "no" }).to_string(),
            // Too few vectors, and too many.
            data(json!([])),
            data(json!([{ "index": 0, "embedding": [1] }, { "index": 1, "embedding": [1] }])),
            // An index that is not a position of a text.
            data(json!([{ "index": 1, "embedding": [1] }])),
            data(json!([{ "embedding": [1] }])),
            one(json!([])),
            one(json!("AAAA")),
            one(json!([0.5, "x"])),
            one(json!([0.5, null])),
            // Too large for a 32-bit number.
            one(json!([1e39])),
            r#"{"data": [{"index": 0, "embedding": [NaN]}]}"#.to_string(),
        ] {
            let result = vectors_of(&bad, 1);
            assert!(
                matches!(result, Err(OracleError::InvalidAnswer(_))),
                "{bad}"
            );
        }
        // The same index two times.
        let twice =
            data(json!([{ "index": 0, "embedding": [1] }, { "index": 0, "embedding": [1] }]));
        assert!(vectors_of(&twice, 2).is_err());
    }

    #[test]
    fn all_vectors_must_have_the_same_length() {
        let two = vec![vec![1.0, 2.0], vec![3.0, 4.0]];
        assert!(same_length(&two, None).is_ok());
        assert!(same_length(&two, Some(2)).is_ok());
        assert!(same_length(&[], Some(2)).is_ok());
        // The server did not obey `dimensions`.
        assert!(same_length(&two, Some(3)).is_err());
        let mixed = vec![vec![1.0, 2.0], vec![3.0]];
        assert!(matches!(
            same_length(&mixed, None),
            Err(OracleError::InvalidAnswer(_))
        ));
    }
}
