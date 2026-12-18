//! The outline of a picked model face, read from the exact B-rep: each edge of the face's outer
//! loop is a line, a circular arc about Z, or (for any other curve) points along it.

use cad_geom::det::{atan2, tan};
use serde_json::{Value, json};
use solidcraft_engine::params::bad;
use solidcraft_engine::{Result, Sel, Session};
use solidcraft_feature_machining::{FaceRef, Profile, Vertex};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::topology::TopoLoop;

/// How far a sampled curve may stray from its chords (mm), for edges that are neither lines nor
/// circles; finer than any router cuts.
const SAG: f64 = 0.005;

/// How far apart two points may be and still be the same point (mm).
const SAME: f64 = 1e-4;

const TAU: f64 = std::f64::consts::TAU;

/// The face picked in the design, if one is: the first face of the selection.
pub fn selected_face(s: &mut Session) -> Option<FaceRef> {
    let (body, index) = s.selection.iter().find_map(|sel| match sel {
        Sel::Face { body, index, .. } => Some((body.clone(), *index)),
        _ => None,
    })?;
    let name = face_row(s, "machining.operation.add", &FaceRef { body: body.clone(), index, name: None }).ok().and_then(|row| row.get("name").and_then(Value::as_str).map(str::to_string));
    Some(FaceRef { body, index, name })
}

/// `model.faces`'s row for `face`: by its name when it has one (names survive a rebuild that
/// renumbers faces), else by its index.
fn face_row(s: &mut Session, cmd: &str, face: &FaceRef) -> Result<Value> {
    let listed = s.execute("model.faces", &json!({ "body": face.body })).map_err(|e| bad(cmd, format!("the body \"{}\" is gone: {e}", face.body)))?;
    let rows = listed.get("faces").and_then(Value::as_array).cloned().unwrap_or_default();
    let by_name = face.name.as_deref().and_then(|n| rows.iter().find(|r| r.get("name").and_then(Value::as_str) == Some(n)));
    let by_index = || rows.iter().find(|r| r.get("index").and_then(Value::as_u64) == u64::try_from(face.index).ok());
    by_name.or_else(by_index).cloned().ok_or_else(|| bad(cmd, format!("the face this operation follows is gone from \"{}\": pick it again", face.body)))
}

/// The outer outline of `face`, which must be flat and square to Z (the router's axis).
pub fn face_profile(s: &mut Session, cmd: &str, face: &FaceRef) -> Result<Profile> {
    let row = face_row(s, cmd, face)?;
    if row.get("surface_type").and_then(Value::as_str) != Some("plane") {
        return Err(bad(cmd, "pick a flat face: a contour follows the outline of a flat face"));
    }
    let index = row.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "the face has no index"))?;
    let state = s.world_state()?;
    let body = state.body(&face.body).ok_or_else(|| bad(cmd, format!("no body \"{}\"", face.body)))?;
    let query = solidcraft_kernel::query::Query::of(&body.body);
    let loops = query.face_loops(index).ok_or_else(|| bad(cmd, "the face's edges could not be read"))?;
    let mut best: Option<Profile> = None;
    for l in loops {
        let TopoLoop::Edges(edges) = l else { continue };
        let profile = loop_profile(&body.body, &query, cmd, &edges)?;
        if best.as_ref().is_none_or(|b| profile.area().abs() > b.area().abs()) {
            best = Some(profile);
        }
    }
    let profile = best.ok_or_else(|| bad(cmd, "the face has no outline"))?;
    profile.validate().map_err(|e| bad(cmd, e.to_string()))?;
    Ok(profile)
}

/// One loop of edges as an outline, checking that it lies flat at one height and joins up.
fn loop_profile(body: &solidcraft_kernel::Body, query: &solidcraft_kernel::query::Query<'_>, cmd: &str, edges: &[(u32, bool)]) -> Result<Profile> {
    let mut vertices: Vec<Vertex> = Vec::new();
    let mut z: Option<f64> = None;
    let mut first: Option<Vec3> = None;
    let mut last: Option<Vec3> = None;
    let flat = |p: Vec3, z: &mut Option<f64>| -> Result<()> {
        let at = *z.get_or_insert(p.z);
        if (p.z - at).abs() > SAME {
            return Err(bad(cmd, "pick a face square to Z: a contour is cut at one height"));
        }
        Ok(())
    };
    for &(edge, forward) in edges {
        let e = usize::try_from(edge).map_err(|_| bad(cmd, "an edge number is out of range"))?;
        let mut pts: Vec<Vec3> = query.edge_points(e, SAG).ok_or_else(|| bad(cmd, "an edge of the face could not be read"))?.into_iter().map(|(_, p)| p).collect();
        if !forward {
            pts.reverse();
        }
        let (Some(&start), Some(&end)) = (pts.first(), pts.last()) else {
            return Err(bad(cmd, "an edge of the face has no points"));
        };
        for &p in &pts {
            flat(p, &mut z)?;
        }
        if let Some(prev) = last
            && distance(prev, start) > SAME
        {
            return Err(bad(cmd, "the face's edges don't join up, so its outline can't be followed"));
        }
        first.get_or_insert(start);
        last = Some(end);
        if query.edge_is_line(e) {
            vertices.push(Vertex { x: start.x, y: start.y, bulge: 0.0 });
        } else if let Some(arcs) = circle_arcs(body, e, &pts) {
            vertices.extend(arcs);
        } else {
            // Neither line nor circle: its points, each a short line.
            vertices.extend(pts.iter().take(pts.len().saturating_sub(1)).map(|p| Vertex { x: p.x, y: p.y, bulge: 0.0 }));
        }
    }
    if let (Some(a), Some(b)) = (first, last)
        && distance(a, b) > SAME
    {
        return Err(bad(cmd, "the face's outline doesn't close"));
    }
    Ok(Profile { z: z.unwrap_or(0.0), vertices })
}

/// An edge on a circle about Z as one arc (or two halves for a whole circle), each vertex with
/// its bulge; `None` when the edge is not such a circle.
fn circle_arcs(body: &solidcraft_kernel::Body, edge: usize, pts: &[Vec3]) -> Option<Vec<Vertex>> {
    let (centre, axis, radius) = solidcraft_kernel::datum::edge_circle(body, edge).ok()?;
    if !(axis.z.abs() > 1.0 - 1e-9 && radius > SAME) {
        return None;
    }
    let (start, end) = (*pts.first()?, *pts.last()?);
    let angle = |p: Vec3| atan2(p.y - centre.y, p.x - centre.x);
    let ccw = |from: f64, to: f64| (to - from).rem_euclid(TAU);
    let a0 = angle(start);
    if distance(start, end) <= SAME {
        // A whole circle: which way it runs from a point a quarter round.
        let quarter = pts.get(pts.len() / 4)?;
        let anticlockwise = ccw(a0, angle(*quarter)) < std::f64::consts::PI;
        let b = if anticlockwise { 1.0 } else { -1.0 };
        let opposite = Vertex { x: 2.0 * centre.x - start.x, y: 2.0 * centre.y - start.y, bulge: b };
        return Some(vec![Vertex { x: start.x, y: start.y, bulge: b }, opposite]);
    }
    let mid = pts.get(pts.len() / 2)?;
    let span = ccw(a0, angle(end));
    let sweep = if ccw(a0, angle(*mid)) < span { span } else { span - TAU };
    Some(vec![Vertex { x: start.x, y: start.y, bulge: tan(sweep / 4.0) }])
}

fn distance(a: Vec3, b: Vec3) -> f64 {
    let (dx, dy, dz) = (a.x - b.x, a.y - b.y, a.z - b.z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}
