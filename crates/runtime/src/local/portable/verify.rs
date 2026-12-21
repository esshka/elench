//! Check the closed selection from leaves to roots. Never evaluate code here.
use super::super::{Data, Payload, SOURCE, derivation::guard};
use super::{
    Body, ContextManifestV1, ENCODING, Execution, FORMAT, INVALID, Key, Kind, LIMIT, LocalContext,
    LocalNode, NodeId, Result, Typed, array, bytes, formula, omissions, typed,
};
use elench_core::{
    Node, NodeKind,
    derivation::{Build, BuildRecord, Decision, InputRef, Observed, ReadKind, RecordId, SpecId},
};
use elench_store::bundle;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(super) struct Row {
    pub id: NodeId,
    pub timestamp: i64,
    pub payload: Payload,
    pub inputs: Vec<usize>,
    pub record: Option<RecordId>,
    pub spec: Option<SpecId>,
}

/// Verified bytes and evidence in dependency order. No database handle is retained.
pub struct VerifiedContext {
    pub(super) manifest: ContextManifestV1,
    pub(super) rows: Vec<Row>,
    pub(super) rendered: Vec<u8>,
}

impl VerifiedContext {
    #[must_use]
    pub fn manifest(&self) -> &ContextManifestV1 {
        &self.manifest
    }
    #[must_use]
    pub fn outputs(&self) -> usize {
        self.rows.iter().filter(|row| row.record.is_some()).count()
    }
    #[must_use]
    pub fn rendered(&self) -> &[u8] {
        &self.rendered
    }
}

/// Verify the canonical manifest, every object, all direct reads and the render.
/// Supply a known lock ID from a separate channel to check identity.
pub fn verify(path: impl AsRef<Path>, expected: Option<&str>) -> Result<VerifiedContext> {
    let (mut reader, raw) = bundle::Reader::open(path.as_ref())?;
    let manifest = decode(&raw, expected)?;
    let mut data = BTreeMap::new();
    for (id, info) in &manifest.body.objects {
        data.insert(id.clone(), reader.object(id, info.bytes)?);
    }
    reader.finish()?;
    checked(manifest, data)
}

pub(super) fn decode(raw: &[u8], expected: Option<&str>) -> Result<ContextManifestV1> {
    let manifest: ContextManifestV1 = serde_json::from_slice(raw)?;
    if serde_json::to_vec(&manifest)? != raw
        || expected.is_some_and(|s| s != manifest.id)
        || manifest.objects() > bundle::MAX_OBJECTS
        || manifest.body.identity()? != manifest.id
    {
        return Err(INVALID);
    }
    Ok(manifest)
}

pub(super) fn checked(
    manifest: ContextManifestV1,
    mut data: BTreeMap<String, Vec<u8>>,
) -> Result<VerifiedContext> {
    let rows = validate(&manifest, &data)?;
    let rendered = data.remove(&manifest.body.render).ok_or(INVALID)?;
    Ok(VerifiedContext {
        manifest,
        rows,
        rendered,
    })
}

pub fn replay(path: impl AsRef<Path>, expected: Option<&str>) -> Result<Vec<u8>> {
    Ok(verify(path, expected)?.rendered)
}

struct Objects<'a> {
    body: &'a Body,
    data: &'a BTreeMap<String, Vec<u8>>,
    used: BTreeSet<&'a str>,
    remaining: usize,
}
impl<'a> Objects<'a> {
    fn get(&mut self, id: &str, kind: Kind) -> Result<&'a [u8]> {
        let (key, blob) = self.body.objects.get_key_value(id).ok_or(INVALID)?;
        if blob.kind != kind {
            return Err(INVALID);
        }
        self.remaining = self.remaining.checked_sub(blob.bytes).ok_or(LIMIT)?;
        self.used.insert(key);
        Ok(self.data.get(id).ok_or(INVALID)?)
    }
}

pub(super) fn canonical_id(id: &str) -> Result<NodeId> {
    let parsed: NodeId = id.parse().map_err(|_| INVALID)?;
    if parsed.to_string() != id {
        return Err(INVALID);
    }
    Ok(parsed)
}

fn source(row: &Row) -> Result<InputRef> {
    let (kind, observed) = match row.payload.key {
        Key::Output { .. } => (
            ReadKind::Output,
            Observed::Record(row.record.ok_or(INVALID)?),
        ),
        Key::Field { .. } => (ReadKind::Field, Observed::Node(row.id)),
        Key::Rows { .. } => (ReadKind::Membership, Observed::Node(row.id)),
    };
    Ok(InputRef {
        key: Typed::Text(serde_json::to_string(&row.payload.key)?),
        kind,
        observed,
        value: match &row.payload.data {
            Data::Missing => None,
            Data::Value(v) => Some(typed(v).id()?),
        },
        position: None,
        origin: "tracked".into(),
    })
}

pub(super) fn decision(record: &[u8]) -> Result<Decision> {
    let raw = Typed::decode(record)?;
    let [_, _, _, decision, _] = array(&raw)?;
    if matches!(decision,Typed::Text(t) if t=="executed") {
        return Ok(Decision::Executed);
    }
    let [Typed::Text(tag), prior] = array(decision)? else {
        return Err(INVALID);
    };
    let prior = RecordId::from_bytes(*bytes(prior)?);
    match tag.as_str() {
        "reused" => Ok(Decision::Reused(prior)),
        "equal" => Ok(Decision::EqualValue(prior)),
        _ => Err(INVALID),
    }
}

fn check_spec(raw: &[u8], key: &Key, private: &Payload) -> Result<SpecId> {
    let spec = Typed::decode(raw)?;
    let [
        Typed::Text(name),
        Typed::Text(kind),
        Typed::Text(version),
        _,
        _,
        implementation,
        _,
        _,
        _,
        _,
        _,
    ] = array(&spec)?
    else {
        return Err(INVALID);
    };
    bytes(implementation)?;
    if version.is_empty() || kind.is_empty() {
        return Err(INVALID);
    }
    let id = SpecId::from_bytes(blake3::derive_key("elench derivation spec v1", raw));
    let Key::Output { name: output, .. } = key else {
        return Err(INVALID);
    };
    let Data::Value(value) = &private.data else {
        return Err(INVALID);
    };
    if private.key == formula::definition(key)? {
        if super::super::derivation::formula_definition(&serde_json::to_string(key)?, value)?
            .id()?
            != id
        {
            return Err(INVALID);
        }
    } else if name != output
        || private.key != guard(output)
        || value.as_str() != Some(id.to_string().as_str())
    {
        return Err(INVALID);
    }
    Ok(id)
}

fn execution(
    objects: &mut Objects<'_>,
    exec: &Execution,
    row: &mut Row,
    prior: &[Row],
) -> Result<()> {
    let record = objects.get(&exec.record, Kind::Record)?;
    let encoded = expected_record(row, prior, decision(record)?, |_| {
        Ok(objects.get(&exec.spec, Kind::Spec)?.to_vec())
    })?;
    if encoded.record != record || encoded.build != objects.get(&exec.build, Kind::Build)? {
        return Err(INVALID);
    }
    Ok(())
}

pub(super) fn expected_record(
    row: &mut Row,
    prior: &[Row],
    decision: Decision,
    spec_bytes: impl FnOnce(&Payload) -> Result<Vec<u8>>,
) -> Result<elench_core::derivation::EncodedRecord> {
    let Key::Output { arg, .. } = &row.payload.key else {
        return Err(INVALID);
    };
    let Data::Value(value) = &row.payload.data else {
        return Err(INVALID);
    };
    let mut private = None;
    let mut inputs = Vec::new();
    for &i in &row.inputs {
        let input = &prior[i];
        if formula::visible(&input.payload.key) {
            inputs.push(source(input)?);
        } else if private.replace(&input.payload).is_some() {
            return Err(INVALID);
        }
    }
    let private = private.ok_or(INVALID)?;
    let spec = check_spec(&spec_bytes(private)?, &row.payload.key, private)?;
    let build = Build {
        spec,
        output: Typed::Text(serde_json::to_string(&row.payload.key)?),
        arguments: arg.clone().map_or(Typed::Null, Typed::Text),
        inputs,
    };
    let encoded = BuildRecord {
        build,
        value: typed(value).id()?,
        decision,
        receipts: vec![],
    }
    .encode()?;
    row.spec = Some(spec);
    row.record = Some(encoded.id);
    Ok(encoded)
}

fn check_row(
    objects: &mut Objects<'_>,
    id: &str,
    inputs: Vec<usize>,
    prior: &[Row],
) -> Result<Row> {
    let evidence = objects.body.evidence.get(id).ok_or(INVALID)?;
    let data = objects.get(&evidence.node, Kind::Node)?;
    let node: Node = serde_json::from_slice(data)?;
    if node.id().to_string() != id || serde_json::to_vec(&node)? != data {
        return Err(INVALID);
    }
    let mut row = node_row(&node, inputs, evidence.execution.is_some())?;
    if let Some(exec) = &evidence.execution {
        execution(objects, exec, &mut row, prior)?;
    }
    Ok(row)
}

pub(super) fn node_row(node: &Node, inputs: Vec<usize>, derived: bool) -> Result<Row> {
    let payload: Payload = serde_json::from_str(&node.text)?;
    if serde_json::to_string(&payload)? != node.text {
        return Err(INVALID);
    }
    let row = Row {
        id: node.id(),
        timestamp: match node.kind {
            NodeKind::SourceFact { timestamp, .. } | NodeKind::DerivedMemory { timestamp, .. } => {
                timestamp
            }
            NodeKind::Rule { .. } => return Err(INVALID),
        },
        payload,
        inputs,
        record: None,
        spec: None,
    };
    match (&node.kind, derived, &row.payload.key) {
        (NodeKind::DerivedMemory { dirty: false, .. }, true, Key::Output { .. }) => {}
        (
            NodeKind::SourceFact { source, trust, .. },
            false,
            Key::Field { .. } | Key::Rows { .. },
        ) if source == SOURCE && trust.to_bits() == 1f64.to_bits() && row.inputs.is_empty() => {
            if matches!(row.payload.key, Key::Rows { .. }) {
                let Data::Value(v) = &row.payload.data else {
                    return Err(INVALID);
                };
                let keys: Vec<String> = serde_json::from_value(v.clone())?;
                if keys.windows(2).any(|w| w[0] >= w[1]) {
                    return Err(INVALID);
                }
            }
        }
        _ => return Err(INVALID),
    }
    Ok(row)
}

// Use an explicit stack. Each edge is checked once, including shared inputs.
fn resolve(objects: &mut Objects<'_>) -> Result<(Vec<Row>, BTreeMap<String, usize>)> {
    let body = objects.body;
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    let mut resolved = BTreeMap::new();
    let mut stack: Vec<_> = body.selected.iter().map(|id| (id, false)).collect();
    while let Some((id, finish)) = stack.pop() {
        if resolved.contains_key(id) {
            continue;
        }
        let evidence = body.evidence.get(id).ok_or(INVALID)?;
        if finish {
            let indices = evidence
                .inputs
                .iter()
                .map(|key| resolved.get(key).copied().ok_or(INVALID))
                .collect::<Result<_>>()?;
            let row = check_row(objects, id, indices, &rows)?;
            resolved.insert(id.clone(), rows.len());
            rows.push(row);
        } else {
            if !seen.insert(id) || evidence.inputs.windows(2).any(|w| w[0] >= w[1]) {
                return Err(INVALID);
            }
            stack.push((id, true));
            stack.extend(evidence.inputs.iter().map(|key| (key, false)));
        }
    }
    let unique: BTreeSet<_> = rows.iter().map(|r| &r.payload.key).collect();
    if unique.len() != body.evidence.len() || rows.len() != unique.len() {
        return Err(INVALID);
    }
    Ok((rows, resolved))
}

pub(super) fn validate(
    manifest: &ContextManifestV1,
    data: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<Row>> {
    let body = &manifest.body;
    let rev = &body.revision;
    if body.format != FORMAT
        || body.encoding != ENCODING
        || body.omissions != omissions()
        || rev.generation.is_some() != rev.id.is_some()
        || (rev.id.is_none() && (rev.parent.is_some() || !body.evidence.is_empty()))
    {
        return Err(INVALID);
    }
    for id in rev.id.iter().chain(&rev.parent).chain([&rev.registry]) {
        canonical_id(id)?;
    }
    let mut objects = Objects {
        body,
        data,
        used: BTreeSet::new(),
        remaining: bundle::MAX_BYTES,
    };
    let (rows, resolved) = resolve(&mut objects)?;
    let mut active_nodes = Vec::new();
    let mut unique = BTreeSet::new();
    for id in &body.selected {
        let row = &rows[*resolved.get(id).ok_or(INVALID)?];
        if !unique.insert(id) || !formula::visible(&row.payload.key) {
            return Err(INVALID);
        }
        let Data::Value(value) = &row.payload.data else {
            return Err(INVALID);
        };
        let manifest = row
            .inputs
            .iter()
            .map(|&i| &rows[i].payload.key)
            .filter(|k| formula::visible(k))
            .cloned()
            .collect();
        active_nodes.push(LocalNode {
            id: id.clone(),
            key: row.payload.key.clone(),
            value: value.clone(),
            manifest,
        });
    }
    let context = LocalContext {
        generation: rev.generation,
        active_nodes,
    };
    if serde_json::to_vec(&context)? != objects.get(&body.render, Kind::Render)?
        || objects.used.len() != body.objects.len()
    {
        return Err(INVALID);
    }
    Ok(rows)
}
