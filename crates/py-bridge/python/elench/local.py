"""Local structured memory. Only application code can define a calculation."""

from functools import wraps
from pathlib import Path
from threading import RLock, get_ident

from . import documents, identity
from .elench import _Archive, _Local


class LockArchive:
    """Share immutable object payloads in a separate local file."""

    def __init__(self, path):
        self._archive = _Archive(str(path))

    def __enter__(self):
        return self

    def __exit__(self, *_exc):
        self.close()

    def close(self):
        self._archive.close()

    def export(self, lock_id, path):
        """Write a verified standalone bundle to a new directory."""
        self._archive.export(lock_id, str(path))


class Record:
    """A lazy view of one record. Use indexing for names that match a method."""

    def __init__(self, ctx, document, record):
        self._ctx = ctx
        self._document = document
        self._record = record

    def get(self, name, default=None):
        found, value = self._ctx._field(self._document, self._record, name)
        return value if found else default

    def __getitem__(self, name):
        found, value = self._ctx._field(self._document, self._record, name)
        if not found:
            raise KeyError(name)
        return value

    def __getattr__(self, name):
        try:
            return self[name]
        except KeyError as exc:
            raise AttributeError(name) from exc


class ReadContext:
    """Reads from this context become direct inputs of one result."""

    def __init__(self, engine, batch):
        self._engine = engine
        self._batch = batch
        self._thread = get_ident()

    def _check(self):
        if get_ident() != self._thread or self._engine._scope is not self:
            raise RuntimeError("the read scope is not active")

    def _field(self, document, record, field):
        self._check()
        return self._batch.field(document, record, field)

    def record(self, document, record):
        self._check()
        return Record(self, document, record)

    def keys(self, document):
        self._check()
        return self._batch.keys(document)

    def output(self, name, arg=None):
        self._check()
        return self._engine._evaluate(self._batch, name, arg)


class _RebuildContext(ReadContext):
    def output(self, name, arg=None):
        self._check()
        found, value = self._batch.output(name, arg)
        if not found:
            raise RuntimeError("rebuild requested an unrecorded output")
        return value


def _exclusive(method=None, *, verify=False):
    if method is None:
        return lambda fn: _exclusive(fn, verify=verify)

    @wraps(method)
    def call(self, *args, **kwargs):
        with self._lock:
            if self._scope is not None:
                raise RuntimeError("use the read context inside a calculation")
            if self._strict and verify:
                self._check_definitions()
            return method(self, *args, **kwargs)

    return call


class LocalEngine:
    """An offline Elench store. Register functions again after opening the file."""

    def __init__(self, store_path, strict=False):
        self._store = _Local(str(Path(store_path)), strict)
        self._lock = RLock()
        self._functions = {}
        self._strict = strict
        self._definitions = {}
        self._scope = None

    def __enter__(self):
        return self

    def __exit__(self, *_exc):
        self.close()

    @_exclusive
    def is_loaded(self):
        """Return True when the full graph is in memory."""
        return self._store.is_loaded()

    @_exclusive
    def load(self):
        """Load and check the full graph now. Small patches can run without this step."""
        self._store.load()

    @_exclusive
    def close(self):
        self._store.close()
        self._functions.clear()
        self._definitions.clear()

    @_exclusive(verify=True)
    def ingest_many(self, snapshots):
        """Replace the named documents in one atomic generation."""
        if not isinstance(snapshots, dict) or not all(isinstance(k, str) and k for k in snapshots):
            raise ValueError("expected a mapping from document names to record lists")
        return self._store.ingest({name: documents.normalize(rows) for name, rows in snapshots.items()})

    def ingest(self, name, records):
        return self.ingest_many({name: records})

    def patch(self, document, record, fields, *, recompute=False):
        """Set fields of an existing record. None stores a JSON null."""
        return self.patch_many(document, {record: fields}, recompute=recompute)

    @_exclusive(verify=True)
    def patch_many(self, document, updates, *, recompute=False):
        """Commit edits and optionally refresh all dirty outputs in the same generation."""
        if not isinstance(document, str) or not document or not isinstance(updates, dict):
            raise ValueError("expected a document name and a mapping of updates")
        for record, fields in updates.items():
            if not isinstance(record, str) or not record or not isinstance(fields, dict) or not fields:
                raise ValueError("expected a nonempty string id and a nonempty field mapping")
            if not all(isinstance(k, str) and k and k != "id" for k in fields):
                raise ValueError("expected nonempty field names other than id")
        if not recompute:
            return self._store.patch_many(document, updates)
        batch, changed = self._store.prepare_patch(document, updates)
        return {**self._refresh(batch), "changed": changed, "dirty": []}

    def ingest_document(self, path, *, name=None):
        """Use the file stem as its logical name unless the caller supplies a name."""
        return self.ingest(Path(path).stem if name is None else name, documents.load(path))

    @staticmethod
    def convert(source, destination):
        """Copy a closed 0.2 file into a new strict file. Keep the original file."""
        _Local.convert(str(Path(source)), str(Path(destination)))

    def _check_definitions(self):
        for name, parameters in self._definitions.items():
            self._store.register(name, identity.describe(self._functions[name], *parameters))

    @_exclusive(verify=True)
    def sync_definitions(self):
        """Commit changed definitions. Refresh dirty results before reading them."""
        return self._store.sync_definitions()

    @_exclusive(verify=True)
    def capture_context(self, path, *, keys=None):
        """Save a local selection with all inputs in a new directory. Return the lock ID."""
        return self._store.capture_context(str(path), keys)

    @_exclusive(verify=True)
    def save_context(self, archive, *, keys=None):
        """Return the lock ID and the new object count and payload size."""
        return archive._archive.save(self._store, keys)

    @staticmethod
    def inspect_lock(path, *, expect=None, redact=False):
        """Verify the local lock. Set redact to return only counts and a summary ID."""
        return _Local.inspect_lock(str(path), expect, redact)

    @staticmethod
    def why(path, name, arg=None, *, expect=None, before=None):
        """Show direct reads and a changed dependency path from an optional baseline."""
        return _Local.why(str(path), name, arg, expect, None if before is None else str(before))

    @_exclusive(verify=True)
    def why_dirty(self, name, arg=None):
        """Follow dirty outputs to the first dirty dependency."""
        return self._store.why_dirty(name, arg)

    @_exclusive(verify=True)
    def capture_selection(self, path, *, scope):
        """Capture the solver decision or the full local selection."""
        return self._store.capture_selection(str(path), scope)

    @staticmethod
    def inspect_selection(path, *, expect=None, redact=False):
        return _Local.selection(str(path), expect, "redact" if redact else "verify")

    @staticmethod
    def replay_selection(path, *, expect=None):
        """Return the exact rendered bytes."""
        return _Local.selection(str(path), expect, "replay")

    @staticmethod
    def rebuild_selection(path, *, scope, expect=None):
        """Rebuild decision or full scope with the built-in evaluators."""
        if scope not in ("decision", "full"):
            raise ValueError("unsupported scope")
        return _Local.selection(str(path), expect, scope)

    @staticmethod
    def diff_selection(before, after):
        return _Local.diff_selection(str(before), str(after))

    @staticmethod
    def replay_receipt(path, *, expect):
        """Return the saved task outcome. A recorded failure has its own status."""
        return _Local.receipt(str(path), expect, None)

    @staticmethod
    def diff_receipts(before, after, *, before_id, after_id):
        return _Local.receipt(str(before), before_id, (str(after), after_id))

    @staticmethod
    def verify(path, *, expect=None):
        """Check all required objects and return the verified ID."""
        return _Local.verify(str(path), expect)

    @staticmethod
    def replay(path, *, expect=None):
        """Read verified JSON without calling any function."""
        return _Local.replay(str(path), expect)

    @staticmethod
    def diff(before, after):
        """Compare two verified local selections."""
        return _Local.diff(str(before), str(after))

    @_exclusive(verify=True)
    def check_current(self, path, *, expect=None):
        """Compare the saved selection with the current strict revision."""
        return self._store.check_current(str(path), expect)

    @_exclusive
    def rebuild(self, path, *, expect=None):
        """Recompute from frozen inputs. Approve only trusted functions on this engine."""
        def evaluate(spec_id, batch, name, arg):
            function = self._functions.get(name)
            if name not in self._definitions:
                raise RuntimeError("unsupported callback rebuild")

            def check():
                definition = identity.describe(function, *self._definitions[name])
                if _Local.spec_id(name, definition) != spec_id:
                    raise RuntimeError("unsupported callback rebuild")

            check()
            self._scope = _RebuildContext(self, batch)
            try:
                value = function(self._scope) if arg is None else function(self._scope, arg)
                check()
                return value
            finally:
                self._scope = None

        return _Local.rebuild(str(path), expect, evaluate)

    @_exclusive
    def record_id(self, name, arg=None):
        """Return the last recorded execution ID, including a dirty result."""
        return self._store.record_id(name, arg)

    @_exclusive
    def derived(self, function=None, *, version=None, config=None, dependencies=None):
        """Register a calculation. Strict mode requires a version and explicit synchronization."""
        if function is None:
            return lambda fn: self.derived(fn, version=version, config=config, dependencies=dependencies)
        name = function.__name__
        if name in self._functions:
            raise ValueError(f"duplicate calculation {name}")
        if self._strict:
            parameters = version, config, dependencies
            self._store.register(name, identity.describe(function, *parameters))
            self._definitions[name] = parameters
        elif any(item is not None for item in (version, config, dependencies)):
            raise ValueError("versioned calculations require strict=True")
        self._functions[name] = function

        @wraps(function)
        def calculate(arg=None):
            return self.compute(name, arg)

        return calculate

    def _evaluate(self, batch, name, arg):
        found, value = batch.output(name, arg)
        if found:
            return value
        self._calculate(batch, name, arg, started=False)
        # Use the stored JSON representation on the first read and on a cache hit.
        return batch.output(name, arg)[1]

    def _calculate(self, batch, name, arg, *, started):
        if name not in self._functions:
            raise KeyError(f"register calculation {name!r} before computing it")
        if not started:
            batch.begin(name, arg)
        parent = self._scope
        self._scope = ReadContext(self, batch)
        try:
            function = self._functions[name]
            result = function(self._scope) if arg is None else function(self._scope, arg)
            if self._strict:
                self._check_definitions()
            batch.finish(result)
        finally:
            self._scope = parent

    @_exclusive(verify=True)
    def compute(self, name, arg=None):
        """Calculate a missing or dirty output and its required inputs."""
        found, value = self._store.get(name, arg, True)
        if found:
            return value
        batch = self._store.batch()
        value = self._evaluate(batch, name, arg)
        self._store.commit(batch)
        return value

    @_exclusive(verify=True)
    def recompute_dirty(self):
        """Refresh dirty outputs in dependency order. Commit only after all succeed."""
        return self._refresh(self._store.batch())

    def _refresh(self, batch):
        processed = []
        while (step := batch.next_recompute()) is not None:
            name, arg, needed = step
            if needed:
                self._calculate(batch, name, arg, started=True)
            processed.append({"kind": "output", "name": name, "arg": arg})
        return {"generation": self._store.commit(batch), "processed": processed}

    @_exclusive(verify=True)
    def get(self, name, arg=None):
        """Read a current output without running any application code."""
        found, value = self._store.get(name, arg, False)
        if not found:
            raise KeyError((name, arg))
        return value

    @_exclusive
    def field(self, document, record, field, default=None):
        found, value = self._store.field(document, record, field)
        return value if found else default

    @_exclusive
    def keys(self, document):
        return self._store.keys(document)

    @_exclusive
    def manifest(self, name, arg=None):
        return self._store.manifest(name, arg)

    @_exclusive(verify=True)
    def build_context_lock(self):
        return self._store.build_context_lock()

    @_exclusive
    def dirty_derived(self):
        return self._store.dirty()

    @_exclusive
    def head_generation(self):
        return self._store.head_generation()

    @_exclusive
    def rollback(self, generation):
        return self._store.rollback(generation)
