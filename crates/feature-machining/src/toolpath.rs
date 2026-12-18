//! Toolpaths: the moves the cutter's tip makes, in design coordinates (mm, Z up). The post turns
//! them into G-code in the setup's work coordinates.

use cavalier_contours::polyline::{PlineSource, PlineSourceMut, Polyline, seg_arc_radius_and_center, seg_length};
use cad_geom::det::{acos, atan2, cos, hypot, sin};
use serde::{Deserialize, Serialize};

use crate::operation::{Contour, Direction, Side};
use crate::profile::Profile;
use crate::tools::Tool;
use crate::{MachiningError, Result};

/// Most depth passes one operation makes.
pub const MAX_PASSES: usize = 10_000;

/// Most moves one toolpath holds; bounds memory on hostile input.
pub const MAX_MOVES: usize = 2_000_000;

/// Rapid rate assumed for time estimates (mm/min); GRBL's own maximum rate decides the real one.
pub const RAPID_RATE: f64 = 3000.0;

/// How far above the stock top rapid moves stop before a plunge (mm).
pub const FEED_HEIGHT: f64 = 1.0;

/// One move of the cutter's tip.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Move {
    /// At the machine's rapid rate (G0).
    Rapid { to: [f64; 3] },
    /// A straight cut (G1) at `feed` mm/min.
    Line { to: [f64; 3], feed: f64 },
    /// A circular cut in the XY plane (G2 clockwise, G3 anticlockwise) about `centre`.
    Arc { to: [f64; 3], centre: [f64; 2], anticlockwise: bool, feed: f64 },
}

impl Move {
    /// Where the move ends.
    pub fn to(&self) -> [f64; 3] {
        match *self {
            Move::Rapid { to } | Move::Line { to, .. } | Move::Arc { to, .. } => to,
        }
    }
}

/// A computed toolpath and what it costs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Toolpath {
    pub moves: Vec<Move>,
    /// Depth passes.
    pub passes: usize,
    /// Distance cut at a feed (mm).
    pub cut_length: f64,
    /// Distance moved at the rapid rate (mm).
    pub rapid_length: f64,
    /// Estimated running time (minutes), with rapids at [`RAPID_RATE`].
    pub minutes: f64,
}

/// The depths of each pass, from just below `top` down to `bottom`, equal steps no deeper than `stepdown`.
pub fn pass_depths(top: f64, bottom: f64, stepdown: f64) -> Result<Vec<f64>> {
    if !(top.is_finite() && bottom.is_finite() && stepdown > 0.0 && stepdown.is_finite()) {
        return Err(MachiningError::Invalid("the cut's heights or stepdown are not usable numbers".into()));
    }
    let depth = top - bottom;
    if !(depth > 1e-6) {
        return Err(MachiningError::Invalid(format!("nothing to cut: the bottom ({bottom:.3} mm) is not below the stock top ({top:.3} mm)")));
    }
    let steps = (depth / stepdown - 1e-9).ceil();
    if !(steps >= 1.0 && steps <= MAX_PASSES as f64) {
        return Err(MachiningError::Invalid(format!("the cut needs more than {MAX_PASSES} passes")));
    }
    // Checked to lie in 1..=MAX_PASSES above, so the conversion is exact.
    let n = steps as usize;
    Ok((1..=n).map(|i| if i == n { bottom } else { top - depth * i as f64 / n as f64 }).collect())
}

fn sq(v: f64) -> f64 {
    v * v
}

/// Builds moves while counting their lengths.
struct Builder {
    moves: Vec<Move>,
    at: Option<[f64; 3]>,
    cut: f64,
    rapid: f64,
    minutes: f64,
}

impl Builder {
    fn push(&mut self, m: Move, length: f64) -> Result<()> {
        if self.moves.len() >= MAX_MOVES {
            return Err(MachiningError::Invalid(format!("the toolpath needs more than {MAX_MOVES} moves")));
        }
        match m {
            Move::Rapid { .. } => {
                self.rapid += length;
                self.minutes += length / RAPID_RATE;
            }
            Move::Line { feed, .. } | Move::Arc { feed, .. } => {
                self.cut += length;
                self.minutes += length / feed;
            }
        }
        self.at = Some(m.to());
        self.moves.push(m);
        Ok(())
    }

    fn straight(&self, to: [f64; 3]) -> f64 {
        self.at.map_or(0.0, |a| (sq(to[0] - a[0]) + sq(to[1] - a[1]) + sq(to[2] - a[2])).sqrt())
    }

    fn rapid(&mut self, to: [f64; 3]) -> Result<()> {
        let l = self.straight(to);
        self.push(Move::Rapid { to }, l)
    }

    fn line(&mut self, to: [f64; 3], feed: f64) -> Result<()> {
        let l = self.straight(to);
        self.push(Move::Line { to, feed }, l)
    }
}

/// The 2D contour toolpath round `profile`, from the stock top at `stock_top` down to the
/// profile's height plus the contour's bottom offset, with `tool`'s feeds and stepdown.
pub fn contour(profile: &Profile, c: &Contour, tool: &Tool, stock_top: f64) -> Result<Toolpath> {
    profile.validate()?;
    c.validate()?;
    tool.validate()?;
    if !stock_top.is_finite() {
        return Err(MachiningError::Invalid("the stock top is not a usable number".into()));
    }
    let bottom = profile.z + c.bottom_offset;
    let depth = stock_top - bottom;
    if depth > tool.flute_length + 1e-9 {
        return Err(MachiningError::Invalid(format!(
            "the cut is {depth:.2} mm deep but the tool's flutes are only {:.2} mm long: choose a longer tool, or cut less deep",
            tool.flute_length
        )));
    }
    let depths = pass_depths(stock_top, bottom, tool.cutting.stepdown)?;

    // The anticlockwise outline offsets to its left (inward) for a positive distance.
    let base = profile.anticlockwise_pline();
    let radius = tool.diameter / 2.0;
    let loops: Vec<Polyline<f64>> = match c.side {
        Side::On => vec![base],
        Side::Outside => base.parallel_offset(-(radius + c.stock_to_leave)),
        Side::Inside => base.parallel_offset(radius + c.stock_to_leave),
    };
    let loops: Vec<Polyline<f64>> = loops.into_iter().filter(|p| p.is_closed() && p.vertex_count() >= 2 && p.area().abs() > 1e-9).collect();
    if loops.is_empty() {
        return Err(MachiningError::Invalid(match c.side {
            Side::Inside => format!("a {:.3} mm tool doesn't fit inside this outline", tool.diameter),
            _ => "the outline could not be offset for this tool".into(),
        }));
    }
    // With a clockwise spindle, climb milling keeps the material on the cutter's right going
    // round the outside (clockwise) and on its right going round an inside (anticlockwise).
    let anticlockwise = matches!((c.side, c.direction), (Side::Inside, Direction::Climb) | (Side::Outside | Side::On, Direction::Conventional));

    let clear = stock_top + c.clearance;
    let feed_height = stock_top + FEED_HEIGHT.min(c.clearance);
    let feed = tool.cutting.feed;
    let plunge = tool.cutting.plunge_feed;
    let mut b = Builder { moves: Vec::new(), at: None, cut: 0.0, rapid: 0.0, minutes: 0.0 };
    for mut path in loops {
        if (path.area() > 0.0) != anticlockwise {
            path.invert_direction_mut();
        }
        let vertices: Vec<_> = path.iter_vertexes().collect();
        let Some(first) = vertices.first().copied() else { continue };
        b.rapid([first.x, first.y, clear])?;
        b.rapid([first.x, first.y, feed_height])?;
        for &z in &depths {
            b.line([first.x, first.y, z], plunge)?;
            for (i, v1) in vertices.iter().enumerate() {
                let v2 = vertices.get(i + 1).copied().unwrap_or(first);
                let to = [v2.x, v2.y, z];
                if v1.bulge_is_zero() {
                    b.line(to, feed)?;
                } else {
                    let (_, centre) = seg_arc_radius_and_center(*v1, v2);
                    let length = seg_length(*v1, v2);
                    b.push(Move::Arc { to, centre: [centre.x, centre.y], anticlockwise: v1.bulge > 0.0, feed }, length)?;
                }
            }
        }
        b.rapid([first.x, first.y, clear])?;
    }
    Ok(Toolpath { moves: b.moves, passes: depths.len(), cut_length: b.cut, rapid_length: b.rapid, minutes: b.minutes })
}

/// Points along the toolpath for drawing it: arcs become chords no more than `sag` mm off.
/// Each run is one stroke, and whether it is a rapid.
pub fn preview(path: &Toolpath, sag: f64) -> Vec<(bool, Vec<[f64; 3]>)> {
    let sag = if sag > 1e-4 && sag.is_finite() { sag } else { 0.05 };
    let mut out: Vec<(bool, Vec<[f64; 3]>)> = Vec::new();
    let mut at: Option<[f64; 3]> = None;
    for m in &path.moves {
        let rapid = matches!(m, Move::Rapid { .. });
        let mut points = Vec::new();
        if let (Move::Arc { to, centre, anticlockwise, .. }, Some(from)) = (m, at) {
            let r = hypot(from[0] - centre[0], from[1] - centre[1]);
            let a0 = atan2(from[1] - centre[1], from[0] - centre[0]);
            let a1 = atan2(to[1] - centre[1], to[0] - centre[0]);
            let mut sweep = a1 - a0;
            if *anticlockwise && sweep <= 0.0 {
                sweep += std::f64::consts::TAU;
            } else if !*anticlockwise && sweep >= 0.0 {
                sweep -= std::f64::consts::TAU;
            }
            let step = if r > sag { 2.0 * acos(1.0 - sag / r) } else { std::f64::consts::FRAC_PI_2 };
            let n = (sweep.abs() / step.max(1e-3)).ceil().clamp(1.0, 720.0) as usize;
            for i in 1..n {
                let a = a0 + sweep * i as f64 / n as f64;
                points.push([centre[0] + r * cos(a), centre[1] + r * sin(a), to[2]]);
            }
        }
        points.push(m.to());
        match out.last_mut() {
            Some((was_rapid, run)) if *was_rapid == rapid => run.extend(points),
            _ => {
                let mut run: Vec<[f64; 3]> = at.into_iter().collect();
                run.extend(points);
                out.push((rapid, run));
            }
        }
        at = Some(m.to());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::Contour;
    use crate::profile::Vertex;
    use crate::tools::Library;

    fn tool() -> Tool {
        // The starter kit's 3.175 mm flat end mill: 12 mm flutes, 1 mm stepdown, 800/300 mm/min.
        Library::starter().tools.first().cloned().expect("starter tool")
    }

    fn rect(w: f64, h: f64) -> Profile {
        let v = |x, y| Vertex { x, y, bulge: 0.0 };
        Profile { z: 0.0, vertices: vec![v(0.0, 0.0), v(w, 0.0), v(w, h), v(0.0, h)] }
    }

    /// The XY box of the cutting moves at their deepest pass.
    fn cut_box(path: &Toolpath) -> [f64; 4] {
        let low = path.moves.iter().map(|m| m.to()[2]).fold(f64::INFINITY, f64::min);
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for m in &path.moves {
            if !matches!(m, Move::Rapid { .. }) && (m.to()[2] - low).abs() < 1e-9 {
                let [x, y, _] = m.to();
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
        }
        b
    }

    /// The signed area of the deepest pass's corner points: negative when it runs clockwise.
    fn deepest_area(path: &Toolpath) -> f64 {
        let low = path.moves.iter().map(|m| m.to()[2]).fold(f64::INFINITY, f64::min);
        let pts: Vec<[f64; 3]> = path.moves.iter().filter(|m| !matches!(m, Move::Rapid { .. }) && (m.to()[2] - low).abs() < 1e-9).map(Move::to).collect();
        let n = pts.len();
        (0..n).map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
            / 2.0
    }

    #[test]
    fn passes_are_equal_and_end_on_the_bottom() {
        let d = pass_depths(10.0, -0.3, 1.0).expect("depths");
        assert_eq!(d.len(), 11);
        assert_eq!(d.last().copied(), Some(-0.3));
        let step = 10.3 / 11.0;
        assert!((d[0] - (10.0 - step)).abs() < 1e-9);
        assert!(d.windows(2).all(|w| ((w[0] - w[1]) - step).abs() < 1e-9));
        assert_eq!(pass_depths(10.0, 7.0, 1.0).expect("depths"), vec![9.0, 8.0, 7.0], "a whole number of steps");
        assert!(pass_depths(5.0, 5.0, 1.0).is_err(), "nothing to cut");
        assert!(pass_depths(5.0, 0.0, 0.0).is_err());
        assert!(pass_depths(1e9, -1e9, 1e-3).is_err(), "too many passes");
    }

    #[test]
    fn an_outside_contour_runs_a_tool_radius_outside_the_part() {
        let c = Contour { bottom_offset: -0.3, ..Contour::default() };
        let path = contour(&rect(80.0, 50.0), &c, &tool(), 10.0).expect("toolpath");
        let r = 3.175 / 2.0;
        let [x0, y0, x1, y1] = cut_box(&path);
        assert!((x0 + r).abs() < 1e-6 && (y0 + r).abs() < 1e-6, "{x0} {y0}");
        assert!((x1 - 80.0 - r).abs() < 1e-6 && (y1 - 50.0 - r).abs() < 1e-6, "{x1} {y1}");
        assert_eq!(path.passes, 11);
        let lowest = path.moves.iter().map(|m| m.to()[2]).fold(f64::INFINITY, f64::min);
        assert!((lowest + 0.3).abs() < 1e-9, "cuts through to -0.3: {lowest}");
        // Outside corners are rounded by the tool: arcs of the tool's radius about the part's corners.
        assert!(path.moves.iter().any(|m| matches!(m, Move::Arc { centre, .. } if centre[0].abs() < 1e-6 && centre[1].abs() < 1e-6)));
        // Starts and ends clear of the stock.
        assert_eq!(path.moves.first().map(|m| m.to()[2]), Some(15.0));
        assert_eq!(path.moves.last().map(|m| m.to()[2]), Some(15.0));
    }

    #[test]
    fn climb_runs_clockwise_outside_and_anticlockwise_inside() {
        let t = tool();
        let outside = contour(&rect(80.0, 50.0), &Contour::default(), &t, 5.0).expect("outside");
        assert!(deepest_area(&outside) < 0.0, "climb outside is clockwise");
        let conv = contour(&rect(80.0, 50.0), &Contour { direction: Direction::Conventional, ..Contour::default() }, &t, 5.0).expect("conventional");
        assert!(deepest_area(&conv) > 0.0);
        let inside = contour(&rect(80.0, 50.0), &Contour { side: Side::Inside, ..Contour::default() }, &t, 5.0).expect("inside");
        assert!(deepest_area(&inside) > 0.0, "climb inside is anticlockwise");
    }

    #[test]
    fn inside_and_on_contours() {
        let t = tool();
        let r = 3.175 / 2.0;
        let inside = contour(&rect(80.0, 50.0), &Contour { side: Side::Inside, stock_to_leave: 0.5, ..Contour::default() }, &t, 5.0).expect("inside");
        let [x0, y0, x1, y1] = cut_box(&inside);
        assert!((x0 - r - 0.5).abs() < 1e-6 && (y1 - 50.0 + r + 0.5).abs() < 1e-6, "{x0} {y0} {x1} {y1}");
        let on = contour(&rect(80.0, 50.0), &Contour { side: Side::On, ..Contour::default() }, &t, 5.0).expect("on");
        let [x0, y0, x1, y1] = cut_box(&on);
        assert!(x0.abs() < 1e-9 && y0.abs() < 1e-9 && (x1 - 80.0).abs() < 1e-9 && (y1 - 50.0).abs() < 1e-9);
        let small = contour(&rect(2.0, 2.0), &Contour { side: Side::Inside, ..Contour::default() }, &t, 5.0);
        assert!(small.is_err(), "the tool can't fit in a 2 mm square");
    }

    #[test]
    fn a_round_outline_is_cut_with_arcs_one_radius_out() {
        let circle = Profile { z: 0.0, vertices: vec![Vertex { x: 10.0, y: 0.0, bulge: 1.0 }, Vertex { x: -10.0, y: 0.0, bulge: 1.0 }] };
        let path = contour(&circle, &Contour::default(), &tool(), 3.0).expect("toolpath");
        let r = 10.0 + 3.175 / 2.0;
        let arcs: Vec<_> = path.moves.iter().filter_map(|m| if let Move::Arc { to, centre, .. } = m { Some((*to, *centre)) } else { None }).collect();
        assert!(!arcs.is_empty());
        for (to, centre) in arcs {
            assert!((hypot(to[0] - centre[0], to[1] - centre[1]) - r).abs() < 1e-6);
        }
        // Three passes round, plus the plunges from 1 mm above the stock down to the bottom (4 mm).
        assert!((path.cut_length - (3.0 * std::f64::consts::TAU * r + 4.0)).abs() < 1e-6, "{}", path.cut_length);
    }

    #[test]
    fn a_cut_deeper_than_the_flutes_is_refused() {
        let e = contour(&rect(80.0, 50.0), &Contour::default(), &tool(), 23.0).expect_err("23 mm with 12 mm flutes");
        assert!(e.to_string().contains("flutes"), "{e}");
    }

    #[test]
    fn hostile_outlines_never_panic() {
        let t = tool();
        let v = |x, y, bulge| Vertex { x, y, bulge };
        let shapes = [
            vec![v(0.0, 0.0, 0.0), v(10.0, 10.0, 0.0), v(10.0, 0.0, 0.0), v(0.0, 10.0, 0.0)],
            vec![v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0)],
            vec![v(0.0, 0.0, 5.0), v(1e-9, 0.0, -5.0), v(0.0, 1e-9, 0.0)],
            vec![v(0.0, 0.0, 0.999), v(1.0, 0.0, 0.999), v(0.5, 1.0, 0.999)],
        ];
        for vertices in shapes {
            for side in [Side::Outside, Side::Inside, Side::On] {
                let _ = contour(&Profile { z: 0.0, vertices: vertices.clone() }, &Contour { side, ..Contour::default() }, &t, 2.0);
            }
        }
    }

    #[test]
    fn the_preview_bends_arcs_and_separates_rapids() {
        let circle = Profile { z: 0.0, vertices: vec![Vertex { x: 10.0, y: 0.0, bulge: 1.0 }, Vertex { x: -10.0, y: 0.0, bulge: 1.0 }] };
        let path = contour(&circle, &Contour::default(), &tool(), 1.0).expect("toolpath");
        let runs = preview(&path, 0.05);
        assert!(runs.first().is_some_and(|(rapid, _)| *rapid));
        let cut: Vec<_> = runs.iter().filter(|(rapid, _)| !rapid).flat_map(|(_, p)| p.iter().copied()).collect();
        let r = 10.0 + 3.175 / 2.0;
        let deep: Vec<_> = cut.iter().filter(|p| p[2] < 0.5).collect();
        assert!(deep.iter().all(|p| (hypot(p[0], p[1]) - r).abs() < 1e-6), "every point is on the arc");
        // No chord strays more than the sag from the arc: its midpoint is within 0.05 mm.
        for w in deep.windows(2) {
            let mid = hypot((w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0);
            assert!(r - mid <= 0.05 + 1e-9, "{}", r - mid);
        }
        assert!(deep.len() > 30, "{}", deep.len());
    }
}
