//! The name and the value of a local node, as a person reads them.

use elench_core::Node;
use serde_json::Value;

use super::notes::DOCUMENT;
use super::{Data, Key, Payload, formula, links};

pub(crate) struct Label {
    /// `fact`, `conclusion`, `list` (the record IDs of a document) or `formula`.
    pub kind: &'static str,
    pub title: String,
    /// The document, the record and the field of a fact.
    pub cell: Option<[String; 3]>,
    pub text: String,
    /// The value is absent: a removed field, or an output that needs one.
    pub absent: bool,
}

fn output(name: &str, arg: Option<&str>) -> String {
    arg.map_or_else(|| name.into(), |arg| format!("{name}({arg})"))
}

fn title(key: &Key) -> (&'static str, String) {
    match key {
        // The document with no name has the saved formulas.
        Key::Field {
            document, record, ..
        } if document.is_empty() => {
            let title = match serde_json::from_str(record) {
                Ok(Key::Output { name, arg }) => output(&name, arg.as_deref()),
                _ => record.clone(),
            };
            ("formula", title)
        }
        Key::Field {
            document,
            record,
            field,
        } => ("fact", format!("{document} / {record} / {field}")),
        Key::Rows { document } => ("list", document.clone()),
        Key::Output { name, arg } => ("conclusion", output(name, arg.as_deref())),
    }
}

/// The name of a value for a person, for example `orders / A / price` or `bill(A)`.
pub(crate) fn name_of(key: &Key) -> String {
    title(key).1
}

/// A name in a formula. With other characters than these, it could look like an operation.
fn name(text: &str) -> String {
    let is_plain = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    if !text.is_empty() && text.chars().all(is_plain) {
        text.into()
    } else {
        Value::from(text).to_string()
    }
}

/// The formula as a person writes it, and how strongly its last operation binds. `None` for
/// a value that is not a formula.
fn math(expr: &Value) -> Option<(String, u8)> {
    const WHOLE: u8 = 3;
    let word = |key: &str| match &expr[key] {
        Value::String(text) => Some(name(text)),
        // The blank of a rule.
        blank => (blank["var"] == "arg").then(|| "{arg}".into()),
    };
    let part = |key: &str| math(&expr[key]);
    let infix = |sign: &str, level: u8| {
        let ((left, a), (right, b)) = (part("left")?, part("right")?);
        let wrap = |text, is_open| if is_open { format!("({text})") } else { text };
        // `a - (b - c)` is not `a - b - c`.
        let is_open = b < level || (b == level && matches!(sign, "-" | "÷"));
        let is_mixed = b == level && sign == "×" && expr["right"]["op"] == "divide";
        let (left, right) = (wrap(left, a < level), wrap(right, is_open || is_mixed));
        Some((format!("{left} {sign} {right}"), level))
    };
    let text = match expr["op"].as_str()? {
        "add" => return infix("+", 1),
        "subtract" => return infix("-", 1),
        "multiply" => return infix("×", 2),
        "divide" => return infix("÷", 2),
        "concat" => return infix("&", 0),
        "literal" => expr.get("value")?.to_string(),
        "field" => {
            let cell = [word("document")?, word("record")?, word("field")?].join(".");
            match expr.get("default") {
                Some(default) => format!("({cell} or {default})"),
                None => cell,
            }
        }
        "output" if expr["arg"].is_null() => word("name")?,
        "output" => format!("{}({})", word("name")?, word("arg")?),
        "count" => format!("count({})", word("document")?),
        "sum_field" => format!("sum({}.{})", word("document")?, word("field")?),
        "select" => {
            let [condition, yes, no] = [part("condition")?.0, part("yes")?.0, part("no")?.0];
            format!("if({condition}, {yes}, {no})")
        }
        _ => return None,
    };
    Some((text, WHOLE))
}

/// `None` for a node that no local engine wrote.
pub(crate) fn label(node: &Node) -> Option<Label> {
    let Payload { key, data } = serde_json::from_str(&node.text).ok()?;
    let (kind, title_text) = title(&key);
    let (text, absent) = match &data {
        Data::Missing => ("removed".into(), true),
        Data::Value(value) => {
            if let Some(gap) = formula::missing(value) {
                let gap = serde_json::from_value(gap.clone()).ok();
                let gap = gap.map_or_else(String::new, |key: Key| title(&key).1);
                (format!("needs {gap}"), true)
            } else {
                let text = match value {
                    _ if kind == "formula" => math(value).map(|(text, _)| text),
                    Value::String(text) => Some(text.clone()),
                    Value::Array(_) if matches!(&key, Key::Field { document, field, .. } if document == DOCUMENT && field == "uses") =>
                    {
                        let sources: Vec<String> = links::parse(value)
                            .iter()
                            .map(|link| name_of(&link.source))
                            .collect();
                        Some(sources.join(", ")).filter(|text| !text.is_empty())
                    }
                    Value::Array(records) if kind == "list" => {
                        let records: Vec<&str> = records.iter().filter_map(Value::as_str).collect();
                        Some(records.join(", "))
                    }
                    _ => None,
                };
                (text.unwrap_or_else(|| value.to_string()), false)
            }
        }
    };
    let cell = match key {
        Key::Field {
            document,
            record,
            field,
        } if kind == "fact" => Some([document, record, field]),
        _ => None,
    };
    Some(Label {
        kind,
        title: title_text,
        cell,
        text,
        absent,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn op(op: &str, left: &Value, right: &Value) -> Value {
        json!({ "op": op, "left": left, "right": right })
    }

    #[test]
    fn a_formula_reads_as_math() {
        let text = |expr: &Value| math(expr).map(|(text, _)| text);
        let show = |expr: &Value| text(expr).unwrap();
        let number = |value: i64| json!({ "op": "literal", "value": value });
        let (a, b, c) = (&number(1), &number(2), &number(3));

        assert_eq!(show(&op("add", &op("multiply", a, b), c)), "1 × 2 + 3");
        assert_eq!(show(&op("multiply", &op("add", a, b), c)), "(1 + 2) × 3");
        assert_eq!(show(&op("add", a, &op("add", b, c))), "1 + 2 + 3");
        assert_eq!(show(&op("subtract", &op("subtract", a, b), c)), "1 - 2 - 3");
        assert_eq!(show(&op("subtract", a, &op("add", b, c))), "1 - (2 + 3)");
        assert_eq!(show(&op("divide", a, &op("multiply", b, c))), "1 ÷ (2 × 3)");
        assert_eq!(show(&op("multiply", a, &op("divide", b, c))), "1 × (2 ÷ 3)");

        let field = json!({"op":"field","document":"orders","record":"A 1","field":"unit-price"});
        assert_eq!(show(&field), r#"orders."A 1".unit-price"#);
        let field = json!({"op":"field","document":"orders","record":{"var":"arg"},"field":"fee","default":null});
        assert_eq!(show(&field), "(orders.{arg}.fee or null)");
        let output = json!({"op":"output","name":"total","arg":"{arg}"});
        assert_eq!(show(&output), r#"total("{arg}")"#);
        let sum = json!({"op":"sum_field","document":"orders","field":"fee"});
        let count = json!({"op":"count","document":"orders"});
        assert_eq!(
            show(&op("divide", &sum, &count)),
            "sum(orders.fee) ÷ count(orders)"
        );
        let join = op(
            "concat",
            &json!({"op":"literal","value":"a"}),
            &json!({"op":"output","name":"b"}),
        );
        let choice =
            json!({"op":"select","condition":{"op":"literal","value":true},"yes":join,"no":a});
        assert_eq!(show(&choice), r#"if(true, "a" & b, 1)"#);

        assert_eq!(text(&json!({"op":"new","left":1})), None);
        assert_eq!(text(&op("add", a, &json!(2))), None);
    }
}
