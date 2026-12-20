//! Declarative calculations for clients that cannot supply a Rust callback.
//! The formula is a private, versioned input of its output. A change to
//! the formula uses the same invalidation path as a change to a field.

use super::{Data, Edit, Key, LocalBatch, LocalEngine, LocalError, Value};
use serde::{Deserialize, Deserializer};
use serde_json::json;

use LocalError::Invalid;
type Result<T> = std::result::Result<T, LocalError>;

// The public field and document operations reject an empty document name.
pub(super) fn definition(output: &Key) -> Result<Key> {
    Ok(Key::field("", &serde_json::to_string(output)?, "formula"))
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

fn arithmetic(op: char, a: &Value, b: &Value) -> Result<Value> {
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
            } => batch
                .field(&document, &record, &field)?
                .or(default)
                .ok_or(Invalid("missing field")),
            Self::Output { name, arg } => batch
                .output(&Key::Output { name, arg })?
                .ok_or(Invalid("the referenced output is missing or stale")),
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
                            .ok_or(Invalid("missing field"))?;
                        arithmetic('+', &sum, &x)
                    })
            }
            Self::Select { condition, yes, no } => match condition.eval(batch)? {
                Value::Bool(true) => yes.eval(batch),
                Value::Bool(false) => no.eval(batch),
                _ => Err(Invalid("select requires a boolean condition")),
            },
            Self::Concat { left, right } => {
                let (Value::String(mut a), Value::String(b)) =
                    (left.eval(batch)?, right.eval(batch)?)
                else {
                    return Err(Invalid("concat requires strings"));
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

pub(super) fn calculate(batch: &mut LocalBatch, key: &Key) -> Result<Value> {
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

pub(super) fn define(engine: &mut LocalEngine, key: &Key, expr: Value) -> Result<Value> {
    if let Key::Output { name, .. } = key
        && engine.callback_name(name)
    {
        return Err(Invalid("the name belongs to a registered callback"));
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
            let result = calculate(&mut batch, key)?;
            batch.finish(result)?;
            processed.push(key.clone());
        } else {
            processed = batch.calculate(calculate)?;
            if !processed.contains(key) {
                return Err(Invalid("the output belongs to a different calculation"));
            }
        }
        engine.commit(batch)?;
    }
    Ok(
        json!({"generation":engine.head_generation(),"value":engine.get(key)?,"processed":processed}),
    )
}
