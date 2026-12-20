//! Canonical values for the derivation format. All lengths count bytes or
//! entries and use little-endian u32. Scalar payloads use little-endian bits.

use std::collections::BTreeMap;
use thiserror::Error;

const HEADER: &[u8] = b"EL\x01";
const MAX_DEPTH: usize = 64;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("invalid or unsupported canonical encoding")]
    Invalid,
    #[error("a map key occurs more than once")]
    DuplicateKey,
    #[error("a map or set is out of order or contains duplicates")]
    Order,
    #[error("a floating-point value is not finite")]
    NonFinite,
    #[error("a length exceeds u32 or the depth exceeds 64")]
    Limit,
    #[error("a derivation needs at least one input")]
    EmptyManifest,
    #[error("a provenance read needs a producer record")]
    MissingRecord,
}

/// Typed values. Use [`Self::map`] when reading pairs from an external source.
/// Preserve the type of a number before conversion to a generic JSON value.
#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    I64(i64),
    U64(u64),
    F64(f64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Self>),
    Map(BTreeMap<String, Self>),
    /// Encoding sorts and removes duplicate items by their canonical bytes.
    Set(Vec<Self>),
}

fn length(out: &mut Vec<u8>, n: usize) -> Result<(), Error> {
    out.extend(u32::try_from(n).map_err(|_| Error::Limit)?.to_le_bytes());
    Ok(())
}

fn blob(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Error> {
    length(out, bytes.len())?;
    out.extend_from_slice(bytes);
    Ok(())
}

fn finite(value: f64) -> Result<f64, Error> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Error::NonFinite)
    }
}

impl Value {
    pub fn map(pairs: impl IntoIterator<Item = (String, Self)>) -> Result<Self, Error> {
        let mut keys = BTreeMap::new();
        for (key, value) in pairs {
            if keys.insert(key, value).is_some() {
                return Err(Error::DuplicateKey);
            }
        }
        Ok(Self::Map(keys))
    }

    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let mut bytes = HEADER.to_vec();
        self.write(&mut bytes, 0)?;
        Ok(bytes)
    }

    /// Reject noncanonical input. Never allocate from an unchecked length.
    pub fn decode(mut input: &[u8]) -> Result<Self, Error> {
        if take(&mut input, HEADER.len())? != HEADER {
            return Err(Error::Invalid);
        }
        let value = read(&mut input, 0)?;
        if !input.is_empty() {
            return Err(Error::Invalid);
        }
        Ok(value)
    }

    fn write(&self, out: &mut Vec<u8>, depth: usize) -> Result<(), Error> {
        if depth > MAX_DEPTH {
            return Err(Error::Limit);
        }
        match self {
            Self::Null => out.push(0),
            Self::Bool(b) => out.push(1 + u8::from(*b)),
            Self::I64(n) => {
                out.push(3);
                out.extend(n.to_le_bytes());
            }
            Self::U64(n) => {
                out.push(4);
                out.extend(n.to_le_bytes());
            }
            Self::F64(n) => {
                out.push(5);
                out.extend(finite(*n)?.to_le_bytes());
            }
            Self::Bytes(b) => {
                out.push(6);
                blob(out, b)?;
            }
            Self::Text(s) => {
                out.push(7);
                blob(out, s.as_bytes())?;
            }
            Self::Array(items) => {
                out.push(8);
                length(out, items.len())?;
                for item in items {
                    item.write(out, depth + 1)?;
                }
            }
            Self::Map(map) => {
                out.push(9);
                length(out, map.len())?;
                for (key, value) in map {
                    blob(out, key.as_bytes())?;
                    value.write(out, depth + 1)?;
                }
            }
            Self::Set(items) => {
                out.push(10);
                let mut entries = Vec::with_capacity(items.len());
                for item in items {
                    let mut entry = Vec::new();
                    item.write(&mut entry, depth + 1)?;
                    entries.push(entry);
                }
                entries.sort_unstable();
                entries.dedup();
                length(out, entries.len())?;
                for entry in entries {
                    out.extend(entry);
                }
            }
        }
        Ok(())
    }
}

fn take<'a>(input: &mut &'a [u8], count: usize) -> Result<&'a [u8], Error> {
    input.split_off(..count).ok_or(Error::Invalid)
}

fn fixed<const N: usize>(input: &mut &[u8]) -> Result<[u8; N], Error> {
    take(input, N)?.try_into().map_err(|_| Error::Invalid)
}

fn count(input: &mut &[u8]) -> Result<usize, Error> {
    Ok(u32::from_le_bytes(fixed(input)?) as usize)
}

fn bytes<'a>(input: &mut &'a [u8]) -> Result<&'a [u8], Error> {
    let len = count(input)?;
    take(input, len)
}

fn text(input: &mut &[u8]) -> Result<String, Error> {
    String::from_utf8(bytes(input)?.to_vec()).map_err(|_| Error::Invalid)
}

fn read(input: &mut &[u8], depth: usize) -> Result<Value, Error> {
    if depth > MAX_DEPTH {
        return Err(Error::Limit);
    }
    let [tag] = fixed(input)?;
    Ok(match tag {
        0 => Value::Null,
        1 | 2 => Value::Bool(tag == 2),
        3 => Value::I64(i64::from_le_bytes(fixed(input)?)),
        4 => Value::U64(u64::from_le_bytes(fixed(input)?)),
        5 => Value::F64(finite(f64::from_le_bytes(fixed(input)?))?),
        6 => Value::Bytes(bytes(input)?.to_vec()),
        7 => Value::Text(text(input)?),
        8 | 10 => {
            let mut items = Vec::new();
            let mut last = None;
            for _ in 0..count(input)? {
                let start = *input;
                items.push(read(input, depth + 1)?);
                if tag == 10 {
                    let raw = &start[..start.len() - input.len()];
                    if last.is_some_and(|prev| prev >= raw) {
                        return Err(Error::Order);
                    }
                    last = Some(raw);
                }
            }
            if tag == 8 {
                Value::Array(items)
            } else {
                Value::Set(items)
            }
        }
        9 => {
            let mut fields = BTreeMap::new();
            for _ in 0..count(input)? {
                let key = text(input)?;
                if fields
                    .last_key_value()
                    .is_some_and(|(last, _)| last >= &key)
                {
                    return Err(Error::Order);
                }
                fields.insert(key, read(input, depth + 1)?);
            }
            Value::Map(fields)
        }
        _ => return Err(Error::Invalid),
    })
}

// Use the same tags and depth limits as Value::write. A material read
// occurs once in the build set and once inside an evidence tuple.
fn array(out: &mut Vec<u8>, size: usize) -> Result<(), Error> {
    out.push(8);
    length(out, size)
}

fn digest(out: &mut Vec<u8>, id: &[u8; 32]) {
    out.extend([6, 32, 0, 0, 0]);
    out.extend_from_slice(id);
}

fn write_set(out: &mut Vec<u8>, mut items: Vec<Vec<u8>>) -> Result<(), Error> {
    items.sort_unstable();
    items.dedup();
    out.push(10);
    length(out, items.len())?;
    for item in items {
        out.extend(item);
    }
    Ok(())
}

// Avoid temporary arrays and cloned keys on the common local path.
// Other read kinds keep their general typed representation.
fn write_input(input: &super::InputRef, bytes: &mut Vec<u8>) -> Result<(), Error> {
    use super::ReadKind;
    let tag: &[u8] = match input.kind {
        ReadKind::Field => b"field",
        ReadKind::Membership => b"membership",
        ReadKind::Output => b"output",
        _ => return input.material().write(bytes, 3),
    };
    array(bytes, 4)?;
    input.key.write(bytes, 4)?;
    bytes.push(7);
    blob(bytes, tag)?;
    if let Some(id) = input.value {
        digest(bytes, id.as_bytes());
    } else {
        bytes.push(0);
    }
    if let Some(position) = input.position {
        Value::U64(position).write(bytes, 4)?;
    } else {
        bytes.push(0);
    }
    Ok(())
}

fn write_observed(input: super::Observed, out: &mut Vec<u8>) -> Result<(), Error> {
    use super::Observed;
    let (tag, id): (&[u8], _) = match &input {
        Observed::Node(id) => (b"node", id.as_bytes()),
        Observed::Record(id) => (b"record", id.as_bytes()),
        Observed::Revision(id) => (b"revision", id.as_bytes()),
    };
    array(out, 2)?;
    out.push(7);
    blob(out, tag)?;
    digest(out, id);
    Ok(())
}

impl super::BuildRecord {
    /// Encode a build and its evidence together for a durable commit.
    /// The two sets have independent sort and duplicate rules.
    pub fn encode(&self) -> Result<super::EncodedRecord, Error> {
        self.build.validate()?;
        let mut material = Vec::with_capacity(self.build.inputs.len());
        let mut evidence = Vec::with_capacity(self.build.inputs.len());
        for input in &self.build.inputs {
            let mut bytes = Vec::with_capacity(160);
            write_input(input, &mut bytes)?;
            let mut item = Vec::with_capacity(bytes.len() + 80);
            array(&mut item, 3)?;
            item.extend_from_slice(&bytes);
            write_observed(input.observed, &mut item)?;
            item.push(7);
            blob(&mut item, input.origin.as_bytes())?;
            evidence.push(item);
            material.push(bytes);
        }
        let mut build = Vec::with_capacity(128 + material.iter().map(Vec::len).sum::<usize>());
        build.extend(HEADER);
        array(&mut build, 4)?;
        digest(&mut build, self.build.spec.as_bytes());
        self.build.output.write(&mut build, 1)?;
        self.build.arguments.write(&mut build, 1)?;
        write_set(&mut build, material)?;
        let key = super::BuildKey::hash_bytes(&build);
        let mut record = Vec::with_capacity(128 + evidence.iter().map(Vec::len).sum::<usize>());
        record.extend(HEADER);
        array(&mut record, 5)?;
        digest(&mut record, key.as_bytes());
        digest(&mut record, self.value.as_bytes());
        write_set(&mut record, evidence)?;
        self.decision.body().write(&mut record, 1)?;
        array(&mut record, self.receipts.len())?;
        for receipt in &self.receipts {
            digest(&mut record, receipt.as_bytes());
        }
        let id = super::RecordId::hash_bytes(&record);
        Ok(super::EncodedRecord {
            key,
            id,
            build,
            record,
        })
    }
}

fn write_map<T>(
    out: &mut Vec<u8>,
    map: &BTreeMap<String, Option<T>>,
    id: fn(&T) -> &[u8; 32],
) -> Result<(), Error> {
    out.push(9);
    length(out, map.len())?;
    for (key, value) in map {
        blob(out, key.as_bytes())?;
        if let Some(value) = value {
            digest(out, id(value));
        } else {
            out.push(0);
        }
    }
    Ok(())
}

impl super::Revision {
    /// Encode directly from sorted change maps. No second typed map is necessary.
    pub fn encode(&self) -> Result<(super::RevisionId, Vec<u8>), Error> {
        let mut bytes = HEADER.to_vec();
        array(&mut bytes, 4)?;
        if let Some(parent) = self.parent {
            digest(&mut bytes, parent.as_bytes());
        } else {
            bytes.push(0);
        }
        write_map(&mut bytes, &self.sources, super::ValueId::as_bytes)?;
        write_map(&mut bytes, &self.definitions, super::SpecId::as_bytes)?;
        write_map(&mut bytes, &self.records, super::RecordId::as_bytes)?;
        Ok((super::RevisionId::hash_bytes(&bytes), bytes))
    }
}
