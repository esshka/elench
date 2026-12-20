use super::*;

const VECTORS: &str = include_str!("v1.tsv");

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn portable_vectors_and_every_truncated_prefix() {
    let mut valid = 0;
    let mut invalid = 0;
    for row in VECTORS.lines() {
        let [name, domain, raw, expected]: [&str; 4] =
            row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let bytes = unhex(raw);
        if domain == "invalid" {
            assert!(Value::decode(&bytes).is_err(), "{name}");
            invalid += 1;
            continue;
        }
        for n in 0..bytes.len() {
            assert!(Value::decode(&bytes[..n]).is_err(), "{name} at {n}");
        }
        let value = Value::decode(&bytes).unwrap();
        assert_eq!(value.encode().unwrap(), bytes, "{name}");
        let digest = match domain {
            "value" => value.id().unwrap().to_string(),
            "spec" => SpecId::digest(&value).unwrap().to_string(),
            "build" => BuildKey::digest(&value).unwrap().to_string(),
            "record" => RecordId::digest(&value).unwrap().to_string(),
            "revision" => RevisionId::digest(&value).unwrap().to_string(),
            "lock" => LockId::digest(&value).unwrap().to_string(),
            _ => panic!("unknown domain {domain}"),
        };
        assert_eq!(digest, expected, "{name}");
        valid += 1;
    }
    assert_eq!((valid, invalid), (64, 16));
}

fn golden(name: &str) -> &'static str {
    VECTORS
        .lines()
        .find(|row| row.split('\t').next() == Some(name))
        .unwrap()
        .rsplit('\t')
        .next()
        .unwrap()
}

fn spec() -> DerivationSpec {
    DerivationSpec {
        name: "total".into(),
        kind: "formula".into(),
        version: "1".into(),
        interface: "v1".into(),
        output_schema: "int".into(),
        implementation: Value::Bytes(b"mul@2".to_vec()).id().unwrap(),
        configuration: Value::Null,
        environment: Value::Null,
        runtime: "local".into(),
        dependency_policy: "direct".into(),
        evaluator: "1".into(),
    }
}

fn input(key: &str, value: i64) -> InputRef {
    InputRef {
        key: text(key),
        kind: ReadKind::Field,
        value: Some(Value::I64(value).id().unwrap()),
        position: None,
        observed: Observed::Revision(Revision::default().id().unwrap()),
        origin: "tracked".into(),
    }
}

fn record() -> BuildRecord {
    BuildRecord {
        build: Build {
            spec: spec().id().unwrap(),
            output: text("total"),
            arguments: Value::Array(vec![]),
            inputs: vec![input("price", 100)],
        },
        value: Value::I64(200).id().unwrap(),
        decision: Decision::Executed,
        receipts: vec![],
    }
}

#[test]
fn typed_pipeline_matches_the_independent_fixture() {
    let row = record();
    let build = &row.build;
    let price = build.inputs[0].value.unwrap();
    let root = Revision::default().id().unwrap();
    assert_eq!(spec().implementation.to_string(), golden("artifact"));
    assert_eq!(price.to_string(), golden("price"));
    assert_eq!(root.to_string(), golden("root"));
    assert_eq!(build.spec.to_string(), golden("spec"));
    assert_eq!(build.key().unwrap().to_string(), golden("build"));
    assert_eq!(row.value.to_string(), golden("total"));
    assert_eq!(row.id().unwrap().to_string(), golden("record"));
    let revision = Revision {
        parent: Some(root),
        sources: BTreeMap::from([("price".into(), Some(price))]),
        definitions: BTreeMap::from([("total".into(), Some(build.spec))]),
        records: BTreeMap::from([("total".into(), Some(row.id().unwrap()))]),
    };
    let id = revision.id().unwrap();
    assert_eq!(id.to_string(), golden("revision"));
    let body = BTreeMap::from([
        ("render".into(), Value::Bytes(b"200".to_vec())),
        ("revision".into(), id.into()),
    ]);
    assert_eq!(
        LockId::of_manifest(&body).unwrap().to_string(),
        golden("lock")
    );
    assert_ne!(
        LockId::of_manifest(&body).unwrap().as_bytes(),
        Value::Map(body).id().unwrap().as_bytes()
    );
}

#[test]
fn changing_the_artifact_alone_changes_the_build() {
    let mut changed = spec();
    let mut row = record();
    let old = row.build.key().unwrap();
    changed.implementation = Value::Bytes(b"mul@3".to_vec()).id().unwrap();
    row.build.spec = changed.id().unwrap();
    assert_ne!(row.build.key().unwrap(), old);
    let previous = row.build.spec;
    changed.configuration = Value::Bool(true);
    assert_ne!(changed.id().unwrap(), previous);
}

#[test]
fn equal_values_keep_their_identity_when_reads_change() {
    let mut row = record();
    row.build.inputs = vec![input("x", 7)];
    row.value = row.build.inputs[0].value.unwrap();
    let old = row.clone();
    row.build.inputs = vec![input("y", 7)];
    assert_eq!(old.value, row.value);
    assert_ne!(old.build.key().unwrap(), row.build.key().unwrap());
    assert_ne!(old.id().unwrap(), row.id().unwrap());

    let mut parent = record();
    parent.build.inputs[0].kind = ReadKind::Output;
    parent.build.inputs[0].value = Some(row.value);
    parent.build.inputs[0].observed = Observed::Record(old.id().unwrap());
    let initial = parent.clone();
    parent.build.inputs[0].observed = Observed::Record(row.id().unwrap());
    assert_eq!(parent.build.key().unwrap(), initial.build.key().unwrap());
    assert_ne!(parent.id().unwrap(), initial.id().unwrap());
    let fresh = parent.id().unwrap();
    parent.decision = Decision::Reused(initial.id().unwrap());
    assert_ne!(parent.id().unwrap(), fresh);
    parent.build.inputs[0].kind = ReadKind::Provenance;
    let before = parent.build.key().unwrap();
    parent.build.inputs[0].observed = Observed::Record(old.id().unwrap());
    assert_ne!(parent.build.key().unwrap(), before);
}

#[test]
fn read_sets_ignore_repetition_but_positions_and_receipts_have_order() {
    let mut row = record();
    row.build.inputs.push(input("units", 2));
    let before = row.id().unwrap();
    row.build.inputs.reverse();
    row.build.inputs.push(input("units", 2));
    assert_eq!(row.id().unwrap(), before);
    row.build.inputs[0].position = Some(1);
    assert_ne!(row.id().unwrap(), before);
    row.receipts = vec![
        Value::Bool(false).id().unwrap(),
        Value::Bool(true).id().unwrap(),
    ];
    let ordered = row.id().unwrap();
    row.receipts.reverse();
    assert_ne!(row.id().unwrap(), ordered);
}

#[test]
fn absence_null_and_missing_manifests_are_separate() {
    let mut build = record().build;
    build.inputs[0].value = None;
    let absent = build.key().unwrap();
    build.inputs[0].value = Some(Value::Null.id().unwrap());
    assert_ne!(build.key().unwrap(), absent);
    build.inputs.clear();
    assert_eq!(build.key(), Err(Error::EmptyManifest));
}

#[test]
fn a_parent_and_a_deletion_affect_the_revision() {
    let mut revision = Revision::default();
    let first = revision.id().unwrap();
    revision.parent = Some(first);
    let child = revision.id().unwrap();
    assert_ne!(child, first);
    revision.sources.insert("x".into(), None);
    assert_ne!(revision.id().unwrap(), child);
}

#[test]
fn reject_invalid_values_before_hashing() {
    for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(Value::F64(n).id(), Err(Error::NonFinite));
    }
    let pairs = [("x".into(), Value::Null), ("x".into(), Value::Bool(true))];
    assert_eq!(Value::map(pairs).unwrap_err(), Error::DuplicateKey);
    let nested = (0..65).fold(Value::Null, |v, _| Value::Array(vec![v]));
    assert_eq!(nested.id(), Err(Error::Limit));
    assert_ne!(
        Value::F64(0.0).id().unwrap(),
        Value::F64(-0.0).id().unwrap()
    );
    assert_ne!(Value::U64(1).id().unwrap(), Value::I64(1).id().unwrap());
}

#[test]
fn one_transaction_can_link_a_node_a_child_and_a_parent_before_commit() {
    let mut child = record();
    child.build.inputs[0].observed = Observed::Node(NodeId::from_bytes([7; 32]));
    let mut parent = record();
    parent.build.output = text("bill");
    parent.build.inputs[0].key = text("total");
    parent.build.inputs[0].kind = ReadKind::Provenance;
    assert_eq!(parent.id(), Err(Error::MissingRecord));
    parent.build.inputs[0].observed = Observed::Record(child.id().unwrap());
    parent.build.inputs[0].value = Some(child.value);
    let revision = Revision {
        records: BTreeMap::from([
            ("total".into(), Some(child.id().unwrap())),
            ("bill".into(), Some(parent.id().unwrap())),
        ]),
        ..Revision::default()
    };
    assert_ne!(revision.id().unwrap(), Revision::default().id().unwrap());
}

/// E01 isolates definition changes from graph traversal and cache behavior.
#[test]
fn definition_changes_rekey_every_instance() {
    use std::collections::BTreeSet;

    fn keys(spec: SpecId, count: u64) -> BTreeSet<BuildKey> {
        (0..count)
            .map(|arg| {
                Build {
                    spec,
                    output: Value::Array(vec![text("total"), Value::U64(arg)]),
                    arguments: Value::Array(vec![Value::U64(arg)]),
                    inputs: vec![input("price", 100)],
                }
                .key()
                .unwrap()
            })
            .collect()
    }

    let variants = [
        DerivationSpec {
            implementation: Value::Bytes(b"mul@3".to_vec()).id().unwrap(),
            ..spec()
        },
        DerivationSpec {
            version: "2".into(),
            ..spec()
        },
        DerivationSpec {
            configuration: Value::I64(3),
            ..spec()
        },
        DerivationSpec {
            environment: text("helper@2"),
            ..spec()
        },
        DerivationSpec {
            runtime: "local-2".into(),
            ..spec()
        },
        DerivationSpec {
            evaluator: "2".into(),
            ..spec()
        },
    ];
    for count in [1, 100, 1_000] {
        let original = keys(spec().id().unwrap(), count);
        assert_eq!(original.len(), usize::try_from(count).unwrap());
        assert_eq!(original, keys(spec().id().unwrap(), count));
        let mut seen = original;
        for changed in &variants {
            let new = keys(changed.id().unwrap(), count);
            assert_eq!(new.len(), usize::try_from(count).unwrap());
            assert!(seen.is_disjoint(&new));
            seen.extend(new);
        }
    }
}

#[test]
fn an_undeclared_multiplier_changes_the_output_without_changing_the_key() {
    let mut other = record();
    other.value = Value::I64(300).id().unwrap();
    assert_eq!(record().build.key().unwrap(), other.build.key().unwrap());
    assert_ne!(record().value, other.value);
    assert_ne!(record().id().unwrap(), other.id().unwrap());
}

#[test]
fn single_pass_commit_bytes_match_the_typed_bodies() {
    let mut row = record();
    let prev = row.id().unwrap();
    let mut other = row.build.inputs[0].clone();
    other.origin = "other".into();
    row.build.inputs.push(other.clone());
    row.build.inputs.push(other);
    row.build.inputs.push(input("a", 3));
    row.receipts = vec![row.value, row.value];
    for kind in [
        ReadKind::Field,
        ReadKind::Output,
        ReadKind::Observation,
        ReadKind::Membership,
        ReadKind::Provenance,
    ] {
        row.build.inputs[0].kind = kind;
        row.build.inputs[0].observed = Observed::Record(prev);
        row.build.inputs[0].value = None;
        row.build.inputs[0].position = Some(2);
        for decision in [
            Decision::Executed,
            Decision::Reused(prev),
            Decision::EqualValue(prev),
            Decision::SemanticCutoff {
                previous: prev,
                proposed: row.value,
                comparison: row.value,
            },
        ] {
            row.decision = decision;
            let encoded = row.encode().unwrap();
            assert_eq!(encoded.key, row.build.key().unwrap());
            assert_eq!(encoded.id, row.id().unwrap());
            assert_eq!(encoded.build, row.build.body().unwrap().encode().unwrap());
            assert_eq!(encoded.record, row.body().unwrap().encode().unwrap());
        }
    }
    let mut revision = Revision::default();
    revision.parent = Some(revision.id().unwrap());
    revision.sources.insert("x".into(), Some(row.value));
    revision
        .definitions
        .insert("a".into(), Some(row.build.spec));
    revision.records.insert("b".into(), None);
    revision.records.insert("c".into(), Some(prev));
    assert_eq!(
        revision.encode().unwrap(),
        (revision.id().unwrap(), revision.body().encode().unwrap())
    );
}
