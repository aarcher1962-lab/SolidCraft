//! CamCraft (fork-only): the CAM workspace's ribbon tab, its card and its viewport overlay.
//!
//! The card lists the design's CamCraft project and edits the chosen setup's stock and work
//! origin through `machining.*` commands; the engine keeps the project and its sidecar file
//! (`crates/engine-machining`). While the card is open the viewport shows the setup's stock box
//! and its work zero. Upstream files only name this module, its state field, the tab, the
//! overlay call and the commands that open the card, so syncing with SolidCraft stays easy.

use serde::Deserialize;
use serde_json::{Value, json};
use solidcraft_feature_machining::{Bounds, OriginCorner, OriginHeight, Stock, WorkOrigin};

use crate::{SolveApp, ui_kit};

mod tools;

/// The ribbon tab's registry name.
pub const TAB: &str = "CAMCRAFT";

/// The ribbon tab's label, the same in every language: a product name.
pub const TAB_LABEL: &str = "CamCraft";

/// Commands that open the CamCraft card when started from the ribbon (a program gets data).
pub const OPENS_CARD: &[&str] = &["machining.project", "machining.tools.list"];

/// Fork-only messages kept in English alone: the translation checks skip them (other languages
/// fall back to English). CamCraft's own keys, and the fork's compact ribbon labels.
const ENGLISH_ONLY_PREFIXES: &[&str] = &["cmd.machining.", "help.machining.", "ui.camcraft."];
const ENGLISH_ONLY_KEYS: &[&str] = &["CAMCRAFT", "CamCraft", "McMaster", "Setup"];

/// Whether `key` is a fork-only message that has no translations by design.
pub fn english_only(key: &str) -> bool {
    ENGLISH_ONLY_PREFIXES.iter().any(|p| key.starts_with(p)) || ENGLISH_ONLY_KEYS.contains(&key)
}

/// The corners in the order the card lists them.
const CORNERS: [OriginCorner; 5] =
    [OriginCorner::FrontLeft, OriginCorner::FrontRight, OriginCorner::BackLeft, OriginCorner::BackRight, OriginCorner::Centre];
/// The heights in the order the card lists them.
const HEIGHTS: [OriginHeight; 2] = [OriginHeight::StockTop, OriginHeight::StockBottom];

/// The card's state, kept on the app.
#[derive(Default)]
pub struct CamCraft {
    /// The card is showing.
    open: bool,
    /// The last project report, refreshed after each command and when the design changes.
    report: Option<Value>,
    /// The design (session and revision) the report was made for.
    reported_for: Option<(u64, u64)>,
    /// The last refusal, shown in the card until the next command.
    error: Option<String>,
    /// The setup the card edits.
    selected: Option<u32>,
    /// A stock being dragged, not yet sent: the setup and its stock.
    draft: Option<(u32, Stock)>,
    /// The tool library card.
    tools: tools::ToolsCard,
    /// The design (session and file) last seen, so a first save or Save As writes the project too.
    seen_file: Option<(u64, Option<String>)>,
}

impl CamCraft {
    /// The card is showing.
    pub fn is_open(&self) -> bool {
        self.open
    }
}

/// A setup as the card reads it from the engine's report.
#[derive(Debug, Clone, Deserialize)]
struct SetupView {
    id: u32,
    name: String,
    stock: Stock,
    origin: WorkOrigin,
    #[serde(default)]
    stock_box: Option<Bounds>,
    #[serde(default)]
    origin_point: Option<[f64; 3]>,
    #[serde(default)]
    problem: Option<String>,
}

/// A ribbon command for CamCraft: runs it and opens the card on the result.
pub(crate) fn start(app: &mut SolveApp, id: &str) {
    if id == "machining.tools.list" {
        tools::start(app);
        return;
    }
    app.camcraft.open = true;
    run(app, id, &json!({}));
}

/// Runs `id` and refreshes the card from the project it reports.
fn run(app: &mut SolveApp, id: &str, params: &Value) {
    match app.session.execute(id, params) {
        Ok(reply) => {
            app.camcraft.error = None;
            if let Some(setup) = reply.get("setup").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()) {
                app.camcraft.selected = Some(setup);
            }
            app.camcraft.report = Some(reply.get("project").cloned().unwrap_or(reply));
            app.camcraft.reported_for = Some((app.session.uid, app.session.revision));
        }
        Err(e) => {
            let text = plain_error(&e);
            app.set_status(text.clone(), true);
            app.camcraft.error = Some(text);
            refresh(app);
        }
    }
}

/// A refusal in the card's words: a parameter refusal without the command id in front.
fn plain_error(e: &solidcraft_engine::EngineError) -> String {
    match e {
        solidcraft_engine::EngineError::BadParams { msg, .. } => msg.clone(),
        other => other.to_string(),
    }
}

/// The CamCraft project saves with the design: edits are written straight away once the design
/// has a file, so only the design's first save (or a Save As to a new file) is left to catch here.
/// Only a project this session has used is written, so a design that never opened CamCraft gets
/// no project file beside it.
fn save_with_design(app: &mut SolveApp) {
    let now = (app.session.uid, app.session.path.clone());
    if app.camcraft.seen_file.as_ref() == Some(&now) {
        return;
    }
    let before = app.camcraft.seen_file.replace(now.clone());
    let same_design = before.is_some_and(|(uid, _)| uid == now.0);
    let used = app.camcraft.reported_for.is_some_and(|(uid, _)| uid == now.0);
    if same_design && used && now.1.is_some() {
        run(app, "machining.save", &json!({}));
    }
}

/// Reads the project again (after a refusal, or when the design changed).
fn refresh(app: &mut SolveApp) {
    if let Ok(reply) = app.session.execute("machining.project", &json!({})) {
        app.camcraft.report = Some(reply);
    }
    app.camcraft.reported_for = Some((app.session.uid, app.session.revision));
}

/// The setups in a report; a setup the card can't read is left out.
fn setups(report: &Value) -> Vec<SetupView> {
    report
        .get("setups")
        .and_then(Value::as_array)
        .map(|s| s.iter().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect())
        .unwrap_or_default()
}

/// The card's rows: each setup's name.
#[cfg(test)]
fn setup_names(report: &Value) -> Vec<String> {
    setups(report).into_iter().map(|s| s.name).collect()
}

/// The setup the card edits: the chosen one, else the first.
fn chosen(app: &SolveApp, all: &[SetupView]) -> Option<SetupView> {
    let selected = app.camcraft.selected;
    all.iter().find(|s| Some(s.id) == selected).or_else(|| all.first()).cloned()
}

/// What the card asks the engine to do after drawing.
enum Action {
    Run(&'static str, Value),
    Select(u32),
}

/// `mm` with two decimals, trailing zeros dropped.
fn mm(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Draws the CamCraft card while it is open.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    save_with_design(app);
    tools::show(app, ctx);
    if !app.camcraft.open {
        return;
    }
    if app.camcraft.reported_for != Some((app.session.uid, app.session.revision)) {
        refresh(app);
    }
    let report = app.camcraft.report.clone().unwrap_or(Value::Null);
    let all = setups(&report);
    let setup = chosen(app, &all);
    let sidecar = report.get("sidecar").and_then(Value::as_str).map(str::to_string);
    let saved = report.get("saved").and_then(Value::as_bool).unwrap_or(true);
    let kept = match (&sidecar, saved) {
        (Some(path), true) => tr!(app, "ui.camcraft.kept_in", file = path).to_string(),
        (Some(path), false) => tr!(app, "ui.camcraft.not_written", file = path).to_string(),
        (None, _) => tr!(app, "ui.camcraft.save_design_first").to_string(),
    };
    let text = Texts::new(app);
    // The chosen setup's size and zero, worded with their values.
    let stock_line = setup.as_ref().and_then(|s| s.stock_box).map(|b| {
        let [x, y, z] = b.size();
        tr!(app, "ui.camcraft.stock_size", x = &mm(x), y = &mm(y), z = &mm(z)).to_string()
    });
    let origin_line = setup
        .as_ref()
        .and_then(|s| s.origin_point)
        .map(|[x, y, z]| tr!(app, "ui.camcraft.origin_at", x = &mm(x), y = &mm(y), z = &mm(z)).to_string());
    let lines = (stock_line, origin_line);
    let error = app.camcraft.error.clone();
    let draft = app.camcraft.draft;
    let mut actions: Vec<Action> = Vec::new();
    let mut new_draft = draft;
    let closed = ui_kit::Window::new(egui::Id::unique("sc_camcraft"), "list", TAB_LABEL).show_body(ctx, |ui| {
        ui_kit::text(ui, &text.setups, ui_kit::Text::Heading("camcraft_setups"));
        if all.is_empty() {
            ui_kit::text(ui, &text.no_setups, ui_kit::Text::Note("camcraft_no_setups"));
        }
        if let Some(setup) = &setup {
            let names: Vec<&str> = all.iter().map(|s| s.name.as_str()).collect();
            let mut index = all.iter().position(|s| s.id == setup.id).unwrap_or(0);
            if ui_kit::choice_row(ui, &text.setup, "camcraft_setup", &mut index, &names).changed()
                && let Some(s) = all.get(index)
            {
                actions.push(Action::Select(s.id));
            }
        }
        ui.horizontal(|ui| {
            if ui_kit::button(ui, text.new_setup.as_str(), ui_kit::Button::Small).clicked() {
                actions.push(Action::Run("machining.setup.add", json!({})));
            }
            if let Some(setup) = &setup
                && ui_kit::button(ui, text.remove_setup.as_str(), ui_kit::Button::Small).clicked()
            {
                actions.push(Action::Run("machining.setup.remove", json!({"setup": setup.id})));
            }
        });
        if let Some(setup) = &setup {
            setup_fields(ui, &text, setup, &lines, draft, &mut new_draft, &mut actions);
        }
        ui_kit::text(ui, &text.operations, ui_kit::Text::Heading("camcraft_operations"));
        ui_kit::text(ui, &text.no_operations, ui_kit::Text::Note("camcraft_no_operations"));
        if let Some(error) = &error {
            ui_kit::text(ui, error, ui_kit::Text::Error("camcraft_error"));
        }
        ui_kit::text(ui, &kept, ui_kit::Text::Note("camcraft_kept"));
    });
    app.camcraft.draft = new_draft;
    for action in actions {
        match action {
            Action::Select(id) => {
                app.camcraft.selected = Some(id);
                app.camcraft.draft = None;
            }
            Action::Run(id, params) => {
                app.camcraft.draft = None;
                run(app, id, &params);
            }
        }
    }
    if closed {
        app.camcraft.open = false;
        app.camcraft.draft = None;
    }
}

/// The card's words, read once a frame.
struct Texts {
    setups: String,
    setup: String,
    no_setups: String,
    new_setup: String,
    remove_setup: String,
    operations: String,
    no_operations: String,
    stock: String,
    stock_mode: String,
    from_model: String,
    fixed: String,
    side: String,
    top: String,
    bottom: String,
    size_x: String,
    size_y: String,
    size_z: String,
    origin: String,
    corner: String,
    corners: [String; 5],
    height: String,
    heights: [String; 2],
}

impl Texts {
    fn new(app: &SolveApp) -> Self {
        Texts {
            setups: tr!(app, "ui.camcraft.setups").to_string(),
            setup: tr!(app, "ui.camcraft.setup").to_string(),
            no_setups: tr!(app, "ui.camcraft.no_setups").to_string(),
            new_setup: tr!(app, "cmd.machining.setup.add").to_string(),
            remove_setup: tr!(app, "cmd.machining.setup.remove").to_string(),
            operations: tr!(app, "ui.camcraft.operations").to_string(),
            no_operations: tr!(app, "ui.camcraft.no_operations").to_string(),
            stock: tr!(app, "ui.camcraft.stock").to_string(),
            stock_mode: tr!(app, "ui.camcraft.stock_mode").to_string(),
            from_model: tr!(app, "ui.camcraft.from_model").to_string(),
            fixed: tr!(app, "ui.camcraft.fixed_size").to_string(),
            side: tr!(app, "ui.camcraft.side_margin").to_string(),
            top: tr!(app, "ui.camcraft.top_margin").to_string(),
            bottom: tr!(app, "ui.camcraft.bottom_margin").to_string(),
            size_x: tr!(app, "ui.camcraft.size_x").to_string(),
            size_y: tr!(app, "ui.camcraft.size_y").to_string(),
            size_z: tr!(app, "ui.camcraft.size_z").to_string(),
            origin: tr!(app, "ui.camcraft.work_origin").to_string(),
            corner: tr!(app, "ui.camcraft.origin_corner").to_string(),
            corners: [
                tr!(app, "ui.camcraft.front_left").to_string(),
                tr!(app, "ui.camcraft.front_right").to_string(),
                tr!(app, "ui.camcraft.back_left").to_string(),
                tr!(app, "ui.camcraft.back_right").to_string(),
                tr!(app, "ui.camcraft.centre").to_string(),
            ],
            height: tr!(app, "ui.camcraft.origin_height").to_string(),
            heights: [tr!(app, "ui.camcraft.stock_top").to_string(), tr!(app, "ui.camcraft.stock_bottom").to_string()],
        }
    }
}

/// A length row: drags change the draft, a finished edit sends it.
fn length_row(ui: &mut egui::Ui, label: &str, value: &mut f64, range: std::ops::RangeInclusive<f64>) -> (bool, bool) {
    ui_kit::row(ui, label, |ui| {
        let r = ui_kit::bounded_length_field(ui, value, "mm", 2, range, 0.1);
        (r.changed(), r.drag_stopped() || (r.changed() && !r.dragged()))
    })
}

/// The chosen setup's stock and origin rows.
fn setup_fields(
    ui: &mut egui::Ui,
    text: &Texts,
    setup: &SetupView,
    (stock_line, origin_line): &(Option<String>, Option<String>),
    draft: Option<(u32, Stock)>,
    new_draft: &mut Option<(u32, Stock)>,
    actions: &mut Vec<Action>,
) {
    let mut stock = draft.filter(|(id, _)| *id == setup.id).map_or(setup.stock, |(_, s)| s);
    ui_kit::text(ui, &text.stock, ui_kit::Text::Heading("camcraft_stock"));
    let modes = [text.from_model.as_str(), text.fixed.as_str()];
    let mut mode = usize::from(matches!(stock, Stock::Fixed { .. }));
    if ui_kit::choice_row(ui, &text.stock_mode, "camcraft_stock_mode", &mut mode, &modes).changed() {
        // A fixed block starts at the size the stock has now, so nothing jumps.
        let next = match (mode, setup.stock_box) {
            (1, Some(b)) => {
                let [x, y, z] = b.size();
                Stock::Fixed { x, y, z }
            }
            (1, None) => Stock::Fixed { x: 100.0, y: 100.0, z: 20.0 },
            _ => Stock::default(),
        };
        actions.push(Action::Run("machining.setup.edit", json!({"setup": setup.id, "stock": next})));
        return;
    }
    let (mut changed, mut send) = (false, false);
    let mut track = |(c, s): (bool, bool)| {
        changed |= c;
        send |= s;
    };
    match &mut stock {
        Stock::FromModel { side, top, bottom } => {
            let margin = 0.0..=solidcraft_feature_machining::setup::MAX_MARGIN;
            track(length_row(ui, &text.side, side, margin.clone()));
            track(length_row(ui, &text.top, top, margin.clone()));
            track(length_row(ui, &text.bottom, bottom, margin));
        }
        Stock::Fixed { x, y, z } => {
            let size = solidcraft_feature_machining::setup::MIN_STOCK..=solidcraft_feature_machining::setup::MAX_STOCK;
            track(length_row(ui, &text.size_x, x, size.clone()));
            track(length_row(ui, &text.size_y, y, size.clone()));
            track(length_row(ui, &text.size_z, z, size));
        }
    }
    if changed {
        *new_draft = Some((setup.id, stock));
    }
    if send {
        actions.push(Action::Run("machining.setup.edit", json!({"setup": setup.id, "stock": stock})));
    }
    if let Some(line) = stock_line {
        ui_kit::text(ui, line, ui_kit::Text::Note("camcraft_stock_size"));
    }
    if let Some(problem) = &setup.problem {
        ui_kit::text(ui, problem, ui_kit::Text::Error("camcraft_stock_problem"));
    }

    ui_kit::text(ui, &text.origin, ui_kit::Text::Heading("camcraft_origin"));
    let corners: Vec<&str> = text.corners.iter().map(String::as_str).collect();
    let mut corner = CORNERS.iter().position(|c| *c == setup.origin.corner).unwrap_or(0);
    let heights: Vec<&str> = text.heights.iter().map(String::as_str).collect();
    let mut height = HEIGHTS.iter().position(|h| *h == setup.origin.height).unwrap_or(0);
    let corner_changed = ui_kit::choice_row(ui, &text.corner, "camcraft_origin_corner", &mut corner, &corners).changed();
    let height_changed = ui_kit::choice_row(ui, &text.height, "camcraft_origin_height", &mut height, &heights).changed();
    if corner_changed || height_changed {
        let origin =
            WorkOrigin { corner: CORNERS.get(corner).copied().unwrap_or_default(), height: HEIGHTS.get(height).copied().unwrap_or_default() };
        actions.push(Action::Run("machining.setup.edit", json!({"setup": setup.id, "origin": origin})));
    }
    if let Some(line) = origin_line {
        ui_kit::text(ui, line, ui_kit::Text::Note("camcraft_origin_at"));
    }
}

/// While the card is open: the chosen setup's stock box and its work zero's axes.
pub(crate) fn paint(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    if !app.camcraft.open {
        return;
    }
    let Some(report) = &app.camcraft.report else {
        return;
    };
    let all = setups(report);
    let Some(setup) = chosen(app, &all) else {
        return;
    };
    let Some(stock) = setup.stock_box else {
        return;
    };
    let t = solidcraft_theme::Tokens::get();
    let edge = egui::Stroke::new(1.25, t.accent);
    for (a, b) in stock.edges() {
        if let (Some(a), Some(b)) = (proj.on_screen_at(a), proj.on_screen_at(b)) {
            painter.line_segment([a, b], edge);
        }
    }
    let Some(o) = setup.origin_point else {
        return;
    };
    let size = stock.size();
    let reach = (size[0].max(size[1]).max(size[2]) * 0.2).clamp(5.0, 100.0);
    let Some(at) = proj.on_screen_at(o) else {
        return;
    };
    for (axis, colour) in [([reach, 0.0, 0.0], t.axis_x), ([0.0, reach, 0.0], t.axis_y), ([0.0, 0.0, reach], t.axis_z)] {
        if let Some(tip) = proj.on_screen_at([o[0] + axis[0], o[1] + axis[1], o[2] + axis[2]]) {
            painter.line_segment([at, tip], egui::Stroke::new(2.0, colour));
        }
    }
    painter.circle_filled(at, 3.5, t.accent);
}

#[cfg(test)]
mod tests;
