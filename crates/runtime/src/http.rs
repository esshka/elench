//! One POST with a rate limit, a concurrency limit and retries. Each real client uses it.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::num::NonZeroU32;
use std::time::Duration;

use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use reqwest::header::{HeaderMap, RETRY_AFTER};
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::oracle::OracleError;

const MAX_WAIT: Duration = Duration::from_secs(30);
const JITTER_MS: u64 = 250;
const MAX_TIMEOUT_RETRIES: u32 = 1;
// Timeout, rate limit, overload, and server errors that usually go away.
const RETRY_STATUS: [u16; 7] = [408, 429, 500, 502, 503, 504, 529];

pub(crate) const DEFAULT_RATE: NonZeroU32 = NonZeroU32::new(5).unwrap();

pub(crate) struct Sender {
    http: reqwest::Client,
    api_key: String,
    limiter: DefaultDirectRateLimiter,
    permits: Semaphore,
    max_retries: u32,
}

impl Sender {
    pub(crate) fn new(
        api_key: String,
        requests_per_second: NonZeroU32,
        max_concurrency: usize,
        max_retries: u32,
        timeout: Duration,
    ) -> Result<Self, OracleError> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(http_error)?;
        Ok(Self {
            http,
            api_key,
            limiter: RateLimiter::direct(Quota::per_second(requests_per_second)),
            permits: Semaphore::new(max_concurrency),
            max_retries,
        })
    }

    /// The text of the response body, or an error for a status that is not 2xx.
    pub(crate) async fn post_json(&self, url: &str, body: &Value) -> Result<String, OracleError> {
        let _permit = self.permits.acquire().await.map_err(http_error)?;
        let trace = crate::replay::http_request(url, body);
        let mut attempt = 0;
        let mut timeouts = 0;
        loop {
            self.limiter.until_ready().await;
            let failure = match self.try_post(url, body).await {
                Ok(text) => {
                    if let Some(log) = &trace {
                        log(attempt, Ok(text.clone()));
                    }
                    return Ok(text);
                }
                Err(failure) => {
                    if let Some(log) = &trace {
                        log(attempt, Err(failure.clone().into()));
                    }
                    failure
                }
            };
            let again = match &failure {
                Failure::Status { status, .. } => RETRY_STATUS.contains(status),
                Failure::Transport(_) => true,
                // One more try only: each try waits for the full timeout.
                Failure::Timeout(_) => {
                    timeouts += 1;
                    timeouts <= MAX_TIMEOUT_RETRIES
                }
                Failure::Permanent(_) => false,
            };
            if !again || attempt >= self.max_retries {
                return Err(failure.into());
            }
            let wait = match &failure {
                Failure::Status {
                    retry_after: Some(wait),
                    ..
                } => *wait,
                // Requests that failed at the same time must not all come back together.
                _ => backoff(attempt) + jitter(),
            };
            tokio::time::sleep(wait.min(MAX_WAIT)).await;
            attempt += 1;
        }
    }

    async fn try_post(&self, url: &str, body: &Value) -> Result<String, Failure> {
        let request = self.http.post(url).bearer_auth(&self.api_key).json(body);
        let response = request.send().await.map_err(|error| Failure::of(&error))?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            // The connection can close while the body comes.
            return response.text().await.map_err(|error| Failure::of(&error));
        }
        let retry_after = retry_after(response.headers());
        let body = response.text().await.unwrap_or_default();
        Err(Failure::Status {
            status,
            body: body.chars().take(500).collect(),
            retry_after,
        })
    }
}

/// Why one try of a request gave no body.
#[derive(Clone)]
enum Failure {
    Status {
        status: u16,
        body: String,
        retry_after: Option<Duration>,
    },
    /// The connection did not open, or it closed: the next try usually works.
    Transport(String),
    Timeout(String),
    /// A request that cannot work on a second try, such as a bad URL.
    Permanent(String),
}

impl Failure {
    fn of(error: &reqwest::Error) -> Self {
        let text = describe(error);
        if error.is_timeout() {
            Self::Timeout(text)
        } else if error.is_connect() || error.is_request() || error.is_body() || error.is_decode() {
            Self::Transport(text)
        } else {
            Self::Permanent(text)
        }
    }
}

impl From<Failure> for OracleError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Status { status, body, .. } => Self::Status { status, body },
            Failure::Transport(text) | Failure::Timeout(text) | Failure::Permanent(text) => {
                Self::Http(text)
            }
        }
    }
}

/// The error with its causes. The text of a `reqwest` error alone does not say why a
/// request failed.
fn describe(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        text.push_str(": ");
        text.push_str(&error.to_string());
        cause = error.source();
    }
    text
}

/// Less than `JITTER`. It changes only a wait time, so it changes no result.
fn jitter() -> Duration {
    // A new `RandomState` has random keys, so this needs no crate for random numbers.
    let random = RandomState::new().build_hasher().finish();
    Duration::from_millis(random % JITTER_MS)
}

pub(crate) fn invalid(reason: impl std::fmt::Display) -> OracleError {
    OracleError::InvalidAnswer(reason.to_string())
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds: f64 = headers.get(RETRY_AFTER)?.to_str().ok()?.parse().ok()?;
    Duration::try_from_secs_f64(seconds).ok()
}

fn backoff(attempt: u32) -> Duration {
    Duration::from_millis(500).saturating_mul(2_u32.saturating_pow(attempt))
}

fn http_error(error: impl std::fmt::Display) -> OracleError {
    OracleError::Http(error.to_string())
}

/// An API key for a test that calls a real server: from the environment, or from `.env`.
#[cfg(test)]
pub(crate) fn env_key(name: &str) -> String {
    if let Ok(key) = std::env::var(name) {
        return key;
    }
    let env_file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.env");
    std::fs::read_to_string(env_file)
        .expect("no key variable and no .env file")
        .lines()
        .find_map(|line| line.trim().strip_prefix(name)?.strip_prefix('='))
        .expect(".env has no line for the key")
        .trim_matches(['"', '\''])
        .to_string()
}

/// A server on a local port for the tests of the clients. It answers each POST with
/// the text that `answer` gives for the request body, and it keeps the bodies.
#[cfg(test)]
pub(crate) struct TestServer {
    pub(crate) url: String,
    requests: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}

#[cfg(test)]
impl TestServer {
    pub(crate) fn start(answer: impl Fn(&Value) -> String + Send + 'static) -> Self {
        use std::io::{BufRead, BufReader, Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests: std::sync::Arc<std::sync::Mutex<Vec<Value>>> = std::sync::Arc::default();
        let seen = std::sync::Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    let _ = reader.read_line(&mut line);
                    let line = line.trim().to_ascii_lowercase();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(value) = line.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                // A client that stops at its first error closes its other requests.
                if reader.read_exact(&mut body).is_err() || body.is_empty() {
                    continue;
                }
                let body: Value = serde_json::from_slice(&body).unwrap();
                let text = answer(&body);
                seen.lock().unwrap().push(body);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{text}",
                    text.len()
                );
            }
        });
        Self { url, requests }
    }

    /// The request bodies that the server got, in the order of their arrival.
    pub(crate) fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_reads_seconds() {
        let mut headers = HeaderMap::new();
        assert_eq!(retry_after(&headers), None);

        headers.insert(RETRY_AFTER, "2".parse().unwrap());
        assert_eq!(retry_after(&headers), Some(Duration::from_secs(2)));

        headers.insert(RETRY_AFTER, "soon".parse().unwrap());
        assert_eq!(retry_after(&headers), None);
    }

    #[test]
    fn the_jitter_is_short() {
        for _ in 0..100 {
            assert!(jitter() < Duration::from_millis(JITTER_MS));
        }
    }

    #[test]
    fn a_timeout_status_and_a_gateway_timeout_are_tried_again() {
        for status in [408, 429, 500, 502, 503, 504, 529] {
            assert!(RETRY_STATUS.contains(&status));
        }
        assert!(!RETRY_STATUS.contains(&400));
        assert!(!RETRY_STATUS.contains(&401));
    }

    #[tokio::test]
    async fn a_refused_connection_is_a_transport_failure_with_its_cause() {
        // No server listens on this port, so the connection is refused at once.
        let error = reqwest::Client::new()
            .post("http://127.0.0.1:9/x")
            .send()
            .await
            .unwrap_err();
        let Failure::Transport(text) = Failure::of(&error) else {
            panic!("a refused connection must be a transport failure");
        };
        // The text has the cause, not only "error sending request".
        assert!(text.matches(": ").count() >= 1, "{text}");
    }

    #[tokio::test]
    async fn a_request_that_fails_each_time_gives_the_error_after_the_retries() {
        let sender =
            Sender::new("key".into(), NonZeroU32::MAX, 1, 1, Duration::from_secs(2)).unwrap();
        let started = std::time::Instant::now();
        let trace = crate::replay::Recorder::new("retry");
        let result = trace
            .call(
                crate::replay::Role::System1,
                "post",
                "test-1",
                vec![],
                sender.post_json("http://127.0.0.1:9/x", &serde_json::json!({})),
            )
            .await;
        let tape = trace.finish().unwrap();
        let attempts = &tape.events()[0].attempts;
        assert_eq!(attempts.len(), 2);
        assert_eq!((attempts[0].retry, attempts[1].retry), (0, 1));
        assert_eq!(attempts[0].request_index, attempts[1].request_index);
        assert!(attempts.iter().all(|a| a.response.is_err()));
        assert!(matches!(result, Err(OracleError::Http(_))));
        // One retry: one wait of 0.5 s or more.
        assert!(started.elapsed() >= Duration::from_millis(500));
    }

    #[test]
    fn backoff_doubles_and_does_not_overflow() {
        assert_eq!(backoff(0), Duration::from_millis(500));
        assert_eq!(backoff(3), Duration::from_secs(4));
        assert!(backoff(200) > MAX_WAIT);
    }
}
