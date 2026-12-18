use super::*;

#[test]
fn ribbon_new_setup_opens_the_card_with_the_setup() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("machining.setup.add");
    assert!(h.app.camcraft.is_open());
    let report = h.app.camcraft.report.clone().expect("reported");
    assert_eq!(setup_names(&report), vec!["Setup 1".to_string()]);
    h.frame();
}

#[test]
fn camcraft_tab_lists_its_commands() {
    let ids: Vec<&str> = crate::workspace::SECTIONS.iter().filter(|s| s.tab == TAB).flat_map(|s| s.ids.iter().copied()).collect();
    for id in ["machining.project", "machining.setup.add", "machining.save"] {
        assert!(ids.contains(&id), "{id} missing from the CamCraft tab: {ids:?}");
    }
    assert_eq!(crate::workspace::tab_name(TAB), TAB_LABEL);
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
