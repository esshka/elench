//! Offline operations on a local context. Never load an imported evaluator.
use elench_runtime::local::{
    Key, LazyLocalEngine, LocalEngine, LocalError,
    portable::{self, VerifiedContext},
};
use elench_runtime::selection::{self, Scope, Source};
use elench_store::StoreError;
use serde_json::{Value, json};
use std::{
    env,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

const HELP: &str = "elench lock create --store STORE --out NEW_DIR [--select JSON_KEYS]
elench lock create --trace [--scope decision|full] --store STORE --out NEW_DIR
elench lock verify|replay|inspect --trace BUNDLE [--expect ID]
elench lock rebuild --scope decision|full BUNDLE [--expect ID]
elench lock save --trace --store STORE --archive FILE
elench lock export --trace --archive FILE --expect ID --out NEW_DIR
elench lock save --store STORE --archive FILE [--select JSON_KEYS]
elench lock export --archive FILE --expect ID --out NEW_DIR
elench lock verify BUNDLE [--expect ID]
elench lock replay BUNDLE [--expect ID]
elench lock rebuild BUNDLE [--expect ID]
elench lock diff BEFORE AFTER
elench lock check-current BUNDLE --store STORE [--expect ID]
BUNDLE is a directory or its context.lock file. All commands run offline.";
const USAGE: LocalError = LocalError::Invalid("invalid arguments, see elench --help");
type Result<T> = std::result::Result<T, LocalError>;

#[derive(Default)]
struct Args {
    paths: Vec<PathBuf>,
    trace: bool,
    scope: Option<Scope>,
    store: Option<PathBuf>,
    archive: Option<PathBuf>,
    out: Option<PathBuf>,
    expected: Option<String>,
    keys: Option<Vec<Key>>,
}

impl Args {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut options = Self::default();
        while let Some(item) = args.next() {
            let mut take = || args.next().ok_or(USAGE);
            match item.as_str() {
                "--trace" if !options.trace => options.trace = true,
                "--scope" if options.scope.is_none() => {
                    options.scope = Some(match take()?.as_str() {
                        "decision" => Scope::Decision,
                        "full" => Scope::Full,
                        _ => return Err(USAGE),
                    });
                }
                "--archive" if options.archive.is_none() => options.archive = Some(take()?.into()),
                "--store" if options.store.is_none() => options.store = Some(take()?.into()),
                "--out" | "--output" if options.out.is_none() => options.out = Some(take()?.into()),
                "--select" if options.keys.is_none() => {
                    options.keys = Some(serde_json::from_str(&take()?)?);
                }
                "--expect" if options.expected.is_none() => options.expected = Some(take()?),
                "--offline" | "--json" => (),
                s if !s.starts_with('-') => options.paths.push(item.into()),
                _ => return Err(USAGE),
            }
        }
        Ok(options)
    }
    fn open(&self) -> Result<LazyLocalEngine> {
        let store = self.store.as_ref().ok_or(USAGE)?;
        if !store.is_file() {
            return Err(LocalError::Invalid("expected an existing strict store"));
        }
        LocalEngine::open_lazy_with_mode(store, true)
    }
    fn read(&self, path: &Path) -> Result<VerifiedContext> {
        let dir = directory(path);
        portable::verify(dir, self.expected.as_deref())
    }
}

fn directory(path: &Path) -> &Path {
    if path.file_name().is_some_and(|s| s == "context.lock") && !path.is_dir() {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        path
    }
}

enum Response {
    Json(Value),
    Bytes(Vec<u8>),
    Stale(Value),
}

fn trace_archive(command: &str, args: &Args, path: &Path) -> Result<Response> {
    if args.keys.is_some() || !args.paths.is_empty() || args.scope.is_some() {
        return Err(USAGE);
    }
    let (id, added) = match command {
        "save" if args.out.is_none() && args.expected.is_none() => {
            let mut db = args.open()?;
            let db = db.load()?;
            selection::SelectionArchive::open(path)?.save(db)?
        }
        "export" if path.is_file() && args.store.is_none() => {
            let id = args.expected.as_ref().ok_or(USAGE)?;
            selection::SelectionArchive::open(path)?.export(id, args.out.as_ref().ok_or(USAGE)?)?;
            return Ok(Response::Json(json!({"status":"pass","id":id})));
        }
        _ => return Err(USAGE),
    };
    Ok(Response::Json(
        json!({"status":"pass","id":id,"added":added}),
    ))
}

fn traced(command: &str, args: &Args) -> Result<Response> {
    if let Some(path) = &args.archive {
        return trace_archive(command, args, path);
    }
    if args.keys.is_some() || (args.scope.is_some() && !matches!(command, "rebuild" | "create")) {
        return Err(USAGE);
    }
    if command == "create" && args.paths.is_empty() && args.expected.is_none() {
        let out = args.out.as_ref().ok_or(USAGE)?;
        let mut db = args.open()?;
        let db = db.load()?;
        let id = if args.scope == Some(Scope::Decision) {
            db.capture_decision(out)?
        } else {
            db.capture_selection(out)?
        };
        return Ok(Response::Json(json!({"status":"pass","id":id})));
    }
    let [path] = args.paths.as_slice() else {
        return Err(USAGE);
    };
    if args.store.is_some() || args.out.is_some() {
        return Err(USAGE);
    }
    let bundle = selection::open(directory(path), args.expected.as_deref())?;
    let trace = bundle.selection();
    let decision = &trace.decision;
    let (mode, recorded_routes, full) = match &trace.source {
        Source::Local { .. } => ("local", 0, "requires compatible evaluators"),
        Source::Model(m) => (
            "model",
            m.ranking.routes.len(),
            if m.bm25.is_some() {
                "BM25 with recorded routing"
            } else {
                "unsupported retriever"
            },
        ),
    };
    let full = if bundle.decision_only() {
        "unavailable: decision only"
    } else {
        full
    };
    match command {
        "verify" => Ok(Response::Json(
            json!({"status":"pass","mode":mode,"id":bundle.id(),"candidates":decision.candidates.len(),"selected":decision.lock.active_nodes.len(),"tied":decision.tied,"recorded_routes":recorded_routes,"full":full,"decision_only":bundle.decision_only()}),
        )),
        "inspect" => Ok(Response::Json(
            json!({"id":bundle.id(),"decision_only":bundle.decision_only(),"source":trace.source,"decision":decision,"renderer":trace.render.renderer,"spans":trace.render.spans}),
        )),
        "replay" => Ok(Response::Bytes(bundle.replay().to_vec())),
        "rebuild" => Ok(Response::Bytes(bundle.rebuild(args.scope.ok_or(USAGE)?)?)),
        _ => Err(USAGE),
    }
}

fn execute(command: &str, args: &Args) -> Result<Response> {
    if args.trace || args.scope.is_some() {
        return traced(command, args);
    }
    if let Some(path) = &args.archive {
        if !args.paths.is_empty() {
            return Err(USAGE);
        }
        match command {
            "save" if args.expected.is_none() && args.out.is_none() => {
                let mut db = args.open()?;
                let (lock, added) =
                    portable::SharedLocks::open(path)?.save(&mut db, args.keys.as_deref())?;
                return Ok(Response::Json(
                    json!({"status":"pass","id":lock.id(),"added":added}),
                ));
            }
            "export" if args.store.is_none() && args.keys.is_none() && path.is_file() => {
                let id = args.expected.as_ref().ok_or(USAGE)?;
                let out = args.out.as_ref().ok_or(USAGE)?;
                portable::SharedLocks::open(path)?.export(id, out)?;
                return Ok(Response::Json(json!({"status":"pass","id":id})));
            }
            _ => return Err(USAGE),
        }
    }
    if command == "create" {
        if !args.paths.is_empty() || args.expected.is_some() {
            return Err(USAGE);
        }
        let path = args.out.as_ref().ok_or(USAGE)?;
        let lock = args.open()?.capture_context(path, args.keys.as_deref())?;
        return Ok(Response::Json(
            json!({"status":"pass","id":lock.id(),"nodes":lock.nodes(),"objects":lock.objects()}),
        ));
    }
    if args.keys.is_some()
        || args.out.is_some()
        || (command != "check-current" && args.store.is_some())
    {
        return Err(USAGE);
    }
    if command == "diff" {
        let [a, b] = args.paths.as_slice() else {
            return Err(USAGE);
        };
        if args.expected.is_some() {
            return Err(USAGE);
        }
        let delta = args.read(a)?.diff(&args.read(b)?);
        return Ok(Response::Json(json!(delta)));
    }
    let [path] = args.paths.as_slice() else {
        return Err(USAGE);
    };
    let lock = args.read(path)?;
    let id = lock.manifest().id();
    match command {
        "verify" => Ok(Response::Json(
            json!({"status":"pass","id":id,"outputs":lock.outputs(),"nodes":lock.manifest().nodes(),"objects":lock.manifest().objects()}),
        )),
        "replay" => Ok(Response::Bytes(lock.rendered().to_vec())),
        "rebuild" => Ok(Response::Bytes(lock.rebuild()?)),
        "check-current" => {
            let comparison = lock.check_current_lazy(&mut args.open()?)?;
            let current = comparison.current();
            let report = json!({"status":if current{"pass"}else{"mismatch"},"id":id,"current":current,"diff":comparison});
            Ok(if current {
                Response::Json(report)
            } else {
                Response::Stale(report)
            })
        }
        _ => Err(USAGE),
    }
}

fn status(error: &LocalError) -> &'static str {
    match error {
        LocalError::Store(StoreError::Io(e)) if e.kind() == io::ErrorKind::NotFound => "incomplete",
        LocalError::Invalid("unsupported callback rebuild" | "unsupported retrieval rebuild")
        | LocalError::Definitions => "unsupported",
        LocalError::Dirty
        | LocalError::Invalid(
            "rebuild mismatch" | "unknown selection" | "ranking mismatch" | "selection mismatch"
            | "renderer mismatch",
        ) => "mismatch",
        _ => "invalid",
    }
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1).peekable();
    if args.peek().is_none_or(|s| s == "--help" || s == "-h") {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if args.peek().is_some_and(|s| s == "lock") {
        args.next();
    }
    let command = if args.peek().is_some_and(|s| !s.starts_with('-')) {
        args.next().unwrap_or_default()
    } else {
        "create".into()
    };
    let result = Args::parse(args).and_then(|options| execute(&command, &options));
    match result {
        Ok(Response::Json(data)) => println!("{data}"),
        Ok(Response::Bytes(bytes)) => {
            if io::stdout().write_all(&bytes).is_err() {
                return ExitCode::FAILURE;
            }
        }
        Ok(Response::Stale(report)) => {
            println!("{report}");
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("{}", json!({"status":status(&e),"error":e.to_string()}));
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
