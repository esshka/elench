//! The Python class `ApiCache`.

use std::sync::{Arc, Mutex};

use elench_runtime::report;
use elench_store::Store;
use pyo3::prelude::*;
use pyo3::types::PyTuple;

use crate::{BridgeError, runtime_error, to_python};

/// A file with the answers of the model calls. Give it to `Engine.with_http` to keep the
/// answers out of the engine store. Then the engines of one process share the answers,
/// and the answers stay when an engine store is erased.
#[pyclass(name = "ApiCache", module = "elench", frozen)]
pub(crate) struct PyApiCache {
    /// `None` after `close`.
    store: Mutex<Option<Arc<Store>>>,
    path: String,
}

impl PyApiCache {
    pub(crate) fn store(&self) -> Result<Arc<Store>, BridgeError> {
        let store = self.store.lock().map_err(runtime_error)?;
        store
            .clone()
            .ok_or_else(|| BridgeError::Runtime("the cache is closed".into()))
    }
}

#[pymethods]
impl PyApiCache {
    /// Opens the file, or makes it. One process can have a file open at a time.
    #[new]
    fn new(path: &str) -> PyResult<Self> {
        let store = Store::open(path).map_err(runtime_error)?;
        Ok(Self {
            store: Mutex::new(Some(Arc::new(store))),
            path: path.to_string(),
        })
    }

    /// The lookups since the file was opened, for all engines that use it: `hits` are
    /// model calls that were read from the file, `misses` are calls that were made.
    fn stats(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_python(py, &report::cache(self.store()?.cache_stats()))
    }

    /// Releases the file. An engine that uses the cache holds the file too: the file is
    /// free only after each such engine is closed. A second `close` does nothing.
    fn close(&self) -> PyResult<()> {
        *self.store.lock().map_err(runtime_error)? = None;
        Ok(())
    }

    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    #[pyo3(signature = (*_exception))]
    fn __exit__(&self, _exception: &Bound<'_, PyTuple>) -> PyResult<bool> {
        self.close()?;
        Ok(false)
    }

    fn __repr__(&self) -> String {
        format!("ApiCache({:?})", self.path)
    }
}
