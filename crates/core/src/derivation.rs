//! Version 1 derivation identities. These types are independent of the
//! existing node, generation and solver lock formats.
//!
//! A build binds the inputs that affect the result. A record also binds
//! the observed evidence. A value-only reader can reuse a result when
//! the evidence changes and the value stays the same.

use std::collections::BTreeMap;
use std::fmt;

use crate::NodeId;

mod codec;
pub use codec::{Error, Value};

macro_rules! identity {
    ($name:ident, $domain:literal) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name([u8; 32]);

        impl $name {
            #[must_use]
            pub const fn from_bytes(bytes: [u8; 32]) -> Self {
                Self(bytes)
            }

            #[must_use]
            pub const fn as_bytes(&self) -> &[u8; 32] {
                &self.0
            }

            fn digest(body: &Value) -> Result<Self, Error> {
                Ok(Self::hash_bytes(&body.encode()?))
            }

            fn hash_bytes(bytes: &[u8]) -> Self {
                Self(blake3::derive_key(
                    concat!("elench derivation ", $domain, " v1"),
                    bytes,
                ))
            }
        }

        impl From<$name> for Value {
            fn from(id: $name) -> Self {
                Self::Bytes(id.0.to_vec())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", blake3::Hash::from_bytes(self.0))
            }
        }
    };
}

identity!(SpecId, "spec");
identity!(ValueId, "value");
identity!(BuildKey, "build");
identity!(RecordId, "record");
identity!(RevisionId, "revision");
identity!(LockId, "lock");

impl Value {
    pub fn id(&self) -> Result<ValueId, Error> {
        ValueId::digest(self)
    }
}

fn text(s: &str) -> Value {
    Value::Text(s.to_owned())
}

/// Pin the executable artifact and its declared environment separately
/// from the logical version supplied by the application.
#[derive(Clone, Debug)]
pub struct DerivationSpec {
    pub name: String,
    pub kind: String,
    pub version: String,
    pub interface: String,
    pub output_schema: String,
    pub implementation: ValueId,
    pub configuration: Value,
    pub environment: Value,
    pub runtime: String,
    pub dependency_policy: String,
    pub evaluator: String,
}

impl DerivationSpec {
    pub fn id(&self) -> Result<SpecId, Error> {
        SpecId::digest(&self.body())
    }

    /// Return the typed body used to encode this identity.
    #[must_use]
    pub fn body(&self) -> Value {
        Value::Array(vec![
            text(&self.name),
            text(&self.kind),
            text(&self.version),
            text(&self.interface),
            text(&self.output_schema),
            self.implementation.into(),
            self.configuration.clone(),
            self.environment.clone(),
            text(&self.runtime),
            text(&self.dependency_policy),
            text(&self.evaluator),
        ])
    }
}

/// A provenance read also consumes the producer's record identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadKind {
    Field,
    Membership,
    Output,
    Provenance,
    Observation,
}

/// Reference an earlier revision or an already identified input. Use a
/// node or record for a producer in the current transaction. The new
/// revision depends on these records and cannot be their own input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    Revision(RevisionId),
    Node(NodeId),
    Record(RecordId),
}

impl Observed {
    fn body(self) -> Value {
        let (tag, id) = match self {
            Self::Revision(id) => ("revision", id.into()),
            Self::Node(id) => ("node", Value::Bytes(id.as_bytes().to_vec())),
            Self::Record(id) => ("record", id.into()),
        };
        Value::Array(vec![text(tag), id])
    }
}

/// A missing field has no value ID. A present null has the ID of [`Value::Null`].
#[derive(Clone, Debug)]
pub struct InputRef {
    pub key: Value,
    pub kind: ReadKind,
    pub value: Option<ValueId>,
    /// Specify a position only when order is material.
    pub position: Option<u64>,
    pub observed: Observed,
    pub origin: String,
}

impl InputRef {
    fn material(&self) -> Value {
        let kind = match self.kind {
            ReadKind::Field => text("field"),
            ReadKind::Membership => text("membership"),
            ReadKind::Output => text("output"),
            ReadKind::Provenance => Value::Array(vec![text("provenance"), self.observed.body()]),
            ReadKind::Observation => text("observation"),
        };
        Value::Array(vec![
            self.key.clone(),
            kind,
            self.value.map_or(Value::Null, Value::from),
            self.position.map_or(Value::Null, Value::U64),
        ])
    }

    fn evidence(&self) -> Value {
        Value::Array(vec![
            self.material(),
            self.observed.body(),
            text(&self.origin),
        ])
    }
}

/// Supply the actual reads from one evaluation. Include arguments in the
/// logical output key when the same function has multiple instances.
#[derive(Clone, Debug)]
pub struct Build {
    pub spec: SpecId,
    pub output: Value,
    pub arguments: Value,
    pub inputs: Vec<InputRef>,
}

impl Build {
    pub fn key(&self) -> Result<BuildKey, Error> {
        BuildKey::digest(&self.body()?)
    }

    fn validate(&self) -> Result<(), Error> {
        if self.inputs.is_empty() {
            return Err(Error::EmptyManifest);
        }
        if self.inputs.iter().any(|item| {
            item.kind == ReadKind::Provenance && !matches!(item.observed, Observed::Record(_))
        }) {
            return Err(Error::MissingRecord);
        }
        Ok(())
    }

    /// Return the typed body used to encode this identity.
    pub fn body(&self) -> Result<Value, Error> {
        self.validate()?;
        Ok(Value::Array(vec![
            self.spec.into(),
            self.output.clone(),
            self.arguments.clone(),
            Value::Set(self.inputs.iter().map(InputRef::material).collect()),
        ]))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Executed,
    Reused(RecordId),
    EqualValue(RecordId),
    /// Bind the proposed value and the comparison result to the cutoff.
    SemanticCutoff {
        previous: RecordId,
        proposed: ValueId,
        comparison: ValueId,
    },
}

impl Decision {
    fn body(self) -> Value {
        match self {
            Self::Executed => text("executed"),
            Self::Reused(id) => Value::Array(vec![text("reused"), id.into()]),
            Self::EqualValue(id) => Value::Array(vec![text("equal"), id.into()]),
            Self::SemanticCutoff {
                previous,
                proposed,
                comparison,
            } => Value::Array(vec![
                text("semantic"),
                previous.into(),
                proposed.into(),
                comparison.into(),
            ]),
        }
    }
}

#[derive(Clone, Debug)]
pub struct BuildRecord {
    pub build: Build,
    pub value: ValueId,
    pub decision: Decision,
    /// Receipt digests in logical call order.
    pub receipts: Vec<ValueId>,
}

/// Canonical bytes and the identities computed from those exact bytes.
pub struct EncodedRecord {
    pub key: BuildKey,
    pub id: RecordId,
    pub build: Vec<u8>,
    pub record: Vec<u8>,
}

impl BuildRecord {
    pub fn id(&self) -> Result<RecordId, Error> {
        RecordId::digest(&self.body()?)
    }

    /// Return the typed body used to encode this identity.
    pub fn body(&self) -> Result<Value, Error> {
        Ok(Value::Array(vec![
            self.build.key()?.into(),
            self.value.into(),
            Value::Set(self.build.inputs.iter().map(InputRef::evidence).collect()),
            self.decision.body(),
            Value::Array(self.receipts.iter().copied().map(Value::from).collect()),
        ]))
    }
}

/// Each change binds its logical key to a new identity or a deletion.
/// The parent links to the selected history, including after rollback.
#[derive(Clone, Debug, Default)]
pub struct Revision {
    pub parent: Option<RevisionId>,
    pub sources: BTreeMap<String, Option<ValueId>>,
    pub definitions: BTreeMap<String, Option<SpecId>>,
    pub records: BTreeMap<String, Option<RecordId>>,
}

fn changes<T: Copy + Into<Value>>(map: &BTreeMap<String, Option<T>>) -> Value {
    Value::Map(
        map.iter()
            .map(|(key, id)| (key.clone(), id.map_or(Value::Null, Into::into)))
            .collect(),
    )
}

impl Revision {
    pub fn id(&self) -> Result<RevisionId, Error> {
        RevisionId::digest(&self.body())
    }

    /// Return the typed body used to encode this identity.
    #[must_use]
    pub fn body(&self) -> Value {
        Value::Array(vec![
            self.parent.map_or(Value::Null, Value::from),
            changes(&self.sources),
            changes(&self.definitions),
            changes(&self.records),
        ])
    }
}

impl LockId {
    /// Hash only the typed manifest body. The export layer supplies the
    /// schema and keeps the outer lock ID and execution receipts separate.
    pub fn of_manifest(body: &BTreeMap<String, Value>) -> Result<Self, Error> {
        Self::digest(&Value::Map(body.clone()))
    }
}

#[cfg(test)]
mod tests;
