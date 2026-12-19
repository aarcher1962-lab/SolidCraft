//! The Machining card's Simulation section, and the cut stock drawn in the viewport.
//!
//! `machining.simulate` replays the setup's posted program against its stock. The card asks it
//! for a moment of the job (the slider, or Play moving through it) and keeps the answer: the
//! stock's height map, where the cutter is, and any crash or rub it found. It also checks the
//! stock against the design: columns cut into the part are drawn red, stock still standing above
//! the part amber.

use egui::{Color32, Pos2, Shape};
use serde_json::{Value, json};

use crate::{SolveApp, ui_kit};

/// Height-map columns asked for: detailed enough for a hobby router, quick to replay.
const CELLS: u64 = 400_000;
/// Columns along the drawing's longer side.
const SIDE: u64 = 160;
/// Seconds Play takes to run the whole program.
const PLAY_SECONDS: f64 = 30.0;
/// Warnings listed in the card; the rest are counted.
const LISTED: usize = 5;

/// A simulation as the card keeps it.
pub(super) struct SimView {
    pub setup: u32,
    /// The design (session and revision) it was made for.
    design: (u64, u64),
    pub playing: bool,
    minutes: f64,
    total: f64,
    operation: String,
    position: [f64; 3],
    radius: f64,
    removed: f64,
    warnings: Vec<([f64; 3], String)>,
    warning_count: usize,
    map: Map,
    top: f64,
    bottom: f64,
    check: Option<CheckView>,
}

/// The stock compared with the design: a class per height-map column (0 no part, 1 as designed,
/// 2 gouged, 3 stock left) and the totals.
struct CheckView {
    class: Vec<u8>,
    gouge_area: f64,
    gouge_depth: f64,
    left_area: f64,
    left_depth: f64,
}

/// A column cut into the part.
const GOUGE: u8 = 2;
/// A column with stock left above the part.
const LEFT: u8 = 3;

/// The stock's height map: `ny` rows of `nx` columns from (`x0`, `y0`), `cell` mm square.
struct Map {
    x0: f64,
    y0: f64,
    cell: f64,
    nx: usize,
    ny: usize,
    z: Vec<f32>,
}

/// What the card's Simulation section asks for.
pub(super) enum SimAction {
    /// Simulate the setup up to a moment (minutes; `None` for the end).
    To(u32, Option<f64>),
    Play(bool),
    Hide,
}

/// The section's words, read once a frame.
pub(super) struct SimTexts {
    heading: String,
    simulate: String,
    play: String,
    pause: String,
    restart: String,
    hide: String,
    time: String,
    summary: String,
    no_problems: String,
    more: String,
    gouged: String,
    no_gouges: String,
    left: String,
    as_designed: String,
}

impl SimTexts {
    pub fn new(app: &SolveApp) -> Self {
        Self {
            heading: tr!(app, "ui.machining.simulation").to_string(),
            simulate: tr!(app, "cmd.machining.simulate").to_string(),
            play: tr!(app, "ui.machining.play").to_string(),
            pause: tr!(app, "ui.machining.pause").to_string(),
            restart: tr!(app, "ui.machining.restart").to_string(),
            hide: tr!(app, "ui.machining.hide_simulation").to_string(),
            time: tr!(app, "ui.machining.time").to_string(),
            summary: tr!(app, "ui.machining.sim_summary", minutes = "{minutes}", total = "{total}", operation = "{operation}", removed = "{removed}")
                .to_string(),
            no_problems: tr!(app, "ui.machining.no_problems").to_string(),
            more: tr!(app, "ui.machining.more_warnings", count = "{count}").to_string(),
            gouged: tr!(app, "ui.machining.check_gouged", area = "{area}", depth = "{depth}").to_string(),
            no_gouges: tr!(app, "ui.machining.check_no_gouges").to_string(),
            left: tr!(app, "ui.machining.check_left", area = "{area}", depth = "{depth}").to_string(),
            as_designed: tr!(app, "ui.machining.check_as_designed").to_string(),
        }
    }
}

/// Drops a simulation made for another setup or an older design.
pub(super) fn forget_stale(app: &mut SolveApp, setup: Option<u32>) {
    let design = (app.session.uid, app.session.revision);
    if app.machining.sim.as_ref().is_some_and(|s| Some(s.setup) != setup || s.design != design) {
        app.machining.sim = None;
    }
}

/// While playing, moves on by the frame's time and asks for another frame.
pub(super) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let Some((setup, minutes, total)) = app.machining.sim.as_ref().filter(|s| s.playing).map(|s| (s.setup, s.minutes, s.total)) else {
        return;
    };
    let dt = f64::from(ctx.input(|i| i.stable_dt)).clamp(0.0, 0.1);
    let next = (minutes + dt * total / PLAY_SECONDS).min(total);
    run(app, setup, Some(next));
    if let Some(sim) = app.machining.sim.as_mut() {
        if sim.minutes >= sim.total {
            sim.playing = false;
        } else {
            ctx.request_repaint();
        }
    }
}

/// Runs `machining.simulate` for `setup` up to `minutes` and keeps the answer; a refusal is
/// shown in the card and ends the simulation.
pub(super) fn run(app: &mut SolveApp, setup: u32, minutes: Option<f64>) {
    let mut params = json!({"setup": setup, "cells": CELLS, "side": SIDE, "check": true});
    if let (Some(m), Some(map)) = (minutes, params.as_object_mut()) {
        map.insert("minutes".into(), json!(m));
    }
    let playing = app.machining.sim.as_ref().is_some_and(|s| s.playing);
    match app.session.execute("machining.simulate", &params) {
        Ok(reply) => {
            let design = (app.session.uid, app.session.revision);
            app.machining.sim = read(setup, design, playing, &reply);
            app.machining.error = None;
        }
        Err(e) => {
            let text = super::plain_error(&e);
            app.set_status(text.clone(), true);
            app.machining.error = Some(text);
            app.machining.sim = None;
        }
    }
}

/// A `machining.simulate` reply as the card keeps it; `None` if it can't be read.
fn read(setup: u32, design: (u64, u64), playing: bool, r: &Value) -> Option<SimView> {
    let num = |v: &Value| v.as_f64();
    let point = |v: &Value| serde_json::from_value::<[f64; 3]>(v.clone()).ok();
    let h = &r["heights"];
    let nx = usize::try_from(h["nx"].as_u64()?).ok()?;
    let ny = usize::try_from(h["ny"].as_u64()?).ok()?;
    let z: Vec<f32> = h["z"].as_array()?.iter().map(|v| v.as_f64().map_or(f32::NAN, |z| z as f32)).collect();
    if z.len() != nx.checked_mul(ny)? {
        return None;
    }
    let warnings = r["warnings"]
        .as_array()
        .map(|all| all.iter().filter_map(|w| Some((point(&w["at"])?, w["text"].as_str()?.to_string()))).collect())
        .unwrap_or_default();
    Some(SimView {
        setup,
        design,
        playing,
        minutes: num(&r["minutes"])?,
        total: num(&r["total_minutes"])?,
        operation: r["operation_name"].as_str().unwrap_or_default().to_string(),
        position: point(&r["position"])?,
        radius: num(&r["tool_radius"]).unwrap_or(0.0),
        removed: num(&r["removed"]).unwrap_or(0.0),
        warnings,
        warning_count: r["warning_count"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
        map: Map { x0: num(&h["x0"])?, y0: num(&h["y0"])?, cell: num(&h["cell"])?, nx, ny, z },
        top: num(&r["stock_top"])?,
        bottom: num(&r["stock_bottom"])?,
        check: read_check(&r["check"], nx * ny),
    })
}

/// The design check in a reply, if it has one that fits the height map (`columns` long).
fn read_check(c: &Value, columns: usize) -> Option<CheckView> {
    let class: Vec<u8> = c["class"].as_array()?.iter().map(|v| v.as_u64().and_then(|k| u8::try_from(k).ok()).unwrap_or(0)).collect();
    if class.len() != columns {
        return None;
    }
    Some(CheckView {
        class,
        gouge_area: c["gouge_area"].as_f64().unwrap_or(0.0),
        gouge_depth: c["gouge_depth"].as_f64().unwrap_or(0.0),
        left_area: c["left_area"].as_f64().unwrap_or(0.0),
        left_depth: c["left_depth"].as_f64().unwrap_or(0.0),
    })
}

/// The Simulation section for `setup`.
pub(super) fn fields(ui: &mut egui::Ui, text: &SimTexts, setup: u32, sim: Option<&SimView>, actions: &mut Vec<SimAction>) {
    ui_kit::text(ui, &text.heading, ui_kit::Text::Heading("machining_simulation"));
    let Some(sim) = sim else {
        if ui_kit::button(ui, text.simulate.as_str(), ui_kit::Button::Small).clicked() {
            actions.push(SimAction::To(setup, None));
        }
        return;
    };
    let mut minutes = sim.minutes;
    let total = sim.total.max(1e-6);
    let moved = ui_kit::row(ui, &text.time, |ui| {
        ui_kit::slider(ui, &mut minutes, 0.0..=total, ui_kit::Slider { format: |v| format!("{v:.1} min"), ..Default::default() })
    });
    // Only a value the user moved counts: the slider can report a change while playing moves it.
    if moved.changed() && (minutes - sim.minutes).abs() > total * 1e-6 {
        actions.push(SimAction::Play(false));
        actions.push(SimAction::To(setup, Some(minutes)));
    }
    ui.horizontal(|ui| {
        let at_end = sim.minutes >= sim.total;
        let (label, play) = if sim.playing { (&text.pause, false) } else { (&text.play, true) };
        if ui_kit::button(ui, label.as_str(), ui_kit::Button::Small).clicked() {
            if play && at_end {
                actions.push(SimAction::To(setup, Some(0.0)));
            }
            actions.push(SimAction::Play(play));
        }
        if ui_kit::button(ui, text.restart.as_str(), ui_kit::Button::Small).clicked() {
            actions.push(SimAction::Play(false));
            actions.push(SimAction::To(setup, Some(0.0)));
        }
        if ui_kit::button(ui, text.hide.as_str(), ui_kit::Button::Small).clicked() {
            actions.push(SimAction::Hide);
        }
    });
    let summary = text
        .summary
        .replace("{minutes}", &format!("{:.1}", sim.minutes))
        .replace("{total}", &format!("{:.1}", sim.total))
        .replace("{operation}", &sim.operation)
        .replace("{removed}", &format!("{:.1}", sim.removed / 1000.0));
    ui_kit::text(ui, &summary, ui_kit::Text::Note("machining_sim_summary"));
    if sim.warning_count == 0 {
        ui_kit::text(ui, &text.no_problems, ui_kit::Text::Note("machining_sim_ok"));
    }
    for (_, warning) in sim.warnings.iter().take(LISTED) {
        ui_kit::text(ui, warning, ui_kit::Text::Error("machining_sim_warning"));
    }
    if sim.warning_count > LISTED {
        let more = text.more.replace("{count}", &(sim.warning_count - LISTED).to_string());
        ui_kit::text(ui, &more, ui_kit::Text::Error("machining_sim_more"));
    }
    if let Some(check) = &sim.check {
        let fill = |words: &str, area: f64, depth: f64| words.replace("{area}", &format!("{area:.0}")).replace("{depth}", &format!("{depth:.2}"));
        if check.gouge_area > 0.0 {
            ui_kit::text(ui, &fill(&text.gouged, check.gouge_area, check.gouge_depth), ui_kit::Text::Error("machining_check_gouged"));
        } else {
            ui_kit::text(ui, &text.no_gouges, ui_kit::Text::Note("machining_check_no_gouges"));
        }
        if check.left_area > 0.0 {
            ui_kit::text(ui, &fill(&text.left, check.left_area, check.left_depth), ui_kit::Text::Note("machining_check_left"));
        } else if check.gouge_area == 0.0 {
            ui_kit::text(ui, &text.as_designed, ui_kit::Text::Note("machining_check_as_designed"));
        }
    }
}

/// Carries out the section's actions.
pub(super) fn apply(app: &mut SolveApp, actions: Vec<SimAction>) {
    for action in actions {
        match action {
            SimAction::To(setup, minutes) => run(app, setup, minutes),
            SimAction::Play(on) => {
                if let Some(sim) = app.machining.sim.as_mut() {
                    sim.playing = on;
                }
            }
            SimAction::Hide => app.machining.sim = None,
        }
    }
}

/// Draws the stock as cut so far, the cutter, and where each problem was. Columns are drawn
/// farthest first, so nearer ones cover them (a height map needs no depth buffer).
pub(super) fn paint(sim: &SimView, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    let t = solidcraft_theme::Tokens::get();
    let m = &sim.map;
    let back = proj.cam.basis().2;
    // Faces lit from the eye: those turned away are darker.
    let shade = |c: Color32, n: [f64; 3]| {
        let k = (0.5 + 0.5 * (n[0] * back.x + n[1] * back.y + n[2] * back.z).abs()) as f32;
        Color32::from_rgb((f32::from(c.r()) * k) as u8, (f32::from(c.g()) * k) as u8, (f32::from(c.b()) * k) as u8)
    };
    // Stock is the body colour; what the cutter has cut is tinted towards the cut colour.
    let mix = |a: Color32, b: Color32, k: f32| {
        let m = |x: u8, y: u8| (f32::from(x) * (1.0 - k) + f32::from(y) * k) as u8;
        Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
    };
    let stock = t.body;
    let cut = mix(t.body, t.preview_cut, 0.45);
    let gouge = mix(t.body, t.error, 0.85);
    let left = mix(t.body, t.warning, 0.7);
    let class = |i: usize, j: usize| sim.check.as_ref().and_then(|c| c.class.get(j * m.nx + i).copied()).unwrap_or(0);
    let uncut = (sim.top - 1e-3) as f32;
    let height = |i: usize, j: usize| m.z.get(j * m.nx + i).copied().filter(|z| z.is_finite()).map_or(sim.bottom, f64::from);
    let mut mesh = egui::Mesh::default();
    let mut quad = |corners: [[f64; 3]; 4], colour: Color32| {
        let mut on_screen = [Pos2::ZERO; 4];
        for (out, c) in on_screen.iter_mut().zip(corners) {
            match proj.on_screen_at(c) {
                Some(p) => *out = p,
                None => return,
            }
        }
        let base = mesh.vertices.len() as u32;
        for p in on_screen {
            mesh.colored_vertex(p, colour);
        }
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    };
    // Farthest first. A column can only hide those farther from the eye along both X and Y, so
    // drawing by that distance (in columns, summed over X and Y) never draws one over a column
    // in front of it. Under perspective that is from the eye's own spot; looking along a
    // direction (orthographic), from far along it.
    let perspective = proj.cam.fov > 0.0;
    let eye = proj.cam.eye();
    let (ex, ey) = ((eye.x - m.x0) / m.cell - 0.5, (eye.y - m.y0) / m.cell - 0.5);
    let side = |b: f64| if b >= 0.0 { 1.0 } else { -1.0 };
    let distance = |i: usize, j: usize| {
        let (i, j) = (i as f64, j as f64);
        if perspective { (i - ex).abs() + (j - ey).abs() } else { -(side(back.x) * i + side(back.y) * j) }
    };
    let mut order: Vec<(usize, usize)> = (0..m.ny).flat_map(|j| (0..m.nx).map(move |i| (i, j))).collect();
    order.sort_by(|a, b| distance(b.0, b.1).total_cmp(&distance(a.0, a.1)));
    // Which of a column's sides face the eye: towards +X (and +Y) or away.
    let plus_x = |i: usize| if perspective { ex > i as f64 } else { back.x > 0.0 };
    let plus_y = |j: usize| if perspective { ey > j as f64 } else { back.y > 0.0 };
    for (i, j) in order {
        let h = height(i, j);
        let (xa, ya) = (m.x0 + i as f64 * m.cell, m.y0 + j as f64 * m.cell);
        let (xb, yb) = (xa + m.cell, ya + m.cell);
        // The sides that face the eye, down to the neighbour (or the stock bottom).
        let toward_x = if plus_x(i) { (i + 1 < m.nx).then(|| height(i + 1, j)) } else { i.checked_sub(1).map(|n| height(n, j)) };
        let x_face = if plus_x(i) { xb } else { xa };
        let below = toward_x.unwrap_or(sim.bottom);
        if h > below + 1e-4 {
            let n = [if plus_x(i) { 1.0 } else { -1.0 }, 0.0, 0.0];
            // The stock's own outside stays stock-coloured; walls the cutter left are cut.
            let colour = if toward_x.is_some() { cut } else { stock };
            quad([[x_face, ya, below], [x_face, yb, below], [x_face, yb, h], [x_face, ya, h]], shade(colour, n));
        }
        let toward_y = if plus_y(j) { (j + 1 < m.ny).then(|| height(i, j + 1)) } else { j.checked_sub(1).map(|n| height(i, n)) };
        let y_face = if plus_y(j) { yb } else { ya };
        let below = toward_y.unwrap_or(sim.bottom);
        if h > below + 1e-4 {
            let n = [0.0, if plus_y(j) { 1.0 } else { -1.0 }, 0.0];
            let colour = if toward_y.is_some() { cut } else { stock };
            quad([[xa, y_face, below], [xb, y_face, below], [xb, y_face, h], [xa, y_face, h]], shade(colour, n));
        }
        let colour = match class(i, j) {
            GOUGE => gouge,
            LEFT => left,
            _ if (h as f32) >= uncut => stock,
            _ => cut,
        };
        quad([[xa, ya, h], [xb, ya, h], [xb, yb, h], [xa, yb, h]], shade(colour, [0.0, 0.0, 1.0]));
    }
    painter.add(Shape::mesh(mesh));

    // The cutter: its outline at the tip and a little above, joined at the sides.
    let [x, y, z] = sim.position;
    let r = sim.radius.max(0.1);
    let stroke = egui::Stroke::new(1.5, t.accent);
    let ring = |z: f64| -> Vec<Pos2> {
        (0..=32)
            .filter_map(|k| {
                let a = std::f64::consts::TAU * f64::from(k) / 32.0;
                let (s, c) = (cad_geom::det::sin(a), cad_geom::det::cos(a));
                proj.on_screen_at([x + r * c, y + r * s, z])
            })
            .collect()
    };
    let above = z + 4.0 * r;
    painter.add(Shape::line(ring(z), stroke));
    painter.add(Shape::line(ring(above), stroke));
    for (dx, dy) in [(r, 0.0), (-r, 0.0), (0.0, r), (0.0, -r)] {
        if let (Some(a), Some(b)) = (proj.on_screen_at([x + dx, y + dy, z]), proj.on_screen_at([x + dx, y + dy, above])) {
            painter.line_segment([a, b], stroke);
        }
    }
    // Each problem: a cross where the tip was.
    let cross = egui::Stroke::new(2.0, t.error);
    for (at, _) in &sim.warnings {
        if let Some(p) = proj.on_screen_at(*at) {
            painter.line_segment([p + egui::vec2(-6.0, -6.0), p + egui::vec2(6.0, 6.0)], cross);
            painter.line_segment([p + egui::vec2(-6.0, 6.0), p + egui::vec2(6.0, -6.0)], cross);
        }
    }
}
