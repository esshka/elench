//! Checks the arguments of a tool against its input schema. The Python server has the
//! same checks in the same order, so the two servers give the same text for a fault.
//!
//! Only the parts of JSON Schema that `tools.json` uses are here: `type`, `minimum`,
//! `items`, `properties`, `required`, and an object with no other field.

use serde_json::Value;

/// `path` is the place of `value` in the arguments: empty for the arguments, then
/// `facts[0].text`.
pub(crate) fn check(schema: &Value, value: &Value, path: &str) -> Result<(), String> {
    let name = if path.is_empty() {
        "the arguments".to_string()
    } else {
        format!("`{path}`")
    };
    let (permitted, kind) = match schema["type"].as_str() {
        Some("string") => (value.is_string(), "a string"),
        Some("boolean") => (value.is_boolean(), "a boolean"),
        // An integer is a JSON number with no fraction that an `i64` holds.
        Some("integer") => (value.as_i64().is_some(), "an integer"),
        Some("number") => (value.is_number(), "a number"),
        Some("array") => (value.is_array(), "an array"),
        Some("object") => (value.is_object(), "an object"),
        _ => (true, ""),
    };
    if !permitted {
        return Err(format!("{name} must be {kind}"));
    }
    if let (Some(minimum), Some(number)) = (schema["minimum"].as_i64(), value.as_i64())
        && number < minimum
    {
        return Err(format!("{name} must be {minimum} or more"));
    }
    if let Some(items) = value.as_array() {
        for (index, item) in items.iter().enumerate() {
            check(&schema["items"], item, &format!("{path}[{index}]"))?;
        }
    }
    let Some(fields) = value.as_object() else {
        return Ok(());
    };
    let join = |key: &str| {
        if path.is_empty() {
            key.to_string()
        } else {
            format!("{path}.{key}")
        }
    };
    let properties = &schema["properties"];
    if let Some(unknown) = fields.keys().find(|key| properties.get(key).is_none()) {
        return Err(format!("`{}` is not a field of this tool", join(unknown)));
    }
    let required: Vec<&str> = schema["required"]
        .as_array()
        .map(|keys| keys.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if let Some(missing) = required.iter().find(|key| !fields.contains_key(**key)) {
        return Err(format!("`{}` is necessary", join(missing)));
    }
    for (key, field) in fields {
        // A client can send `null` for a field that it does not set.
        if field.is_null() && !required.contains(&key.as_str()) {
            continue;
        }
        check(&properties[key], field, &join(key))?;
    }
    Ok(())
}
