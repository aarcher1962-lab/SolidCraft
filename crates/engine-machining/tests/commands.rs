use serde_json::json;
use solidcraft_engine::Session;
use solidcraft_engine_machining::store;

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("camcraft-tests-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[test]
fn unsaved_design_keeps_its_project_in_memory() {
    let mut s = session();
    let added = s.execute("machining.setup.add", &json!({})).expect("adds");
    assert_eq!(added["setup"], 1);
    assert_eq!(added["project"]["setups"][0]["name"], "Setup 1");
    assert_eq!(added["project"]["saved"], false);
    assert!(added["project"].get("sidecar").is_none());
    let save = s.execute("machining.save", &json!({}));
    assert!(save.is_err(), "nowhere to save yet");
}

#[test]
fn saved_design_writes_and_reads_its_sidecar() {
    let dir = scratch("sidecar");
    let design = dir.join("bracket.solidcraft");
    let mut s = session();
    s.path = Some(design.display().to_string());
    s.execute("machining.setup.add", &json!({"name": "Top"})).expect("adds");
    let sidecar = dir.join("bracket.camcraft.json");
    let text = std::fs::read_to_string(&sidecar).expect("written");
    assert!(text.contains("\"Top\""), "{text}");

    // A fresh session on the same design reads it back.
    let mut again = session();
    again.path = s.path.clone();
    let p = again.execute("machining.project", &json!({})).expect("reads");
    assert_eq!(p["setups"][0]["name"], "Top");
    assert_eq!(p["saved"], true);
    store::forget(s.uid);
    store::forget(again.uid);
}

#[test]
fn first_save_takes_the_project_along() {
    let dir = scratch("first-save");
    let mut s = session();
    s.execute("machining.setup.add", &json!({})).expect("adds");
    s.path = Some(dir.join("plate.solidcraft").display().to_string());
    let saved = s.execute("machining.save", &json!({})).expect("saves");
    assert_eq!(saved["saved"], true);
    assert_eq!(saved["setups"][0]["name"], "Setup 1");
    assert!(dir.join("plate.camcraft.json").exists());
    store::forget(s.uid);
}

#[test]
fn unreadable_sidecar_is_never_overwritten() {
    let dir = scratch("broken");
    let sidecar = dir.join("part.camcraft.json");
    std::fs::write(&sidecar, "not json").expect("writes");
    let mut s = session();
    s.path = Some(dir.join("part.solidcraft").display().to_string());
    assert!(s.execute("machining.setup.add", &json!({})).is_err());
    assert_eq!(std::fs::read_to_string(&sidecar).expect("still there"), "not json");
    store::forget(s.uid);
}

#[test]
fn hostile_params_never_panic() {
    let mut s = session();
    for p in [json!({"name": 3}), json!({"name": "\u{0}\u{7}"}), json!({"name": "x".repeat(100_000)}), json!({"extra": true}), json!([])] {
        let _ = s.execute("machining.setup.add", &p);
        let _ = s.execute("machining.project", &p);
    }
    store::forget(s.uid);
}

/// A session with every command family installed (this binary links engine-app once).
fn session() -> Session {
    solidcraft_engine_app::install();
    Session::default()
}
