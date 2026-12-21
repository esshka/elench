//! Capture resolved calls above caches. A replay handle has no live client.
use crate::OracleError;
use elench_store::bundle;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    future::Future,
    path::Path,
    sync::{Arc, Mutex},
};

mod adapters;
pub(crate) mod storage;
pub(crate) mod task;
pub use task::{Execution, Receipt, invoke_tool};
#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, OracleError>;
pub(crate) fn invalid(reason: impl Into<String>) -> OracleError {
    OracleError::InvalidAnswer(reason.into())
}
pub(crate) fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    postcard::to_stdvec(value).map_err(|_| invalid("cannot encode observation"))
}
fn decode<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Result<T> {
    let value = postcard::from_bytes(bytes).map_err(|_| invalid("invalid observation bytes"))?;
    if encode(&value)? != bytes {
        return Err(invalid("noncanonical observation"));
    }
    Ok(value)
}

/// A versioned external action. The caller supplies ordered, schema-specific bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub version: String,
    pub schema: String,
    pub effect: Effect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    Read,
    Write,
    Opaque,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    System1,
    System2,
    Embedding,
    Runner,
    Tool,
    Retrieval,
    Engine,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    pub request_index: usize,
    pub retry: u32,
    pub endpoint: String,
    pub body: Vec<u8>,
    pub response: Result<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    pub position: usize,
    pub role: Role,
    pub method: String,
    pub version: String,
    pub arguments: Vec<u8>,
    pub request_id: String,
    pub outcome: Result<Vec<u8>>,
    pub result_id: String,
    /// HTTP attempts inside this call. A cache hit can have none.
    pub attempts: Vec<Attempt>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcript {
    owner: String,
    events: Vec<Observation>,
}

fn request_id(
    owner: &str,
    position: usize,
    role: Role,
    method: &str,
    version: &str,
    args: &[u8],
) -> Result<String> {
    Ok(bundle::digest(&encode(&(
        "observation-v1",
        owner,
        position,
        role,
        method,
        version,
        args,
    ))?))
}

impl Transcript {
    #[must_use]
    pub fn events(&self) -> &[Observation] {
        &self.events
    }
    #[must_use]
    pub fn owner(&self) -> &str {
        &self.owner
    }
    pub(crate) fn validate(&self) -> Result<()> {
        if self.owner.is_empty() {
            return Err(invalid("missing observation owner"));
        }
        for (i, event) in self.events.iter().enumerate() {
            if event.position != i
                || event.version.is_empty()
                || event.method.is_empty()
                || event.request_id
                    != request_id(
                        &self.owner,
                        i,
                        event.role,
                        &event.method,
                        &event.version,
                        &event.arguments,
                    )?
                || event.result_id != bundle::digest(&encode(&(&event.outcome, &event.attempts))?)
            {
                return Err(mismatch(&self.owner, i));
            }
        }
        Ok(())
    }
    pub fn save(&self, path: impl AsRef<Path>) -> Result<String> {
        self.validate()?;
        storage::save(path.as_ref(), "observations-v1", self)
    }
    pub fn open(path: impl AsRef<Path>, expected: &str) -> Result<Self> {
        let tape: Self = storage::open(path.as_ref(), "observations-v1", expected)?;
        tape.validate()?;
        Ok(tape)
    }
    pub fn replay(&self) -> Result<Replay<'_>> {
        self.validate()?;
        Ok(Replay {
            tape: self,
            cursor: Mutex::new(Ok(0)),
        })
    }
}

fn mismatch(owner: &str, at: usize) -> OracleError {
    invalid(format!("observation mismatch at {owner} call {at}"))
}

#[derive(Default)]
struct Capture {
    slots: Vec<Option<Observation>>,
    sealed: bool,
}
/// Use a separate owner for each independently scheduled branch.
#[derive(Clone)]
pub struct Recorder {
    owner: Arc<str>,
    state: Arc<Mutex<Capture>>,
}

pub struct Recorded<'a, T> {
    recorder: Recorder,
    inner: &'a T,
}

type Attempts = Arc<Mutex<Vec<Vec<Attempt>>>>;
tokio::task_local! {static HTTP:Attempts;}

pub(crate) fn http_request(
    url: &str,
    body: &serde_json::Value,
) -> Option<impl Fn(u32, Result<String>)> {
    HTTP.try_with(|log| {
        let mut requests = log.lock().expect("attempt log");
        let index = requests.len();
        requests.push(Vec::new());
        let endpoint = reqwest::Url::parse(url).map_or_else(
            |_| String::new(),
            |u| format!("{}{}", u.origin().ascii_serialization(), u.path()),
        );
        let raw = body.to_string().into_bytes();
        let log = log.clone();
        move |retry, response| {
            log.lock().expect("attempt log")[index].push(Attempt {
                request_index: index,
                retry,
                endpoint: endpoint.clone(),
                body: raw.clone(),
                response,
            });
        }
    })
    .ok()
}

impl Recorder {
    #[must_use]
    pub fn new(owner: &str) -> Self {
        Self {
            owner: owner.into(),
            state: Arc::default(),
        }
    }
    pub fn wrap<'a, T>(&self, inner: &'a T) -> Recorded<'a, T> {
        Recorded {
            inner,
            recorder: self.clone(),
        }
    }

    pub(crate) async fn call<T: Serialize>(
        &self,
        role: Role,
        method: &str,
        version: &str,
        arguments: Vec<u8>,
        invoke: impl Future<Output = Result<T>> + Send,
    ) -> Result<T> {
        let position = {
            let mut state = self.state.lock().expect("recorder");
            if state.sealed || self.owner.is_empty() || version.is_empty() || method.is_empty() {
                return Err(invalid("invalid or sealed recorder"));
            }
            let pos = state.slots.len();
            state.slots.push(None);
            pos
        };
        let request_id = request_id(&self.owner, position, role, method, version, &arguments)?;
        let log = Attempts::default();
        let result = HTTP.scope(log.clone(), invoke).await;
        let attempts: Vec<_> = std::mem::take(&mut *log.lock().expect("attempt log"))
            .into_iter()
            .flatten()
            .collect();
        let outcome = match &result {
            Ok(v) => Ok(encode(v)?),
            Err(e) => Err(e.clone()),
        };
        let result_id = bundle::digest(&encode(&(&outcome, &attempts))?);
        self.state.lock().expect("recorder").slots[position] = Some(Observation {
            position,
            role,
            method: method.into(),
            version: version.into(),
            arguments,
            request_id,
            outcome,
            result_id,
            attempts,
        });
        result
    }

    pub async fn tool<F: Future<Output = Result<Vec<u8>>> + Send>(
        &self,
        spec: &Tool,
        args: &[u8],
        action: impl FnOnce() -> F + Send,
    ) -> Result<Vec<u8>> {
        self.call(
            Role::Tool,
            &spec.name,
            &spec.version,
            encode(&(spec, args))?,
            async move { action().await },
        )
        .await
    }

    /// Seal only after all branches have completed. Cancellation leaves a gap.
    pub fn finish(&self) -> Result<Transcript> {
        let mut state = self.state.lock().expect("recorder");
        if state.sealed || state.slots.iter().any(Option::is_none) {
            return Err(invalid("sealed or incomplete recording"));
        }
        state.sealed = true;
        let tape = Transcript {
            owner: self.owner.to_string(),
            events: std::mem::take(&mut state.slots)
                .into_iter()
                .flatten()
                .collect(),
        };
        tape.validate()?;
        Ok(tape)
    }
}

/// All adapters of a step consume one ordered sequence. A mismatch is permanent.
pub struct Replay<'a> {
    tape: &'a Transcript,
    cursor: Mutex<Result<usize>>,
}
pub struct Offline<'a> {
    replay: &'a Replay<'a>,
    version: &'a str,
}
impl Replay<'_> {
    #[must_use]
    pub fn adapter<'a>(&'a self, version: &'a str) -> Offline<'a> {
        Offline {
            replay: self,
            version,
        }
    }
    pub(crate) fn get<T: DeserializeOwned + Serialize>(
        &self,
        role: Role,
        method: &str,
        version: &str,
        args: &[u8],
    ) -> Result<T> {
        let mut state = self.cursor.lock().expect("replay");
        let i = state.clone()?;
        let error = mismatch(&self.tape.owner, i);
        *state = Err(error.clone());
        let event = self.tape.events.get(i).ok_or_else(|| error.clone())?;
        if (role, method, version, args)
            != (
                event.role,
                event.method.as_str(),
                event.version.as_str(),
                event.arguments.as_slice(),
            )
        {
            return Err(error);
        }
        let result = match &event.outcome {
            Ok(bytes) => Ok(decode(bytes).map_err(|_| error)?),
            Err(e) => Err(e.clone()),
        };
        *state = Ok(i + 1);
        result
    }
    pub fn tool(&self, spec: &Tool, args: &[u8]) -> Result<Vec<u8>> {
        self.get(
            Role::Tool,
            &spec.name,
            &spec.version,
            &encode(&(spec, args))?,
        )
    }
    pub fn finish(self) -> Result<()> {
        let i = self.cursor.into_inner().expect("replay")?;
        if i != self.tape.events.len() {
            return Err(mismatch(&self.tape.owner, i));
        }
        Ok(())
    }
}
