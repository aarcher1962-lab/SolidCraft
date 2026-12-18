use super::*;

#[test]
fn ribbon_setup_opens_the_card() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("machining.project");
    assert!(h.app.camcraft.is_open());
    let report = h.app.camcraft.report.clone().expect("reported");
    assert!(setup_names(&report).is_empty(), "opening the card adds nothing");
    run(&mut h.app, "machining.setup.add", &json!({}));
    let report = h.app.camcraft.report.clone().expect("reported");
    assert_eq!(setup_names(&report), vec!["Setup 1".to_string()]);
    h.frame();
}

#[test]
fn camcraft_tab_has_one_setup_button_and_the_library() {
    let ids: Vec<&str> = crate::workspace::SECTIONS.iter().filter(|s| s.tab == TAB).flat_map(|s| s.ids.iter().copied()).collect();
    assert_eq!(ids, ["machining.project", "machining.tools.list"]);
    assert_eq!(crate::workspace::tab_name(TAB), TAB_LABEL);
}

#[test]
fn the_project_saves_with_the_design() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("machining.project");
    run(&mut h.app, "machining.setup.add", &json!({}));
    h.frame();
    let design = h.dir.join("plate.solidcraft");
    h.app.run("file.save_as", json!({"path": design.to_string_lossy()})).unwrap();
    h.frame();
    assert!(h.dir.join("plate.camcraft.json").exists(), "the first save writes the CamCraft project beside the design");
    assert!(h.app.camcraft.error.is_none(), "{:?}", h.app.camcraft.error);
}

#[test]
fn a_design_that_never_used_camcraft_gets_no_project_file() {
    let mut h = crate::scenario::Harness::new();
    h.frame();
    let design = h.dir.join("plain.solidcraft");
    h.app.run("file.save_as", json!({"path": design.to_string_lossy()})).unwrap();
    h.frame();
    assert!(!h.dir.join("plain.camcraft.json").exists());
}

#[test]
fn refusals_read_without_the_command_id() {
    let e = solidcraft_engine::EngineError::BadParams { cmd: "machining.save".into(), msg: "save the design first".into() };
    assert_eq!(plain_error(&e), "save the design first");
}

#[test]
fn setup_names_survive_odd_reports() {
    assert!(setup_names(&Value::Null).is_empty());
    assert!(setup_names(&json!({"setups": 3})).is_empty());
    let full = json!({"id": 1, "name": "A", "stock": {"mode": "from_model", "side": 2, "top": 1, "bottom": 0}, "origin": {"corner": "front_left", "height": "stock_top"}});
    assert_eq!(setup_names(&json!({"setups": [full, {"id": 2}]})), vec!["A".to_string()]);
}

#[test]
fn millimetres_drop_trailing_zeros() {
    assert_eq!(mm(104.0), "104");
    assert_eq!(mm(19.5), "19.5");
    assert_eq!(mm(0.125), "0.13");
    assert_eq!(mm(-2.0), "-2");
}

#[test]
fn tool_library_is_on_the_camcraft_tab() {
    let ids: Vec<&str> = crate::workspace::SECTIONS.iter().filter(|s| s.tab == TAB).flat_map(|s| s.ids.iter().copied()).collect();
    assert!(ids.contains(&"machining.tools.list"), "{ids:?}");
    assert!(OPENS_CARD.contains(&"machining.tools.list"));
}
