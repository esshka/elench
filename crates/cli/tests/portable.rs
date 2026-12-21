use elench_runtime::LocalEngine;
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Command, Output},
};

const ID: &str = "aa6072397604a1f662baaf2a5376a652a7b23806b7de9e0edcfd41b3b3707ce6";
fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_elench"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}
fn pass(dir: &Path, args: &[&str]) -> Value {
    let out = run(dir, args);
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn golden_lock_and_exact_boundary() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let verify = pass(
        &dir,
        &["lock", "verify", "order-v1/context.lock", "--expect", ID],
    );
    assert_eq!(verify["outputs"], 1);
    let replay = run(&dir, &["replay", "order-v1", "--offline"]);
    let rebuild = run(&dir, &["rebuild", "order-v1"]);
    assert!(replay.status.success() && rebuild.status.success());
    assert_eq!(replay.stdout, rebuild.stdout);
    let context: Value = serde_json::from_slice(&replay.stdout).unwrap();
    assert_eq!(context["active_nodes"][0]["value"], 200);
    assert!(
        !run(&dir, &["verify", "order-v1", "--expect", "wrong"])
            .status
            .success()
    );
}

#[test]
fn change_definition_and_check_head() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let store = dir.join("order.redb");
    for (path, n) in [("a", 2), ("b", 3)] {
        let mut db = LocalEngine::open_lazy_with_mode(&store, true).unwrap();
        if n == 2 {
            db.run_command(
                "ingest_document",
                json!({"document":"orders","records":[{"id":"A","price":100}]}),
            )
            .unwrap();
        }
        db.run_command(
            "define",
            json!({"name":"total","formula":{"op":"multiply",
        "left":{"op":"field","document":"orders","record":"A","field":"price"},
        "right":{"op":"literal","value":n}}}),
        )
        .unwrap();
        drop(db);
        let lock = pass(
            dir,
            &[
                "lock",
                "create",
                "--store",
                "order.redb",
                "--out",
                path,
                "--select",
                r#"[{"kind":"output","name":"total"}]"#,
            ],
        );
        if n == 2 {
            assert_eq!(lock["id"], ID);
            let saved = pass(
                dir,
                &[
                    "save",
                    "--store",
                    "order.redb",
                    "--archive",
                    "locks",
                    "--select",
                    r#"[{"kind":"output","name":"total"}]"#,
                ],
            );
            assert_eq!(saved["id"], ID);
        }
    }
    let diff = pass(dir, &["lock", "diff", "a", "b"]);
    assert_eq!(diff["changes"][0]["reason"], "definition");
    let check = |p| run(dir, &["check-current", p, "--store", "order.redb"]);
    assert_eq!(check("a").status.code(), Some(1));
    assert!(check("b").status.success());
    assert_eq!(
        LocalEngine::open_strict(&store).unwrap().head_generation(),
        Some(3)
    );
    check_selection(dir, &store);
    pass(
        dir,
        &[
            "export",
            "--archive",
            "locks",
            "--expect",
            ID,
            "--out",
            "transfer",
        ],
    );
    assert_eq!(
        pass(dir, &["replay", "transfer"]),
        pass(dir, &["replay", "a"])
    );
    assert_eq!(
        pass(dir, &["rebuild", "a"])["active_nodes"][0]["value"],
        200
    );
    assert_eq!(
        pass(dir, &["rebuild", "b"])["active_nodes"][0]["value"],
        300
    );
}

fn check_selection(dir: &Path, store: &Path) {
    let trace = pass(
        dir,
        &[
            "lock",
            "create",
            "--trace",
            "--store",
            "order.redb",
            "--out",
            "selection",
        ],
    );
    let id = trace["id"].as_str().unwrap();
    let thin = pass(
        dir,
        &[
            "create",
            "--trace",
            "--scope",
            "decision",
            "--store",
            "order.redb",
            "--out",
            "thin",
        ],
    );
    assert_ne!(thin["id"], trace["id"]);
    check_trace_archive(dir, id);
    std::fs::remove_file(store).unwrap();
    assert_eq!(
        pass(dir, &["verify", "--trace", "thin"])["decision_only"],
        true
    );
    assert!(
        !run(dir, &["rebuild", "--scope", "full", "thin"])
            .status
            .success()
    );
    let check = pass(
        dir,
        &[
            "verify",
            "--trace",
            "selection/context.lock",
            "--expect",
            id,
        ],
    );
    assert_eq!(check["mode"], "local");
    let replay = pass(dir, &["replay", "--trace", "selection"]);
    assert_eq!(
        pass(dir, &["rebuild", "--scope", "decision", "thin"]),
        replay
    );
    for scope in ["full", "decision"] {
        assert_eq!(
            pass(dir, &["rebuild", "--scope", scope, "selection"]),
            replay
        );
    }
    let report = pass(dir, &["inspect", "--trace", "selection"]);
    assert_eq!(report["renderer"], "local-json-v1");
    assert!(
        !run(dir, &["rebuild", "--scope", "other", "selection"])
            .status
            .success()
    );
    assert!(
        !run(dir, &["rebuild", "--scope", "full", "a"])
            .status
            .success()
    );
    let pack = dir.join("selection/objects.pack");
    let mut bytes = std::fs::read(&pack).unwrap();
    bytes[7] ^= 1;
    std::fs::write(pack, bytes).unwrap();
    assert!(
        !run(dir, &["verify", "--trace", "selection"])
            .status
            .success()
    );
}

fn check_trace_archive(dir: &Path, id: &str) {
    let save = || {
        pass(
            dir,
            &[
                "save",
                "--trace",
                "--store",
                "order.redb",
                "--archive",
                "locks",
            ],
        )
    };
    assert_eq!(save()["id"], id);
    assert_eq!(save()["added"]["bytes"], 0);
    pass(
        dir,
        &[
            "export",
            "--trace",
            "--archive",
            "locks",
            "--expect",
            id,
            "--out",
            "exported",
        ],
    );
    for name in ["context.lock", "objects.pack"] {
        assert_eq!(
            std::fs::read(dir.join("selection").join(name)).unwrap(),
            std::fs::read(dir.join("exported").join(name)).unwrap()
        );
    }
}

#[test]
fn missing_path_never_consumes_a_flag_or_creates_a_store() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let file = dir.join("source");
    std::fs::write(&file, []).unwrap();
    let bad = run(dir, &["create", "--store", "source", "--out", "snapshot"]);
    assert_eq!(bad.status.code(), Some(2));
    assert_eq!(file.metadata().unwrap().len(), 0);
    assert!(!dir.join("snapshot").exists());
    drop(LocalEngine::open_strict(&file).unwrap());
    let out = run(dir, &["create", "--store", "source", "--out", "--trace"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(!dir.join("--trace").exists());
    let version = run(dir, &["--version"]);
    assert_eq!(
        version.stdout,
        concat!("elench ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
}
