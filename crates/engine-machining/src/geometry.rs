//! The outline of a picked model face, read from the exact B-rep: each edge of the face's outer
//! loop is a line, a circular arc about Z, or (for any other curve) points along it.

use cad_geom::det::{atan2, tan};
use serde_json::{Value, json};
use solidcraft_engine::params::bad;
use solidcraft_engine::{Result, Sel, Session};
use solidcraft_feature_machining::{FaceRef, Hole, Profile, Vertex};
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
    let name = face_row(s, "machining.operation.add", &FaceRef { body: body.clone(), index, name: None })
        .ok()
        .and_then(|row| row.get("name").and_then(Value::as_str).map(str::to_string));
    Some(FaceRef { body, index, name })
}

/// Every face picked in the design, named, in the order picked.
pub fn selected_faces(s: &mut Session) -> Vec<FaceRef> {
    let picked: Vec<(String, usize)> = s
        .selection
        .iter()
        .filter_map(|sel| match sel {
            Sel::Face { body, index, .. } => Some((body.clone(), *index)),
            _ => None,
        })
        .take(solidcraft_feature_machining::operation::MAX_HOLES + 1)
        .collect();
    picked
        .into_iter()
        .map(|(body, index)| {
            let name = face_row(s, "machining.operation.add", &FaceRef { body: body.clone(), index, name: None })
                .ok()
                .and_then(|row| row.get("name").and_then(Value::as_str).map(str::to_string));
            FaceRef { body, index, name }
        })
        .collect()
}

/// The hole whose round wall is `face`: a cylinder square to Z whose surface faces its axis.
pub fn hole(s: &mut Session, cmd: &str, face: &FaceRef) -> Result<Hole> {
    let row = face_row(s, cmd, face)?;
    if row.get("surface_type").and_then(Value::as_str) != Some("cylinder") {
        return Err(bad(cmd, "pick a hole's round wall: drilling follows round holes"));
    }
    let index = row.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "the face has no index"))?;
    let state = s.world_state()?;
    let body = state.body(&face.body).ok_or_else(|| bad(cmd, format!("no body \"{}\"", face.body)))?;
    let query = solidcraft_kernel::query::Query::of(&body.body);
    let loops = query.face_loops(index).ok_or_else(|| bad(cmd, "the hole's edges could not be read"))?;
    let (mut top, mut bottom) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut circle: Option<(Vec3, f64)> = None;
    let mut on_wall: Option<Vec3> = None;
    for l in loops {
        let TopoLoop::Edges(edges) = l else { continue };
        for (edge, _) in edges.iter().take(10_000) {
            let e = usize::try_from(*edge).map_err(|_| bad(cmd, "an edge number is out of range"))?;
            for (_, p) in query.edge_points(e, SAG).unwrap_or_default() {
                top = top.max(p.z);
                bottom = bottom.min(p.z);
                on_wall.get_or_insert(p);
            }
            if let Ok((centre, axis, radius)) = solidcraft_kernel::datum::edge_circle(&body.body, e) {
                if axis.z.abs() < 1.0 - 1e-9 {
                    return Err(bad(cmd, "pick a hole square to Z: the router drills straight down"));
                }
                if let Some((c, r)) = circle
                    && (distance(Vec3 { z: c.z, ..centre }, c) > SAME || (r - radius).abs() > SAME)
                {
                    return Err(bad(cmd, "the hole's wall isn't one straight round hole"));
                }
                circle.get_or_insert((centre, radius));
            }
        }
    }
    let (centre, radius) = circle.ok_or_else(|| bad(cmd, "the hole's round edges could not be read"))?;
    // The wall faces out of the material: towards the axis for a hole, away for a boss.
    let p = on_wall.ok_or_else(|| bad(cmd, "the hole's wall has no points"))?;
    let facing = query.face_uv(index, p, 1e-3).and_then(|uv| query.face_normal(index, uv)).map(|n| n.x * (p.x - centre.x) + n.y * (p.y - centre.y));
    if facing.is_some_and(|f| f > 0.0) {
        return Err(bad(cmd, "that round face is the outside of a boss, not a hole: pick a hole's wall"));
    }
    Ok(Hole { x: centre.x, y: centre.y, radius, top, bottom })
}

/// `model.faces`'s row for `face`: by its name when it has one (names survive a rebuild that
/// renumbers faces), else by its index.
fn face_row(s: &mut Session, cmd: &str, face: &FaceRef) -> Result<Value> {
    let listed = s.execute("model.faces", &json!({ "body": face.body })).map_err(|e| bad(cmd, format!("the body \"{}\" is gone: {e}", face.body)))?;
    let rows = listed.get("faces").and_then(Value::as_array).cloned().unwrap_or_default();
    let by_name = face.name.as_deref().and_then(|n| rows.iter().find(|r| r.get("name").and_then(Value::as_str) == Some(n)));
    let by_index = || rows.iter().find(|r| r.get("index").and_then(Value::as_u64) == u64::try_from(face.index).ok());
    by_name
        .or_else(by_index)
        .cloned()
        .ok_or_else(|| bad(cmd, format!("the face this operation follows is gone from \"{}\": pick it again", face.body)))
}

/// The outer outline of `face`, which must be flat and square to Z (the router's axis).
pub fn face_profile(s: &mut Session, cmd: &str, face: &FaceRef) -> Result<Profile> {
    face_region(s, cmd, face, false).map(|(outer, _)| outer)
}

/// The outer outline of a flat floor `face`, and its islands: the inner loops whose wall rises
/// above the floor (a boss standing on it). Inner loops whose wall goes down (a hole in the floor)
/// are left out: over a hole there is nothing to cut at the floor's height. A loop whose wall
/// can't be read counts as an island, which leaves material rather than cutting into it.
pub fn face_region(s: &mut Session, cmd: &str, face: &FaceRef, islands: bool) -> Result<(Profile, Vec<Profile>)> {
    let row = face_row(s, cmd, face)?;
    if row.get("surface_type").and_then(Value::as_str) != Some("plane") {
        return Err(bad(cmd, "pick a flat face: an operation follows the outline of a flat face"));
    }
    let index = row.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "the face has no index"))?;
    let state = s.world_state()?;
    let body = state.body(&face.body).ok_or_else(|| bad(cmd, format!("no body \"{}\"", face.body)))?;
    let query = solidcraft_kernel::query::Query::of(&body.body);
    let loops = query.face_loops(index).ok_or_else(|| bad(cmd, "the face's edges could not be read"))?;
    let mut found: Vec<(Profile, Option<u32>)> = Vec::new();
    for l in loops {
        let TopoLoop::Edges(edges) = l else { continue };
        let profile = loop_profile(&body.body, &query, cmd, &edges)?;
        found.push((profile, edges.first().map(|(e, _)| *e)));
    }
    let outer = found
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.0.area().abs().total_cmp(&b.1.0.area().abs()))
        .map(|(i, _)| i)
        .ok_or_else(|| bad(cmd, "the face has no outline"))?;
    let (profile, _) = found.swap_remove(outer);
    profile.validate().map_err(|e| bad(cmd, e.to_string()))?;
    let mut kept = Vec::new();
    if islands {
        for (inner, edge) in found {
            let rises = edge.and_then(|e| usize::try_from(e).ok()).and_then(|e| wall_rises(&query, e, index, profile.z));
            if rises != Some(false) {
                inner.validate().map_err(|e| bad(cmd, e.to_string()))?;
                kept.push(inner);
            }
        }
    }
    Ok((profile, kept))
}

/// Whether the wall on the far side of edge `e` from face `floor` rises above `z` (an island) or
/// falls below it (a hole); `None` when it can't be told.
fn wall_rises(query: &solidcraft_kernel::query::Query<'_>, e: usize, floor: usize, z: f64) -> Option<bool> {
    let wall = query.edge_faces(e).into_iter().find(|f| *f != floor)?;
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for l in query.face_loops(wall)? {
        let TopoLoop::Edges(edges) = l else { continue };
        for (edge, _) in edges.iter().take(10_000) {
            for (_, p) in query.edge_points(usize::try_from(*edge).ok()?, 0.1).unwrap_or_default() {
                low = low.min(p.z);
                high = high.max(p.z);
            }
        }
    }
    if high > z + SAME {
        Some(true)
    } else if low < z - SAME {
        Some(false)
    } else {
        None
    }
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
            return Err(bad(cmd, "pick a face square to Z: it is cut at one height"));
        }
        Ok(())
    };
    for &(edge, forward) in edges {
        let e = usize::try_from(edge).map_err(|_| bad(cmd, "an edge number is out of range"))?;
        let mut pts: Vec<Vec3> =
            query.edge_points(e, SAG).ok_or_else(|| bad(cmd, "an edge of the face could not be read"))?.into_iter().map(|(_, p)| p).collect();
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
