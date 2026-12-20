use elench_runtime::local::{Key, LocalBatch, LocalEngine, LocalError, Records};
use serde_json::{Value, json};

fn subtotal(batch: &mut LocalBatch, _: &Key) -> Result<Value, LocalError> {
    let mut number = |field| {
        batch
            .field("orders", "A", field)?
            .and_then(|v| v.as_u64())
            .ok_or(LocalError::Invalid("expected an unsigned integer"))
    };
    let total = number("price")?
        .checked_mul(number("units")?)
        .ok_or(LocalError::Invalid("subtotal overflow"))?;
    Ok(json!(total))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("orders.redb");
    let key = Key::output("subtotal", Some("A"));
    let mut engine = LocalEngine::open(&path)?;
    let records: Records = serde_json::from_value(json!({"A": {"price": 100, "units": 2}}))?;
    engine.ingest_document("orders", records)?;
    let mut batch = engine.batch();
    batch.begin(key.clone())?;
    let value = subtotal(&mut batch, &key)?;
    batch.finish(value)?;
    engine.commit(batch)?;
    assert_eq!(engine.get(&key)?, Some(json!(200)));
    drop(engine);

    let mut reader = LocalEngine::open_lazy(&path)?;
    let edits = [("price".to_owned(), json!(110))].into();
    let result = reader.patch_and_recompute("orders", "A", edits, subtotal)?;
    assert_eq!(result.processed, [key.clone()]);
    assert_eq!(reader.get(&key)?, Some(json!(220)));
    assert!(!reader.is_loaded());
    println!("Subtotal 200 -> 220");
    Ok(())
}
