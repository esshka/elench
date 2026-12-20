//! Python owns the callbacks. The runtime owns the transactional read scope.

use std::collections::BTreeMap;

use elench_runtime::local::{Key, LazyLocalEngine, LocalBatch, LocalEngine, LocalError, Records};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use serde::Serialize;
use serde_json::Value;

use crate::{closed, from_python, to_python};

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

    fn register(
        &mut self,
        name: String,
        definition: (String, String, String, String, String),
    ) -> PyResult<()> {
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
        self.handle()?.register_definition(spec).map_err(error)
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

    fn run_command(
        &mut self,
        py: Python<'_>,
        operation: &str,
        arguments: &Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let args = from_python(py, arguments, "arguments")?;
        let handle = self.handle()?;
        let value = py
            .detach(|| handle.run_command(operation, args))
            .map_err(error)?;
        to_python(py, &value)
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
