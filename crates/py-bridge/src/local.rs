//! Python owns the callbacks. The runtime owns the transactional read scope.

use std::collections::BTreeMap;

use elench_runtime::local::portable;
use elench_runtime::local::{
    Key, LazyLocalEngine, LocalBatch, LocalEngine, LocalError, Records, SharedLocalEngine,
};
use elench_runtime::{replay::Receipt, selection};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use serde::Serialize;
use serde_json::Value;

use crate::{closed, from_python, to_python};

type Definition = (String, String, String, String, String);
fn python_spec(
    name: String,
    definition: Definition,
) -> PyResult<elench_core::derivation::DerivationSpec> {
    use elench_core::derivation::{DerivationSpec, Value as Typed};
    let (version, artifact, config, dependencies, runtime) = definition;
    let spec = DerivationSpec {
        name,
        kind: "python".into(),
        version,
        interface: "local-v1".into(),
        output_schema: "json".into(),
        implementation: Typed::Text(artifact).id().map_err(error)?,
        configuration: Typed::Text(config),
        environment: Typed::Text(dependencies),
        runtime,
        dependency_policy: "declared".into(),
        evaluator: "python-callback-v1".into(),
    };
    Ok(spec)
}

fn inspection_error(e: &LocalError) -> PyErr {
    error(portable::error_report(e))
}

fn error(err: impl std::fmt::Display) -> PyErr {
    PyRuntimeError::new_err(err.to_string())
}

fn result(py: Python<'_>, data: &impl Serialize) -> PyResult<Py<PyAny>> {
    let value = serde_json::to_value(data).map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
    to_python(py, &value)
}

fn lookup(py: Python<'_>, value: Option<Value>) -> PyResult<(bool, Py<PyAny>)> {
    Ok((
        value.is_some(),
        to_python(py, &value.unwrap_or(Value::Null))?,
    ))
}

/// The store of the MCP server: it is open only during a command.
#[pyclass(name = "_SharedLocal", module = "elench.elench")]
pub(crate) struct SharedLocal(SharedLocalEngine);

#[pymethods]
impl SharedLocal {
    #[new]
    #[pyo3(signature=(path,strict=false))]
    fn open(py: Python<'_>, path: &str, strict: bool) -> PyResult<Self> {
        Ok(Self(
            py.detach(|| SharedLocalEngine::open(path, strict))
                .map_err(error)?,
        ))
    }

    #[staticmethod]
    fn lock_tools(py: Python<'_>) -> PyResult<Py<PyAny>> {
        result(py, &portable::lock_tools())
    }

    fn run_command(
        &self,
        py: Python<'_>,
        operation: &str,
        arguments: &Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let args = from_python(py, arguments, "arguments")?;
        let value = py
            .detach(|| self.0.run_command(operation, args))
            .map_err(PyRuntimeError::new_err)?;
        to_python(py, &value)
    }
}

#[pyclass(name = "_Local", module = "elench.elench")]
pub(crate) struct Local(Option<LazyLocalEngine>);

impl Local {
    fn handle(&mut self) -> PyResult<&mut LazyLocalEngine> {
        Ok(self.0.as_mut().ok_or_else(closed)?)
    }

    fn engine(&mut self, py: Python<'_>) -> PyResult<&mut LocalEngine> {
        let handle = self.handle()?;
        py.detach(move || handle.load()).map_err(error)
    }
}

#[pymethods]
impl Local {
    #[new]
    #[pyo3(signature=(path,strict=false))]
    fn open(py: Python<'_>, path: &str, strict: bool) -> PyResult<Self> {
        Ok(Self(Some(
            py.detach(|| LocalEngine::open_lazy_with_mode(path, strict))
                .map_err(error)?,
        )))
    }

    #[staticmethod]
    fn convert(py: Python<'_>, source: &str, destination: &str) -> PyResult<()> {
        py.detach(|| elench_store::Store::convert(source, destination))
            .map_err(error)
    }

    fn register(&mut self, name: String, definition: Definition) -> PyResult<()> {
        let spec = python_spec(name, definition)?;
        self.handle()?.register_definition(spec).map_err(error)
    }

    #[staticmethod]
    fn spec_id(name: String, definition: Definition) -> PyResult<String> {
        Ok(python_spec(name, definition)?
            .id()
            .map_err(error)?
            .to_string())
    }

    #[staticmethod]
    fn inspect_lock(
        py: Python<'_>,
        path: &str,
        expected: Option<&str>,
        redact: bool,
    ) -> PyResult<Py<PyAny>> {
        let report = py
            .detach(|| {
                portable::verify(path, expected)
                    .map(|lock| if redact { lock.redact() } else { lock.report() })
            })
            .map_err(|e| inspection_error(&e))?;
        to_python(py, &report)
    }

    #[staticmethod]
    fn why(
        py: Python<'_>,
        path: &str,
        name: &str,
        arg: Option<&str>,
        expected: Option<&str>,
        before: Option<&str>,
    ) -> PyResult<Py<PyAny>> {
        let report = py
            .detach(|| {
                let old = before.map(|p| portable::verify(p, None)).transpose()?;
                portable::verify(path, expected)?.why(&Key::output(name, arg), old.as_ref())
            })
            .map_err(|e| inspection_error(&e))?;
        to_python(py, &report)
    }

    fn why_dirty(&mut self, py: Python<'_>, name: &str, arg: Option<&str>) -> PyResult<Py<PyAny>> {
        let db = self.handle()?;
        let report = py
            .detach(|| db.why_dirty(&Key::output(name, arg)))
            .map_err(|e| inspection_error(&e))?;
        to_python(py, &report)
    }

    fn capture_selection(&mut self, py: Python<'_>, path: &str, scope: &str) -> PyResult<String> {
        let db = self.handle()?;
        py.detach(|| match scope {
            "decision" => db.load()?.capture_decision(path),
            "full" => db.load()?.capture_selection(path),
            _ => Err(LocalError::Invalid("unsupported scope")),
        })
        .map_err(|e| inspection_error(&e))
    }

    #[staticmethod]
    fn selection(
        py: Python<'_>,
        path: &str,
        expected: Option<&str>,
        op: &str,
    ) -> PyResult<Py<PyAny>> {
        let bundle = py
            .detach(|| selection::open(path, expected))
            .map_err(|e| inspection_error(&e))?;
        if op == "redact" {
            return to_python(py, &bundle.redact());
        }
        if op == "verify" {
            return to_python(
                py,
                &serde_json::json!({"id":bundle.id(),"decision_only":bundle.decision_only(),"status":"pass"}),
            );
        }
        let bytes = py
            .detach(|| match op {
                "replay" => Ok(bundle.replay().to_vec()),
                "decision" => bundle.rebuild(selection::Scope::Decision),
                "full" => bundle.rebuild(selection::Scope::Full),
                _ => Err(LocalError::Invalid("unsupported scope")),
            })
            .map_err(|e| inspection_error(&e))?;
        Ok(pyo3::types::PyBytes::new(py, &bytes).into_any().unbind())
    }

    #[staticmethod]
    fn diff_selection(py: Python<'_>, a: &str, b: &str) -> PyResult<Py<PyAny>> {
        let report = py
            .detach(|| -> Result<_, LocalError> {
                Ok(selection::open(a, None)?.diff(&selection::open(b, None)?))
            })
            .map_err(|e| inspection_error(&e))?;
        to_python(py, &report)
    }

    #[staticmethod]
    fn receipt(
        py: Python<'_>,
        path: &str,
        id: &str,
        other: Option<(String, String)>,
    ) -> PyResult<Py<PyAny>> {
        let report = py.detach(|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .build()
                .map_err(error)?;
            let read = |p: &str, expected: &str| {
                rt.block_on(Receipt::replay(p, expected))
                    .map_err(|_| inspection_error(&LocalError::Invalid("invalid task receipt")))
            };
            let task = read(path, id)?;
            Ok::<_, PyErr>(if let Some((p, expected)) = other {
                task.diff(&read(&p, &expected)?)
            } else {
                task.report()
            })
        })?;
        to_python(py, &report)
    }

    fn capture_context(
        &mut self,
        py: Python<'_>,
        path: &str,
        keys: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<String> {
        let keys: Option<Vec<Key>> = keys.map(|v| from_python(py, v, "keys")).transpose()?;
        let engine = self.handle()?;
        Ok(py
            .detach(|| engine.capture_context(path, keys.as_deref()))
            .map_err(error)?
            .id()
            .into())
    }

    #[staticmethod]
    fn verify(py: Python<'_>, path: &str, expected: Option<&str>) -> PyResult<String> {
        Ok(py
            .detach(|| portable::verify(path, expected))
            .map_err(|e| inspection_error(&e))?
            .manifest()
            .id()
            .into())
    }

    #[staticmethod]
    fn replay(py: Python<'_>, path: &str, expected: Option<&str>) -> PyResult<Py<PyAny>> {
        let bytes = py
            .detach(|| portable::replay(path, expected))
            .map_err(|e| inspection_error(&e))?;
        to_python(py, &serde_json::from_slice(&bytes).map_err(error)?)
    }

    #[staticmethod]
    fn diff(py: Python<'_>, before: &str, after: &str) -> PyResult<Py<PyAny>> {
        let left = py
            .detach(|| portable::verify(before, None))
            .map_err(|e| inspection_error(&e))?;
        let right = py
            .detach(|| portable::verify(after, None))
            .map_err(|e| inspection_error(&e))?;
        result(py, &left.diff(&right))
    }

    fn check_current(
        &mut self,
        py: Python<'_>,
        path: &str,
        expected: Option<&str>,
    ) -> PyResult<Py<PyAny>> {
        let db = self.handle()?;
        let report = py
            .detach(|| portable::verify(path, expected)?.current_report(db))
            .map_err(|e| inspection_error(&e))?;
        to_python(py, &report)
    }

    #[staticmethod]
    fn rebuild(
        py: Python<'_>,
        path: &str,
        expected: Option<&str>,
        evaluate: &Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let lock = py
            .detach(|| portable::verify(path, expected))
            .map_err(|e| inspection_error(&e))?;
        let mut failure = None;
        let raw = lock.rebuild_with(|id, batch, key| {
            let Key::Output { name, arg } = key else {
                return Err(LocalError::InvalidStore);
            };
            let call = || -> PyResult<_> {
                let scope = Bound::new(py, Batch(Some(batch)))?;
                let value = evaluate.call1((id.to_string(), &scope, name, arg))?;
                let data: Value = from_python(py, &value, "rebuilt result")?;
                let batch = scope.try_borrow_mut()?.0.take().ok_or_else(closed)?;
                Ok((batch, data))
            };
            call().map_err(|e| {
                failure = Some(e);
                LocalError::Invalid("callback error")
            })
        });
        if let Some(e) = failure {
            return Err(e);
        }
        to_python(
            py,
            &serde_json::from_slice(&raw.map_err(|e| inspection_error(&e))?).map_err(error)?,
        )
    }

    fn sync_definitions(&mut self, py: Python<'_>) -> PyResult<Option<u64>> {
        let handle = self.handle()?;
        py.detach(|| handle.sync_definitions()).map_err(error)
    }

    fn record_id(&mut self, name: &str, arg: Option<&str>) -> PyResult<Option<String>> {
        self.handle()?
            .record_id(&Key::output(name, arg))
            .map(|record| record.map(|v| v.to_string()))
            .map_err(error)
    }

    fn ingest(&mut self, py: Python<'_>, documents: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let docs: BTreeMap<String, Records> = from_python(py, documents, "documents")?;
        let engine = self.engine(py)?;
        let changes = py.detach(|| engine.ingest_documents(docs)).map_err(error)?;
        result(py, &changes)
    }

    fn patch_many(
        &mut self,
        py: Python<'_>,
        document: &str,
        records: &Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let records: Records = from_python(py, records, "records")?;
        let engine = self.handle()?;
        let changes = py
            .detach(|| engine.patch_many(document, records))
            .map_err(error)?;
        result(py, &changes)
    }

    fn prepare_patch(
        &mut self,
        py: Python<'_>,
        document: &str,
        records: &Bound<'_, PyAny>,
    ) -> PyResult<(Batch, Py<PyAny>)> {
        let records: Records = from_python(py, records, "records")?;
        let engine = self.handle()?;
        let (batch, changed) = py
            .detach(|| engine.prepare_patch(document, records))
            .map_err(error)?;
        Ok((Batch(Some(batch)), result(py, &changed)?))
    }

    fn batch(&mut self, py: Python<'_>) -> PyResult<Batch> {
        let engine = self.engine(py)?;
        Ok(Batch(Some(py.detach(|| engine.batch()))))
    }

    fn commit(&mut self, py: Python<'_>, mut batch: PyRefMut<'_, Batch>) -> PyResult<Option<u64>> {
        let batch = batch.0.take().ok_or_else(closed)?;
        let engine = self.handle()?;
        py.detach(|| engine.commit(batch)).map_err(error)
    }

    fn get(
        &mut self,
        py: Python<'_>,
        name: &str,
        arg: Option<&str>,
        allow_dirty_miss: bool,
    ) -> PyResult<(bool, Py<PyAny>)> {
        match self.handle()?.get(&Key::output(name, arg)) {
            Err(LocalError::Dirty) if allow_dirty_miss => lookup(py, None),
            value => lookup(py, value.map_err(error)?),
        }
    }

    fn field(
        &mut self,
        py: Python<'_>,
        doc: &str,
        row: &str,
        field: &str,
    ) -> PyResult<(bool, Py<PyAny>)> {
        lookup(
            py,
            self.handle()?
                .get(&Key::field(doc, row, field))
                .map_err(error)?,
        )
    }

    fn keys(&mut self, py: Python<'_>, doc: &str) -> PyResult<Py<PyAny>> {
        let value = self.handle()?.get(&Key::rows(doc)).map_err(error)?;
        to_python(py, &value.unwrap_or_else(|| Value::Array(vec![])))
    }

    fn manifest(&mut self, py: Python<'_>, name: &str, arg: Option<&str>) -> PyResult<Py<PyAny>> {
        result(
            py,
            &self
                .handle()?
                .manifest(&Key::output(name, arg))
                .map_err(error)?,
        )
    }

    fn dirty(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        result(py, &self.engine(py)?.dirty().map_err(error)?)
    }

    fn head_generation(&mut self) -> PyResult<Option<u64>> {
        Ok(self.handle()?.head_generation())
    }

    fn rollback(&mut self, py: Python<'_>, generation: u64) -> PyResult<()> {
        let engine = self.engine(py)?;
        py.detach(|| engine.rollback(generation)).map_err(error)
    }

    fn build_context_lock(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let engine = self.engine(py)?;
        let lock = py.detach(|| engine.build_context_lock()).map_err(error)?;
        result(py, &lock)
    }

    fn is_loaded(&mut self) -> PyResult<bool> {
        Ok(self.handle()?.is_loaded())
    }

    fn load(&mut self, py: Python<'_>) -> PyResult<()> {
        self.engine(py)?;
        Ok(())
    }

    fn close(&mut self, py: Python<'_>) {
        let engine = self.0.take();
        py.detach(|| drop(engine));
    }
}

#[pyclass(name = "_Archive", module = "elench.elench")]
pub(crate) struct Archive(Option<portable::SharedLocks>);

#[pymethods]
impl Archive {
    #[new]
    fn open(py: Python<'_>, path: &str) -> PyResult<Self> {
        Ok(Self(Some(
            py.detach(|| portable::SharedLocks::open(path))
                .map_err(error)?,
        )))
    }

    fn save(
        &mut self,
        py: Python<'_>,
        mut db: PyRefMut<'_, Local>,
        keys: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let keys: Option<Vec<Key>> = keys.map(|v| from_python(py, v, "keys")).transpose()?;
        let archive = self.0.as_mut().ok_or_else(closed)?;
        let handle = db.handle()?;
        let (lock, added) = py
            .detach(|| archive.save(handle, keys.as_deref()))
            .map_err(error)?;
        result(py, &serde_json::json!({"id":lock.id(),"added":added}))
    }

    fn export(&self, py: Python<'_>, id: &str, path: &str) -> PyResult<()> {
        let archive = self.0.as_ref().ok_or_else(closed)?;
        py.detach(|| archive.export(id, path)).map_err(error)
    }

    fn close(&mut self, py: Python<'_>) {
        let archive = self.0.take();
        py.detach(|| drop(archive));
    }
}

#[pyclass(name = "_Batch", module = "elench.elench")]
struct Batch(Option<LocalBatch>);

impl Batch {
    fn inner(&mut self) -> PyResult<&mut LocalBatch> {
        Ok(self.0.as_mut().ok_or_else(closed)?)
    }
}

#[pymethods]
impl Batch {
    fn field(
        &mut self,
        py: Python<'_>,
        doc: &str,
        row: &str,
        field: &str,
    ) -> PyResult<(bool, Py<PyAny>)> {
        lookup(py, self.inner()?.field(doc, row, field).map_err(error)?)
    }

    fn keys(&mut self, doc: &str) -> PyResult<Vec<String>> {
        self.inner()?.keys(doc).map_err(error)
    }

    fn output(
        &mut self,
        py: Python<'_>,
        name: &str,
        arg: Option<&str>,
    ) -> PyResult<(bool, Py<PyAny>)> {
        lookup(
            py,
            self.inner()?
                .output(&Key::output(name, arg))
                .map_err(error)?,
        )
    }

    fn next_recompute(
        &mut self,
        py: Python<'_>,
    ) -> PyResult<Option<(String, Option<String>, bool)>> {
        let batch = self.inner()?;
        match py.detach(|| batch.next_recompute()).map_err(error)? {
            Some((Key::Output { name, arg }, needed)) => Ok(Some((name, arg, needed))),
            Some(_) => Err(error(LocalError::InvalidStore)),
            None => Ok(None),
        }
    }

    fn begin(&mut self, name: &str, arg: Option<&str>) -> PyResult<()> {
        self.inner()?.begin(Key::output(name, arg)).map_err(error)
    }

    fn finish(&mut self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let value = from_python(py, value, "calculation result")?;
        self.inner()?.finish(value).map_err(error)?;
        Ok(())
    }
}
