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
