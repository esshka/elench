//! Declarative calculations for clients that cannot supply a Rust callback.
//! The formula is a private, versioned input of its output. A change to
//! the formula uses the same invalidation path as a change to a field.

use super::{Data, Edit, Key, LazyLocalEngine, LocalBatch, LocalEngine, LocalError, Value};
use serde::{Deserialize, Deserializer};
use serde_json::json;

use LocalError::Invalid;
type Result<T> = std::result::Result<T, LocalError>;

// The public field and document operations reject an empty document name.
pub(super) fn definition(output: &Key) -> Result<Key> {
    Ok(Key::field("", &serde_json::to_string(output)?, "formula"))
}

/// A rule is a formula with the blank `{"var":"arg"}` in it. It has no value of its own.
fn rule(name: &str) -> Key {
    Key::field("", name, "rule")
}

pub(super) fn is_rule(state: &super::State, name: &str) -> bool {
    state.current.get(&rule(name)).is_some()
}

pub(super) fn rules(engine: &LocalEngine) -> Result<Vec<Value>> {
    let mut found = Vec::new();
    for key in engine.state.current.document_fields("") {
        if let Key::Field { record, field, .. } = &key
            && field == "rule"
        {
            found.push((record.clone(), engine.get(&key)?));
        }
    }
    found.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(found
        .into_iter()
        .map(|(name, formula)| json!({"name":name,"formula":formula}))
        .collect())
}

/// Put `arg` in each blank. The result is an ordinary formula, so a lock of the output
/// does not need the rule. A literal and a default are data: they stay as is.
fn bind(expr: &mut Value, arg: &str) -> bool {
    let Value::Object(fields) = expr else {
        return false;
    };
    let mut bound = false;
    for (name, value) in fields.iter_mut() {
        match name.as_str() {
            "record" | "arg" if *value == json!({"var":"arg"}) => {
                *value = arg.into();
                bound = true;
            }
            "left" | "right" | "condition" | "yes" | "no" => bound |= bind(value, arg),
            _ => {}
        }
    }
    bound
}

fn bound(rule: &Value, arg: &str) -> Value {
    let mut expr = rule.clone();
    bind(&mut expr, arg);
    expr
}

/// The formula as a read from the store gives it. The JSON reader can change the last digit
/// of a decimal number, so only two values that the store gave can be compared.
fn stored(expr: &Value) -> Result<Value> {
    Ok(serde_json::from_str(&expr.to_string())?)
}

pub(super) fn visible(key: &Key) -> bool {
    !matches!(key, Key::Field { document, .. } if document.is_empty())
}

// A supplied JSON null is a valid default.
fn present<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Expr {
    Field {
        document: String,
        record: String,
        field: String,
        #[serde(default, deserialize_with = "present")]
        default: Option<Value>,
    },
    Output {
        name: String,
        arg: Option<String>,
    },
    Count {
        document: String,
    },
    SumField {
        document: String,
        field: String,
    },
    Literal {
        value: Value,
    },
    Add {
        left: Box<Self>,
        right: Box<Self>,
    },
    Subtract {
        left: Box<Self>,
        right: Box<Self>,
    },
    Multiply {
        left: Box<Self>,
        right: Box<Self>,
    },
    Divide {
        left: Box<Self>,
        right: Box<Self>,
    },
    Concat {
        left: Box<Self>,
        right: Box<Self>,
    },
    Select {
        condition: Box<Self>,
        yes: Box<Self>,
        no: Box<Self>,
    },
}

/// The value of an output that needs an absent field. An operation gives it back as it
/// is, as a spreadsheet does with `#REF!`. Thus a removed record stops no other output.
const MISSING: &str = "elench:missing";

fn lack(document: &str, record: &str, field: &str) -> Value {
    json!({(MISSING): Key::field(document, record, field)})
}

/// The absent field, if `value` is the marker.
pub(super) fn missing(value: &Value) -> Option<&Value> {
    value.as_object().filter(|map| map.len() == 1)?.get(MISSING)
}

fn arithmetic(op: char, a: &Value, b: &Value) -> Result<Value> {
    if let Some(gap) = [a, b].into_iter().find(|v| missing(v).is_some()) {
        return Ok(gap.clone());
    }
    if [a, b].iter().any(|v| v.is_u64() && !v.is_i64()) {
        return Err(Invalid("integer outside the signed 64-bit range"));
    }
    if op != '/'
        && let (Some(a), Some(b)) = (a.as_i64(), b.as_i64())
    {
        let result = match op {
            '+' => a.checked_add(b),
            '-' => a.checked_sub(b),
            _ => a.checked_mul(b),
        };
        return result.map(Value::from).ok_or(Invalid("integer overflow"));
    }
    let (Some(a), Some(b)) = (a.as_f64(), b.as_f64()) else {
        return Err(Invalid("arithmetic requires numbers"));
    };
    let result = match op {
        '+' => a + b,
        '-' => a - b,
        '*' => a * b,
        _ if b == 0.0 => return Err(Invalid("division by zero")),
        _ => a / b,
    };
    serde_json::Number::from_f64(result)
        .map(Value::Number)
        .ok_or(Invalid("number out of range"))
}

impl Expr {
    fn eval(self, batch: &mut LocalBatch) -> Result<Value> {
        match self {
            Self::Literal { value } => Ok(value),
            Self::Field {
                document,
                record,
                field,
                default,
            } => Ok(batch
                .field(&document, &record, &field)?
                .or(default)
                .unwrap_or_else(|| lack(&document, &record, &field))),
            Self::Output { name, arg } => {
                let key = Key::Output { name, arg };
                batch.output(&key)?.ok_or_else(|| {
                    batch.wanted = Some(key);
                    Invalid("the referenced output is missing or stale")
                })
            }
            Self::Count { document } => Ok(json!(batch.keys(&document)?.len())),
            Self::SumField { document, field } => {
                if field.is_empty() {
                    return Err(Invalid("empty field"));
                }
                batch
                    .keys(&document)?
                    .into_iter()
                    .try_fold(json!(0), |sum, row| {
                        let x = batch
                            .field(&document, &row, &field)?
                            .unwrap_or_else(|| lack(&document, &row, &field));
                        arithmetic('+', &sum, &x)
                    })
            }
            Self::Select { condition, yes, no } => match condition.eval(batch)? {
                Value::Bool(true) => yes.eval(batch),
                Value::Bool(false) => no.eval(batch),
                gap if missing(&gap).is_some() => Ok(gap),
                _ => Err(Invalid("select requires a boolean condition")),
            },
            Self::Concat { left, right } => {
                let (mut a, b) = match (left.eval(batch)?, right.eval(batch)?) {
                    (Value::String(a), Value::String(b)) => (a, b),
                    (gap, _) | (_, gap) if missing(&gap).is_some() => return Ok(gap),
                    _ => return Err(Invalid("concat requires strings")),
                };
                if a.len().saturating_add(b.len()) > 1_048_576 {
                    return Err(Invalid("concat result exceeds 1 MiB"));
                }
                a.push_str(&b);
                Ok(Value::String(a))
            }
            Self::Add { left, right } => arithmetic('+', &left.eval(batch)?, &right.eval(batch)?),
            Self::Subtract { left, right } => {
                arithmetic('-', &left.eval(batch)?, &right.eval(batch)?)
            }
            Self::Multiply { left, right } => {
                arithmetic('*', &left.eval(batch)?, &right.eval(batch)?)
            }
            Self::Divide { left, right } => {
                arithmetic('/', &left.eval(batch)?, &right.eval(batch)?)
            }
        }
    }
}

fn evaluate(batch: &mut LocalBatch, key: &Key) -> Result<Value> {
    let Data::Value(formula) = batch.read(definition(key)?, Data::Missing)? else {
        return Err(Invalid(
            "no saved formula for this output. Recompute it in the application",
        ));
    };
    let expr: Expr = serde_json::from_value(formula)?;
    let value = expr.eval(batch)?;
    if batch.input_count() < 2 {
        return Err(Invalid(
            "a formula must read a field, a collection or an output",
        ));
    }
    Ok(value)
}

/// Calculate the open output. If its formula reads an output that is stale, or that has
/// only a rule, that output comes first and the formula starts again. Thus a long chain of
/// outputs does not use the call stack.
pub(super) fn calculate(batch: &mut LocalBatch, key: &Key) -> Result<Value> {
    run(batch, key, false)
}

/// With `define`, a saved output that loses its value is an error. If not, an incorrect
/// field name in a formula is not an error.
fn run(batch: &mut LocalBatch, key: &Key, define: bool) -> Result<Value> {
    let mut waiting = Vec::new();
    let mut current = key.clone();
    loop {
        let value = match evaluate(batch, &current) {
            Ok(value) => value,
            Err(error) => {
                let Some(next) = batch.wanted.take() else {
                    return Err(error);
                };
                if !prepare(batch, &next)? {
                    return Err(error);
                }
                batch.begin(next.clone())?;
                waiting.push(std::mem::replace(&mut current, next));
                continue;
            }
        };
        if define
            && missing(&value).is_some()
            && batch
                .peek(&current)?
                .is_some_and(|before| missing(&before).is_none())
        {
            return Err(Invalid("missing field"));
        }
        let Some(reader) = waiting.pop() else {
            return Ok(value);
        };
        batch.finish(value)?;
        batch.restart();
        current = reader;
    }
}

/// Make sure that an output has a saved formula. Return false if it has no formula and
/// no rule.
fn prepare(batch: &mut LocalBatch, key: &Key) -> Result<bool> {
    let saved = definition(key)?;
    if batch.peek(&saved)?.is_some() {
        return Ok(true);
    }
    let Key::Output {
        name,
        arg: Some(arg),
    } = key
    else {
        return Ok(false);
    };
    // An output of an application callback has a value and no formula.
    if batch.peek(key)?.is_some() {
        return Ok(false);
    }
    let Some(rule) = batch.peek(&rule(name))? else {
        return Ok(false);
    };
    batch.write(&saved, bound(&rule, arg))?;
    Ok(true)
}

/// Read an output. The first read of an output of a rule calculates it and saves it.
pub(super) fn get(engine: &mut LazyLocalEngine, key: &Key) -> Result<Option<Value>> {
    let value = engine.get(key)?;
    let Key::Output { name, arg: Some(_) } = key else {
        return Ok(value);
    };
    if value.is_some() || engine.get(&rule(name))?.is_none() {
        return Ok(value);
    }
    let engine = engine.load()?;
    // A different output that is stale does not stop this one.
    let mut batch = engine.batch();
    prepare(&mut batch, key)?;
    batch.begin(key.clone())?;
    let value = calculate(&mut batch, key)?;
    if missing(&value).is_none() {
        batch.finish(value.clone())?;
        engine.commit(batch)?;
    }
    Ok(Some(value))
}

fn define_rule(engine: &mut LocalEngine, name: &str, expr: Value) -> Result<Value> {
    // Reject a bad operation here, not at the first read of an output.
    serde_json::from_value::<Expr>(bound(&expr, "A"))?;
    let old = engine.get(&rule(name))?;
    let next = stored(&expr)?;
    if engine.state.graph.has_pending_outputs() {
        return Err(LocalError::Dirty);
    }
    let mut processed = Vec::new();
    if old.as_ref() != Some(&next) {
        let edit = |key, value| Edit {
            key,
            value,
            resolved: None,
        };
        let mut edits = Vec::new();
        for key in engine.state.current.output_keys() {
            // An output with a different formula keeps it.
            if let (
                Some(old),
                Key::Output {
                    name: output,
                    arg: Some(arg),
                },
            ) = (&old, &key)
                && output == name
                && engine.get(&definition(&key)?)? == Some(stored(&bound(old, arg))?)
            {
                edits.push(edit(definition(&key)?, bound(&next, arg)));
            }
        }
        edits.push(edit(rule(name), expr));
        let (mut batch, _) = LocalBatch::with_edits(engine, edits, true)?;
        processed = batch.calculate(|batch, key| run(batch, key, true))?;
        engine.commit(batch)?;
    }
    Ok(json!({"generation":engine.head_generation(),"value":null,"processed":processed}))
}

pub(super) fn define(engine: &mut LocalEngine, key: &Key, expr: Value) -> Result<Value> {
    if let Key::Output { name, arg } = key {
        if engine.callback_name(name) {
            return Err(Invalid("the name belongs to a registered callback"));
        }
        if arg.is_none() && bind(&mut expr.clone(), "") {
            return define_rule(engine, name, expr);
        }
    }
    let guard = definition(key)?;
    let old = engine.get(&guard)?;
    if engine.state.graph.has_pending_outputs() {
        return Err(LocalError::Dirty);
    }
    let mut processed = Vec::new();
    if old.as_ref() != Some(&expr) {
        let edit = Edit {
            key: guard,
            value: expr,
            resolved: None,
        };
        let (mut batch, _) = LocalBatch::with_edits(engine, vec![edit], true)?;
        if old.is_none() {
            batch.begin(key.clone())?;
            let result = run(&mut batch, key, true)?;
            if missing(&result).is_some() {
                return Err(Invalid("missing field"));
            }
            batch.finish(result)?;
            processed.push(key.clone());
        } else {
            processed = batch.calculate(|batch, output| {
                let value = run(batch, output, true)?;
                if output == key && missing(&value).is_some() {
                    return Err(Invalid("missing field"));
                }
                Ok(value)
            })?;
            if !processed.contains(key) {
                return Err(Invalid("the output belongs to a different calculation"));
            }
        }
        engine.commit(batch)?;
    }
    let value = engine.get(key)?;
    if value.as_ref().and_then(missing).is_some() {
        return Err(Invalid("missing field"));
    }
    Ok(json!({"generation":engine.head_generation(),"value":value,"processed":processed}))
}

#[cfg(test)]
mod tests;
