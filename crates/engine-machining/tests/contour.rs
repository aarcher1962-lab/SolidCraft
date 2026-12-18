//! A 2D contour read from real model faces: the toolpath runs one tool radius outside the exact
//! outline, at the right depths.

use serde_json::{Value, json};
use solidcraft_engine::{Sel, Session};

fn session() -> Session {
    solidcraft_engine_app::install();
    Session::default()
}

/// The index of `body`'s flat face whose normal points along `nz` (±1).
fn flat_face(s: &mut Session, body: &str, nz: f64) -> u64 {
    let faces = s.execute("model.faces", &json!({ "body": body })).expect("faces");
    faces["faces"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|f| f["plane_normal"][2].as_f64().is_some_and(|z| (z - nz).abs() < 1e-6))
        .and_then(|f| f["index"].as_u64())
        .expect("a flat face that way")
}

/// The XY box and lowest Z of the toolpath's cutting strokes at its deepest pass.
fn deepest(path: &Value) -> ([f64; 4], f64) {
    let points: Vec<[f64; 3]> = path["preview"]
        .as_array()
        .expect("strokes")
        .iter()
        .filter(|s| s["rapid"] == false)
        .flat_map(|s| s["points"].as_array().cloned().unwrap_or_default())
        .map(|p| serde_json::from_value(p).expect("point"))
        .collect();
    let low = points.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in points.iter().filter(|p| (p[2] - low).abs() < 1e-9) {
        b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
    }
    (b, low)
}

#[test]
fn a_box_is_cut_out_one_tool_radius_outside() {
    let mut s = session();
    s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 8, "body_name": "Plate"})).expect("box");
    let measured = s.execute("machining.setup.add", &json!({})).expect("setup");
    let model: Vec<f64> = serde_json::from_value(measured["project"]["model_box"]["min"].clone()).expect("min");
    let max: Vec<f64> = serde_json::from_value(measured["project"]["model_box"]["max"].clone()).expect("max");
    let bottom = flat_face(&mut s, "Plate", -1.0);
    let added = s
        .execute("machining.operation.add", &json!({"setup": 1, "tool": 1, "face": {"body": "Plate", "index": bottom}, "bottom_offset": -0.3}))
        .expect("contour");
    let op = added["operation"].as_u64().expect("id");
    assert_eq!(added["project"]["setups"][0]["operations"][0]["name"], "Contour 1");
    assert_eq!(added["project"]["setups"][0]["operations"][0]["tool"]["diameter"], 3.175, "the tool is copied in");

    let path = s.execute("machining.toolpath", &json!({"operation": op})).expect("toolpath");
    // Stock top is 1 mm above the plate; cut 0.3 mm into the spoilboard: 9.3 mm in 1 mm steps.
    assert_eq!(path["passes"], 10);
    let ([x0, y0, x1, y1], low) = deepest(&path);
    let r = 3.175 / 2.0;
    assert!((low - (model[2] - 0.3)).abs() < 1e-6, "{low}");
    assert!((x0 - (model[0] - r)).abs() < 1e-6 && (y0 - (model[1] - r)).abs() < 1e-6, "{x0} {y0} {model:?}");
    assert!((x1 - (max[0] + r)).abs() < 1e-6 && (y1 - (max[1] + r)).abs() < 1e-6, "{x1} {y1} {max:?}");
    assert!(path["minutes"].as_f64().is_some_and(|m| m > 0.0));
}

#[test]
fn a_round_part_is_cut_with_arcs_and_the_picked_face_is_used() {
    let mut s = session();
    s.execute("solid.cylinder", &json!({"diameter": 40, "height": 5, "body_name": "Disc"})).expect("cylinder");
    s.execute("machining.setup.add", &json!({})).expect("setup");
    let bottom = flat_face(&mut s, "Disc", -1.0);
    // No face given: the one picked in the design.
    s.selection = vec![Sel::Face { body: "Disc".into(), index: usize::try_from(bottom).expect("index"), point: Default::default() }];
    let added = s.execute("machining.operation.add", &json!({"setup": 1, "tool": 1})).expect("contour");
    let op = added["operation"].as_u64().expect("id");
    let path = s.execute("machining.toolpath", &json!({"operation": op, "moves": true})).expect("toolpath");
    let r = 20.0 + 3.175 / 2.0;
    let arcs: Vec<&Value> = path["moves"].as_array().expect("moves").iter().filter(|m| m["kind"] == "arc").collect();
    assert!(!arcs.is_empty(), "the circle is cut as arcs, not chords");
    for a in arcs {
        let (x, y) = (a["to"][0].as_f64().expect("x") - a["centre"][0].as_f64().expect("cx"), a["to"][1].as_f64().expect("y") - a["centre"][1].as_f64().expect("cy"));
        assert!(((x * x + y * y).sqrt() - r).abs() < 1e-6);
    }
}

#[test]
fn faces_that_cannot_be_contoured_are_refused() {
    let mut s = session();
    s.execute("solid.cylinder", &json!({"diameter": 40, "height": 5, "body_name": "Disc"})).expect("cylinder");
    s.execute("machining.setup.add", &json!({})).expect("setup");
    let faces = s.execute("model.faces", &json!({"body": "Disc"})).expect("faces");
    let side = faces["faces"].as_array().expect("rows").iter().find(|f| f["surface_type"] == "cylinder").and_then(|f| f["index"].as_u64()).expect("side");
    let e = s.execute("machining.operation.add", &json!({"setup": 1, "tool": 1, "face": {"body": "Disc", "index": side}})).expect_err("curved");
    assert!(e.to_string().contains("flat face"), "{e}");
    let e = s.execute("machining.operation.add", &json!({"setup": 1, "tool": 1})).expect_err("nothing picked");
    assert!(e.to_string().contains("select"), "{e}");
    let top = flat_face(&mut s, "Disc", 1.0);
    let e = s.execute("machining.operation.add", &json!({"setup": 1, "tool": 999, "face": {"body": "Disc", "index": top}})).expect_err("no tool");
    assert!(e.to_string().contains("999"), "{e}");
}
