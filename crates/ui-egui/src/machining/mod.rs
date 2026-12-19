//! Machining (fork-only): the CAM workspace's ribbon tab, its card and its viewport overlay.
//!
//! The card lists the design's machining project and edits the chosen setup's stock and work
//! origin through `machining.*` commands; the engine keeps the project and its sidecar file
//! (`crates/engine-machining`). While the card is open the viewport shows the setup's stock box
//! and its work zero. Upstream files only name this module, its state field, the tab, the
//! overlay call and the commands that open the card, so syncing with SolidCraft stays easy.

use serde::Deserialize;
use serde_json::{Value, json};
use solidcraft_feature_machining::{
    Adaptive, Bounds, Contour, Direction, Kind, Operation, OriginCorner, OriginHeight, Pocket, Side, StepMode, Stepdown, Stock, Tabs, WorkOrigin,
};

use crate::{SolveApp, ui_kit};

mod sim;
mod tools;

/// The ribbon tab's registry name.
pub const TAB: &str = "MACHINING";

/// The ribbon tab's label, the same in every language (fork text is English only).
pub const TAB_LABEL: &str = "Machining";

/// The workspace's id, as the switcher and `workspace::enter` name it.
pub const WORKSPACE: &str = "machining";

/// The switcher's icon for the workspace.
pub const WORKSPACE_ICON: &str = "extrude_cut";

/// Commands the Machining ribbon starts through the card, so they act on the setup and tool the
/// card has chosen (a program calling them gets data and opens nothing).
pub const OPENS_CARD: &[&str] = &[
    "machining.project",
    "machining.tools.list",
    "machining.contour",
    "machining.pocket",
    "machining.adaptive",
    "machining.drill",
    "machining.simulate",
    "machining.post",
];

/// The operation editor's tabs, in order.
const EDITOR_TABS: usize = 5;
const TAB_TOOL: usize = 0;
const TAB_GEOMETRY: usize = 1;
const TAB_HEIGHTS: usize = 2;
const TAB_PASSES: usize = 3;
// The last tab, Linking, is what the editor shows past the others.

/// Whether the Machining workspace is the one showing: chosen in the switcher, and not left for
/// Render, Drawing or a plugin workspace some other way.
pub fn active(app: &SolveApp) -> bool {
    app.machining.workspace.is_some()
        && !crate::render_workspace::active(app)
        && !crate::drawing_workspace::active(app)
        && !crate::workspace::sheet_scope(app)
        && crate::plugin_workspaces::active_id(app).is_none()
}

/// Switches to the Machining workspace: the design's model with Machining's own ribbon and card.
/// The design tab that was showing comes back when the workspace is left.
pub(crate) fn enter_workspace(app: &mut SolveApp) {
    if app.machining.workspace.is_none() {
        let previous = if app.ui.tab == TAB { "MODEL".to_string() } else { app.ui.tab.clone() };
        app.machining.workspace = Some(previous);
    }
    app.ui.tab = TAB.to_string();
    app.ui.ribbon_context = None;
    app.machining.open = true;
}

/// Leaves the Machining workspace, if it was chosen: the design tab it replaced comes back and
/// the card closes.
pub(crate) fn leave_workspace(app: &mut SolveApp) {
    let Some(previous) = app.machining.workspace.take() else { return };
    if app.ui.tab == TAB {
        app.ui.tab = previous;
    }
    close_card(app);
}

/// Closes the card and forgets what it was in the middle of.
fn close_card(app: &mut SolveApp) {
    app.machining.open = false;
    app.machining.sim = None;
    app.machining.draft = None;
    app.machining.setup_name = None;
    app.machining.op_draft = None;
}

/// Fork-only messages kept in English alone: the translation checks skip them (other languages
/// fall back to English). Machining's own keys, and the fork's compact ribbon labels.
const ENGLISH_ONLY_PREFIXES: &[&str] = &["cmd.machining.", "help.machining.", "ui.machining."];
const ENGLISH_ONLY_KEYS: &[&str] = &["ACTIONS", "MACHINING", "Machining", "McMaster", "Post", "Setup"];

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
pub struct Machining {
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
    /// A setup name being typed, not yet sent: the setup and the name.
    setup_name: Option<(u32, String)>,
    /// A stock being dragged, not yet sent: the setup and its stock.
    draft: Option<(u32, Stock)>,
    /// The tool library card.
    tools: tools::ToolsCard,
    /// The design (session and file) last seen, so a first save or Save As writes the project too.
    seen_file: Option<(u64, Option<String>)>,
    /// The operation the card edits.
    operation: Option<u32>,
    /// An operation's numbers being dragged, not yet sent.
    op_draft: Option<(u32, Numbers)>,
    /// The chosen operation's toolpath, for the summary line and the drawing.
    path: Option<PathView>,
    /// What the last post wrote, worded for the card.
    posted: Option<String>,
    /// The simulation being shown, if any.
    sim: Option<sim::SimView>,
    /// While the Machining workspace is chosen: the design tab to go back to on leaving it.
    workspace: Option<String>,
    /// The operation editor's tab ([`TAB_TOOL`] and the rest).
    editor_tab: usize,
}

/// A toolpath as the card keeps it: what it was made for, its strokes and its summary.
struct PathView {
    /// The operation and the design (session and revision) it was made for.
    key: (u32, u64, u64),
    /// Each stroke: a rapid move or a cut, and its points.
    strokes: Vec<(bool, Vec<[f64; 3]>)>,
    /// Passes, cut length and minutes; or why there is no toolpath.
    summary: Result<(u64, f64, f64), String>,
}

impl Machining {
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
    #[serde(default)]
    operations: Vec<Operation>,
}

/// A ribbon command for Machining: runs it and opens the card on the result.
pub(crate) fn start(app: &mut SolveApp, id: &str) {
    // One way in: a Machining command started from elsewhere (the search, a shortcut) switches to
    // the Machining workspace first.
    if !active(app)
        && let Err(e) = crate::workspace::enter(app, WORKSPACE)
    {
        app.set_status(e, true);
        return;
    }
    if id == "machining.tools.list" {
        tools::start(app);
        return;
    }
    app.machining.open = true;
    let kind = match id {
        "machining.contour" => "contour",
        "machining.pocket" => "pocket",
        "machining.adaptive" => "adaptive",
        "machining.drill" => "drill",
        "machining.simulate" | "machining.post" => {
            refresh(app);
            let report = app.machining.report.clone().unwrap_or(Value::Null);
            match chosen(app, &setups(&report)) {
                Some(setup) if id == "machining.post" => post(app, setup.id),
                Some(setup) => {
                    app.machining.error = None;
                    sim::run(app, setup.id, None);
                }
                None => app.machining.error = Some(tr!(app, "ui.machining.no_setups").to_string()),
            }
            return;
        }
        _ => {
            run(app, id, &json!({}));
            return;
        }
    };
    new_operation(app, kind);
}

/// Adds an operation of `kind` to the card's setup (a new setup when there is none), cutting with
/// the chosen operation's tool, else the library's first; its face is the one picked in the design.
fn new_operation(app: &mut SolveApp, kind: &str) {
    refresh(app);
    let report = app.machining.report.clone().unwrap_or(Value::Null);
    let setup = match chosen(app, &setups(&report)) {
        Some(setup) => setup,
        None => {
            run(app, "machining.setup.add", &json!({}));
            let report = app.machining.report.clone().unwrap_or(Value::Null);
            let Some(setup) = chosen(app, &setups(&report)) else { return };
            setup
        }
    };
    let library = tools::library(app);
    let tool = chosen_operation(app, &setup)
        .map(|o| o.tool.id)
        .filter(|id| library.iter().any(|(t, _)| t == id))
        .or_else(|| library.first().map(|(t, _)| *t));
    let Some(tool) = tool else {
        app.machining.error = Some(tr!(app, "ui.machining.library_empty").to_string());
        return;
    };
    app.machining.sim = None;
    app.machining.op_draft = None;
    app.machining.editor_tab = TAB_GEOMETRY;
    run(app, "machining.operation.add", &json!({"setup": setup.id, "tool": tool, "kind": kind}));
}

/// Runs `id` and refreshes the card from the project it reports.
fn run(app: &mut SolveApp, id: &str, params: &Value) {
    match app.session.execute(id, params) {
        Ok(reply) => {
            app.machining.error = None;
            if let Some(setup) = reply.get("setup").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()) {
                app.machining.selected = Some(setup);
            }
            if let Some(op) = reply.get("operation").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()) {
                app.machining.operation = Some(op);
            }
            app.machining.path = None;
            app.machining.posted = None;
            app.machining.report = Some(reply.get("project").cloned().unwrap_or(reply));
            app.machining.reported_for = Some((app.session.uid, app.session.revision));
        }
        Err(e) => {
            let text = plain_error(&e);
            app.set_status(text.clone(), true);
            app.machining.error = Some(text);
            refresh(app);
        }
    }
}

/// Writes the setup's GRBL program beside the design, and says where.
fn post(app: &mut SolveApp, setup: u32) {
    match app.session.execute("machining.post", &json!({"setup": setup})) {
        Ok(reply) => {
            let file = reply.get("file").and_then(Value::as_str).unwrap_or_default();
            let lines = reply.get("lines").and_then(Value::as_u64).unwrap_or(0);
            let minutes = reply.get("minutes").and_then(Value::as_f64).unwrap_or(0.0);
            let changes = reply.get("tool_changes").and_then(Value::as_u64).unwrap_or(0);
            let mut text = tr!(app, "ui.machining.posted", file = file, lines = &lines.to_string(), minutes = &format!("{minutes:.1}")).to_string();
            if changes > 0 {
                text.push(' ');
                text.push_str(&tr!(app, "ui.machining.posted_changes", count = &changes.to_string()));
            }
            app.set_status(text.clone(), false);
            app.machining.error = None;
            app.machining.posted = Some(text);
        }
        Err(e) => {
            let text = plain_error(&e);
            app.set_status(text.clone(), true);
            app.machining.error = Some(text);
            app.machining.posted = None;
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

/// The machining project saves with the design: edits are written straight away once the design
/// has a file, so only the design's first save (or a Save As to a new file) is left to catch here.
/// Only a project this session has used is written, so a design that never opened Machining gets
/// no project file beside it.
fn save_with_design(app: &mut SolveApp) {
    let now = (app.session.uid, app.session.path.clone());
    if app.machining.seen_file.as_ref() == Some(&now) {
        return;
    }
    let before = app.machining.seen_file.replace(now.clone());
    let same_design = before.is_some_and(|(uid, _)| uid == now.0);
    let used = app.machining.reported_for.is_some_and(|(uid, _)| uid == now.0);
    if same_design && used && now.1.is_some() {
        run(app, "machining.save", &json!({}));
    }
}

/// Reads the project again (after a refusal, or when the design changed).
fn refresh(app: &mut SolveApp) {
    if let Ok(reply) = app.session.execute("machining.project", &json!({})) {
        app.machining.report = Some(reply);
    }
    app.machining.reported_for = Some((app.session.uid, app.session.revision));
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
    let selected = app.machining.selected;
    all.iter().find(|s| Some(s.id) == selected).or_else(|| all.first()).cloned()
}

/// What the card asks the engine to do after drawing.
enum Action {
    Run(&'static str, Value),
    Select(u32),
    SelectOperation(u32),
    /// Posts the setup for GRBL.
    Post(u32),
    /// Shows another tab of the operation editor.
    EditorTab(usize),
}

/// `mm` with two decimals, trailing zeros dropped.
fn mm(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Draws the Machining card while it is open.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    save_with_design(app);
    tools::show(app, ctx);
    if !app.machining.open {
        return;
    }
    if app.machining.reported_for != Some((app.session.uid, app.session.revision)) {
        refresh(app);
    }
    let report = app.machining.report.clone().unwrap_or(Value::Null);
    let all = setups(&report);
    let setup = chosen(app, &all);
    sim::forget_stale(app, setup.as_ref().map(|s| s.id));
    sim::tick(app, ctx);
    let sidecar = report.get("sidecar").and_then(Value::as_str).map(str::to_string);
    let saved = report.get("saved").and_then(Value::as_bool).unwrap_or(true);
    let kept = match (&sidecar, saved) {
        (Some(path), true) => tr!(app, "ui.machining.kept_in", file = path).to_string(),
        (Some(path), false) => tr!(app, "ui.machining.not_written", file = path).to_string(),
        (None, _) => tr!(app, "ui.machining.save_design_first").to_string(),
    };
    let text = Texts::new(app);
    // The chosen setup's size and zero, worded with their values.
    let stock_line = setup.as_ref().and_then(|s| s.stock_box).map(|b| {
        let [x, y, z] = b.size();
        tr!(app, "ui.machining.stock_size", x = &mm(x), y = &mm(y), z = &mm(z)).to_string()
    });
    let origin_line = setup
        .as_ref()
        .and_then(|s| s.origin_point)
        .map(|[x, y, z]| tr!(app, "ui.machining.origin_at", x = &mm(x), y = &mm(y), z = &mm(z)).to_string());
    let lines = (stock_line, origin_line);
    let op = setup.as_ref().and_then(|s| chosen_operation(app, s));
    let library = if setup.is_some() { tools::library(app) } else { Vec::new() };
    if let Some(op) = &op {
        ensure_path(app, op.id);
    }
    let summary = app.machining.path.as_ref().map(|p| match &p.summary {
        Ok((passes, cut, minutes)) => {
            Ok(tr!(app, "ui.machining.path_summary", passes = &passes.to_string(), length = &mm(*cut), minutes = &format!("{minutes:.1}"))
                .to_string())
        }
        Err(e) => Err(e.clone()),
    });
    let op_draft = app.machining.op_draft;
    let passes = app.machining.path.as_ref().and_then(|p| p.summary.as_ref().ok().map(|(n, _, _)| *n));
    let posted = app.machining.posted.clone();
    let editor_tab = app.machining.editor_tab;
    let mut new_op_draft = op_draft;
    let error = app.machining.error.clone();
    let draft = app.machining.draft;
    let mut actions: Vec<Action> = Vec::new();
    let mut sim_actions: Vec<sim::SimAction> = Vec::new();
    let sim_text = sim::SimTexts::new(app);
    let sim_view = app.machining.sim.as_ref();
    let mut new_draft = draft;
    // The name field shows what is being typed, else the setup's own name (Setup N to start).
    let mut name_edit = app
        .machining
        .setup_name
        .clone()
        .filter(|(id, _)| setup.as_ref().is_some_and(|s| s.id == *id))
        .map(|(_, n)| n)
        .or_else(|| setup.as_ref().map(|s| s.name.clone()))
        .unwrap_or_default();
    let mut name_typed = false;
    let closed = ui_kit::Window::new(egui::Id::unique("sc_machining"), "list", TAB_LABEL).show_body(ctx, |ui| {
        scrolling(ui, "machining_card", |ui| {
            ui_kit::text(ui, &text.setups, ui_kit::Text::Heading("machining_setups"));
            if all.is_empty() {
                ui_kit::text(ui, &text.no_setups, ui_kit::Text::Note("machining_no_setups"));
            }
            if let Some(setup) = &setup {
                let names: Vec<&str> = all.iter().map(|s| s.name.as_str()).collect();
                let mut index = all.iter().position(|s| s.id == setup.id).unwrap_or(0);
                if ui_kit::choice_row(ui, &text.setup, "machining_setup", &mut index, &names).changed()
                    && let Some(s) = all.get(index)
                {
                    actions.push(Action::Select(s.id));
                }
                // Enter or leaving the field renames the setup; a blank name is refused and reverts.
                let (enter, field) = ui_kit::row(ui, &text.setup_name, |ui| ui_kit::text_field_reserving(ui, &mut name_edit, &setup.name, 0.0));
                name_typed = field.changed();
                if (enter || field.lost_focus()) && name_edit.trim() != setup.name {
                    actions.push(Action::Run("machining.setup.edit", json!({"setup": setup.id, "name": name_edit})));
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
            if let Some(setup) = &setup {
                let view = OpsView {
                    setup,
                    op: op.as_ref(),
                    library: &library,
                    summary: summary.as_ref(),
                    draft: op_draft.as_ref(),
                    posted: posted.as_deref(),
                    passes,
                    editor_tab,
                };
                operation_fields(ui, &text, &view, &mut new_op_draft, &mut actions);
                if !setup.operations.is_empty() {
                    sim::fields(ui, &sim_text, setup.id, sim_view, &mut sim_actions);
                }
            }
            if let Some(error) = &error {
                ui_kit::text(ui, error, ui_kit::Text::Error("machining_error"));
            }
            ui_kit::text(ui, &kept, ui_kit::Text::Note("machining_kept"));
        });
    });
    app.machining.draft = new_draft;
    app.machining.op_draft = new_op_draft;
    sim::apply(app, sim_actions);
    if name_typed && let Some(setup) = &setup {
        app.machining.setup_name = Some((setup.id, name_edit));
    }
    for action in actions {
        match action {
            Action::Select(id) => {
                app.machining.selected = Some(id);
                app.machining.draft = None;
                app.machining.setup_name = None;
            }
            Action::SelectOperation(id) => {
                app.machining.operation = Some(id);
                app.machining.op_draft = None;
            }
            Action::Run(id, params) => {
                app.machining.sim = None;
                app.machining.draft = None;
                app.machining.setup_name = None;
                app.machining.op_draft = None;
                run(app, id, &params);
            }
            Action::EditorTab(tab) => app.machining.editor_tab = tab,
            Action::Post(setup) => post(app, setup),
        }
    }
    if closed {
        close_card(app);
    }
}

/// A card's rows, scrolling when they would run past the window's bottom edge. The card's own
/// body only scrolls once it is taller than the whole window, but the card starts lower down.
pub(super) fn scrolling(ui: &mut egui::Ui, id: &str, body: impl FnOnce(&mut egui::Ui)) {
    let t = solidcraft_theme::Tokens::get();
    let room = (ui.ctx().content_rect().bottom() - ui.cursor().top() - t.space_24 * 2.0).max(t.control_height * 4.0);
    egui::ScrollArea::vertical().id_salt(id).max_height(room).auto_shrink([false, true]).show(ui, body);
}

/// The card's words, read once a frame.
struct Texts {
    editor_tabs: [String; EDITOR_TABS],
    tool_sizes: String,
    tool_feeds: String,
    face_cut: String,
    heights_note: String,
    linking_note: String,
    setups: String,
    setup: String,
    setup_name: String,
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
    operation: String,
    load: String,
    stepdown: String,
    step_modes: [String; 3],
    pass_count: String,
    pass_depth: String,
    step_auto: String,
    step_auto_adaptive: String,
    step_auto_drill: String,
    automatic: String,
    peck: String,
    holes: String,
    remove_operation: String,
    tool: String,
    pick_face: String,
    cut_side: String,
    sides: [String; 3],
    direction: String,
    directions: [String; 2],
    bottom_offset: String,
    stock_to_leave: String,
    clearance: String,
    tabs: String,
    tab_width: String,
    tab_height: String,
    post: String,
}

impl Texts {
    fn new(app: &SolveApp) -> Self {
        Texts {
            setups: tr!(app, "ui.machining.setups").to_string(),
            setup: tr!(app, "ui.machining.setup").to_string(),
            setup_name: tr!(app, "ui.machining.setup_name").to_string(),
            no_setups: tr!(app, "ui.machining.no_setups").to_string(),
            editor_tabs: [
                tr!(app, "ui.machining.tab_tool").to_string(),
                tr!(app, "ui.machining.tab_geometry").to_string(),
                tr!(app, "ui.machining.tab_heights").to_string(),
                tr!(app, "ui.machining.tab_passes").to_string(),
                tr!(app, "ui.machining.tab_linking").to_string(),
            ],
            tool_sizes: tr!(app, "ui.machining.tool_sizes", diameter = "{diameter}", flutes = "{flutes}", flute = "{flute}").to_string(),
            tool_feeds: tr!(app, "ui.machining.tool_feeds", rpm = "{rpm}", feed = "{feed}", plunge = "{plunge}").to_string(),
            face_cut: tr!(app, "ui.machining.face_cut", face = "{face}", body = "{body}").to_string(),
            heights_note: tr!(app, "ui.machining.heights_note").to_string(),
            linking_note: tr!(app, "ui.machining.linking_note").to_string(),
            new_setup: tr!(app, "cmd.machining.setup.add").to_string(),
            remove_setup: tr!(app, "cmd.machining.setup.remove").to_string(),
            operations: tr!(app, "ui.machining.operations").to_string(),
            no_operations: tr!(app, "ui.machining.no_operations").to_string(),
            stock: tr!(app, "ui.machining.stock").to_string(),
            stock_mode: tr!(app, "ui.machining.stock_mode").to_string(),
            from_model: tr!(app, "ui.machining.from_model").to_string(),
            fixed: tr!(app, "ui.machining.fixed_size").to_string(),
            side: tr!(app, "ui.machining.side_margin").to_string(),
            top: tr!(app, "ui.machining.top_margin").to_string(),
            bottom: tr!(app, "ui.machining.bottom_margin").to_string(),
            size_x: tr!(app, "ui.machining.size_x").to_string(),
            size_y: tr!(app, "ui.machining.size_y").to_string(),
            size_z: tr!(app, "ui.machining.size_z").to_string(),
            origin: tr!(app, "ui.machining.work_origin").to_string(),
            corner: tr!(app, "ui.machining.origin_corner").to_string(),
            corners: [
                tr!(app, "ui.machining.front_left").to_string(),
                tr!(app, "ui.machining.front_right").to_string(),
                tr!(app, "ui.machining.back_left").to_string(),
                tr!(app, "ui.machining.back_right").to_string(),
                tr!(app, "ui.machining.centre").to_string(),
            ],
            height: tr!(app, "ui.machining.origin_height").to_string(),
            heights: [tr!(app, "ui.machining.stock_top").to_string(), tr!(app, "ui.machining.stock_bottom").to_string()],
            operation: tr!(app, "ui.machining.operation").to_string(),
            load: tr!(app, "ui.machining.load").to_string(),
            stepdown: tr!(app, "ui.machining.stepdown").to_string(),
            step_modes: [
                tr!(app, "ui.machining.step_auto").to_string(),
                tr!(app, "ui.machining.step_passes").to_string(),
                tr!(app, "ui.machining.step_depth").to_string(),
            ],
            pass_count: tr!(app, "ui.machining.pass_count").to_string(),
            pass_depth: tr!(app, "ui.machining.pass_depth").to_string(),
            step_auto: tr!(app, "ui.machining.step_auto_note", depth = "{depth}").to_string(),
            step_auto_adaptive: tr!(app, "ui.machining.step_auto_adaptive", depth = "{depth}").to_string(),
            step_auto_drill: tr!(app, "ui.machining.step_auto_drill", depth = "{depth}").to_string(),
            automatic: tr!(app, "ui.machining.automatic_note").to_string(),
            peck: tr!(app, "ui.machining.peck").to_string(),
            holes: tr!(app, "ui.machining.holes", count = "{count}").to_string(),
            remove_operation: tr!(app, "cmd.machining.operation.remove").to_string(),
            tool: tr!(app, "ui.machining.tool").to_string(),
            pick_face: tr!(app, "ui.machining.pick_face").to_string(),
            cut_side: tr!(app, "ui.machining.cut_side").to_string(),
            sides: [
                tr!(app, "ui.machining.outside").to_string(),
                tr!(app, "ui.machining.inside").to_string(),
                tr!(app, "ui.machining.on_line").to_string(),
            ],
            direction: tr!(app, "ui.machining.direction").to_string(),
            directions: [tr!(app, "ui.machining.climb").to_string(), tr!(app, "ui.machining.conventional").to_string()],
            bottom_offset: tr!(app, "ui.machining.bottom_offset").to_string(),
            stock_to_leave: tr!(app, "ui.machining.stock_to_leave").to_string(),
            clearance: tr!(app, "ui.machining.clearance").to_string(),
            tabs: tr!(app, "ui.machining.tabs").to_string(),
            tab_width: tr!(app, "ui.machining.tab_width").to_string(),
            tab_height: tr!(app, "ui.machining.tab_height").to_string(),
            post: tr!(app, "cmd.machining.post").to_string(),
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
    ui_kit::text(ui, &text.stock, ui_kit::Text::Heading("machining_stock"));
    let modes = [text.from_model.as_str(), text.fixed.as_str()];
    let mut mode = usize::from(matches!(stock, Stock::Fixed { .. }));
    if ui_kit::choice_row(ui, &text.stock_mode, "machining_stock_mode", &mut mode, &modes).changed() {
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
        ui_kit::text(ui, line, ui_kit::Text::Note("machining_stock_size"));
    }
    if let Some(problem) = &setup.problem {
        ui_kit::text(ui, problem, ui_kit::Text::Error("machining_stock_problem"));
    }

    ui_kit::text(ui, &text.origin, ui_kit::Text::Heading("machining_origin"));
    let corners: Vec<&str> = text.corners.iter().map(String::as_str).collect();
    let mut corner = CORNERS.iter().position(|c| *c == setup.origin.corner).unwrap_or(0);
    let heights: Vec<&str> = text.heights.iter().map(String::as_str).collect();
    let mut height = HEIGHTS.iter().position(|h| *h == setup.origin.height).unwrap_or(0);
    let corner_changed = ui_kit::choice_row(ui, &text.corner, "machining_origin_corner", &mut corner, &corners).changed();
    let height_changed = ui_kit::choice_row(ui, &text.height, "machining_origin_height", &mut height, &heights).changed();
    if corner_changed || height_changed {
        let origin =
            WorkOrigin { corner: CORNERS.get(corner).copied().unwrap_or_default(), height: HEIGHTS.get(height).copied().unwrap_or_default() };
        actions.push(Action::Run("machining.setup.edit", json!({"setup": setup.id, "origin": origin})));
    }
    if let Some(line) = origin_line {
        ui_kit::text(ui, line, ui_kit::Text::Note("machining_origin_at"));
    }
}

/// The sides and directions in the order the card lists them.
const SIDES: [Side; 3] = [Side::Outside, Side::Inside, Side::On];
const DIRECTIONS: [Direction; 2] = [Direction::Climb, Direction::Conventional];

/// The operation the card edits: the chosen one in this setup, else the setup's first.
fn chosen_operation(app: &SolveApp, setup: &SetupView) -> Option<Operation> {
    let wanted = app.machining.operation;
    setup.operations.iter().find(|o| Some(o.id) == wanted).or_else(|| setup.operations.first()).cloned()
}

/// Makes the operation's toolpath again when the operation, the project or the design changed.
fn ensure_path(app: &mut SolveApp, operation: u32) {
    let key = (operation, app.session.uid, app.session.revision);
    if app.machining.path.as_ref().is_some_and(|p| p.key == key) {
        return;
    }
    let view = match app.session.execute("machining.toolpath", &json!({"operation": operation})) {
        Ok(reply) => read_path(key, &reply),
        Err(e) => PathView { key, strokes: Vec::new(), summary: Err(plain_error(&e)) },
    };
    app.machining.path = Some(view);
}

/// A `machining.toolpath` reply as the card keeps it; a stroke it can't read is left out.
fn read_path(key: (u32, u64, u64), reply: &Value) -> PathView {
    #[derive(Deserialize)]
    struct Stroke {
        rapid: bool,
        points: Vec<[f64; 3]>,
    }
    let strokes = reply
        .get("preview")
        .and_then(Value::as_array)
        .map(|all| all.iter().filter_map(|v| serde_json::from_value::<Stroke>(v.clone()).ok()).map(|s| (s.rapid, s.points)).collect())
        .unwrap_or_default();
    let number = |k: &str| reply.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let passes = reply.get("passes").and_then(Value::as_u64).unwrap_or(0);
    PathView { key, strokes, summary: Ok((passes, number("cut_length"), number("minutes"))) }
}

/// The stepdown choices, in the order the card offers them.
const STEP_MODES: [StepMode; 3] = [StepMode::Auto, StepMode::Passes, StepMode::Depth];

/// An operation's lengths as the card edits them; each `None` is a value its kind doesn't have.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Numbers {
    bottom_offset: f64,
    stock_to_leave: Option<f64>,
    clearance: f64,
    tabs: Option<Tabs>,
    peck: Option<f64>,
    /// Adaptive clearing: the load width (0 = automatic).
    load: Option<f64>,
    stepdown: Stepdown,
}

/// An operation's side (contours only), direction and lengths.
fn settings(kind: &Kind) -> (Option<Side>, Direction, Numbers) {
    match kind {
        Kind::Contour(c) => (
            Some(c.side),
            c.direction,
            Numbers {
                bottom_offset: c.bottom_offset,
                stock_to_leave: Some(c.stock_to_leave),
                clearance: c.clearance,
                tabs: Some(c.tabs),
                peck: None,
                load: None,
                stepdown: kind.stepdown(),
            },
        ),
        Kind::Pocket(p) => (
            None,
            p.direction,
            Numbers {
                bottom_offset: p.bottom_offset,
                stock_to_leave: Some(p.stock_to_leave),
                clearance: p.clearance,
                tabs: None,
                peck: None,
                load: None,
                stepdown: kind.stepdown(),
            },
        ),
        Kind::Drill(d) => (
            None,
            d.direction,
            Numbers {
                bottom_offset: d.bottom_offset,
                stock_to_leave: None,
                clearance: d.clearance,
                tabs: None,
                peck: Some(d.peck),
                load: None,
                stepdown: kind.stepdown(),
            },
        ),
        Kind::Adaptive(a) => (
            None,
            a.direction,
            Numbers {
                bottom_offset: a.bottom_offset,
                stock_to_leave: Some(a.stock_to_leave),
                clearance: a.clearance,
                tabs: None,
                peck: None,
                load: Some(a.load),
                stepdown: kind.stepdown(),
            },
        ),
    }
}

/// What the operations section shows.
struct OpsView<'a> {
    setup: &'a SetupView,
    op: Option<&'a Operation>,
    /// The library's tools: id and name.
    library: &'a [(u32, String)],
    /// The toolpath's summary line, or why there is none.
    summary: Option<&'a Result<String, String>>,
    draft: Option<&'a (u32, Numbers)>,
    /// What the last post wrote.
    posted: Option<&'a str>,
    /// The toolpath's pass count, when it has one.
    passes: Option<u64>,
    /// The operation editor's tab.
    editor_tab: usize,
}

/// The setup's operations: the list, the New buttons, and the chosen operation's settings.
fn operation_fields(ui: &mut egui::Ui, text: &Texts, view: &OpsView, new_draft: &mut Option<(u32, Numbers)>, actions: &mut Vec<Action>) {
    let setup = view.setup;
    ui_kit::text(ui, &text.operations, ui_kit::Text::Heading("machining_operations"));
    if let Some(op) = view.op {
        let names: Vec<&str> = setup.operations.iter().map(|o| o.name.as_str()).collect();
        let mut index = setup.operations.iter().position(|o| o.id == op.id).unwrap_or(0);
        if ui_kit::choice_row(ui, &text.operation, "machining_operation", &mut index, &names).changed()
            && let Some(o) = setup.operations.get(index)
        {
            actions.push(Action::SelectOperation(o.id));
        }
    } else {
        ui_kit::text(ui, &text.no_operations, ui_kit::Text::Note("machining_no_operations"));
        ui_kit::text(ui, &text.pick_face, ui_kit::Text::Note("machining_pick_face"));
    }
    // New operations come from the ribbon's 2D panel, cutting the face picked in the design.
    ui.horizontal(|ui| {
        if let Some(op) = view.op
            && ui_kit::button(ui, text.remove_operation.as_str(), ui_kit::Button::Small).clicked()
        {
            actions.push(Action::Run("machining.operation.remove", json!({"operation": op.id})));
        }
    });
    let Some(op) = view.op else {
        return;
    };
    let (saved_side, saved_direction, saved) = settings(&op.kind);
    let edit = |changes: Value| {
        let mut params = json!({"operation": op.id});
        if let (Value::Object(p), Value::Object(c)) = (&mut params, changes) {
            p.extend(c);
        }
        Action::Run("machining.operation.edit", params)
    };

    // The editor's tabs: what it cuts with, what it cuts, how high, how deep, and how it moves between cuts.
    let mut tab = view.editor_tab.min(EDITOR_TABS - 1);
    let tab_names: Vec<&str> = text.editor_tabs.iter().map(String::as_str).collect();
    if ui_kit::segmented(ui, &mut tab, &tab_names, ui_kit::Segments::default()) {
        actions.push(Action::EditorTab(tab));
    }

    let mut c = view.draft.filter(|(id, _)| *id == op.id).map_or(saved, |(_, c)| *c);
    let (mut changed, mut send) = (false, false);
    let mut track = |(ch, s): (bool, bool)| {
        changed |= ch;
        send |= s;
    };
    match tab {
        TAB_TOOL => {
            // The library's tools, plus the operation's own copy when the library no longer has it.
            let mut names: Vec<&str> = view.library.iter().map(|(_, n)| n.as_str()).collect();
            let mut index = view.library.iter().position(|(id, _)| *id == op.tool.id);
            if index.is_none() {
                names.push(op.tool.name.as_str());
                index = Some(names.len() - 1);
            }
            let mut index = index.unwrap_or(0);
            if ui_kit::choice_row(ui, &text.tool, "machining_op_tool", &mut index, &names).changed()
                && let Some((id, _)) = view.library.get(index)
            {
                actions.push(edit(json!({"tool": id})));
            }
            let t = &op.tool;
            let sizes = text
                .tool_sizes
                .replace("{diameter}", &mm(t.diameter))
                .replace("{flutes}", &t.flutes.to_string())
                .replace("{flute}", &mm(t.flute_length));
            ui_kit::text(ui, &sizes, ui_kit::Text::Note("machining_tool_sizes"));
            let feeds = text
                .tool_feeds
                .replace("{rpm}", &format!("{:.0}", t.cutting.spindle_rpm))
                .replace("{feed}", &format!("{:.0}", t.cutting.feed))
                .replace("{plunge}", &format!("{:.0}", t.cutting.plunge_feed));
            ui_kit::text(ui, &feeds, ui_kit::Text::Note("machining_tool_feeds"));
        }
        TAB_GEOMETRY => {
            match &op.kind {
                Kind::Drill(d) => {
                    ui_kit::text(ui, &text.holes.replace("{count}", &d.faces.len().to_string()), ui_kit::Text::Note("machining_holes"));
                }
                Kind::Contour(Contour { face, .. }) | Kind::Pocket(Pocket { face, .. }) | Kind::Adaptive(Adaptive { face, .. }) => {
                    let which = face.name.clone().unwrap_or_else(|| (face.index + 1).to_string());
                    let line = text.face_cut.replace("{face}", &which).replace("{body}", &face.body);
                    ui_kit::text(ui, &line, ui_kit::Text::Note("machining_face"));
                }
            }
            if let Some(saved_side) = saved_side {
                let sides: Vec<&str> = text.sides.iter().map(String::as_str).collect();
                let mut side = SIDES.iter().position(|s| *s == saved_side).unwrap_or(0);
                if ui_kit::choice_row(ui, &text.cut_side, "machining_op_side", &mut side, &sides).changed() {
                    actions.push(edit(json!({"side": SIDES.get(side).copied().unwrap_or_default()})));
                }
            }
            if let Some(tabs) = &mut c.tabs {
                track(ui_kit::row(ui, &text.tabs, |ui| {
                    let r = ui_kit::number_field(ui, &mut tabs.count, 0..=solidcraft_feature_machining::operation::MAX_TABS, 0.05, "");
                    (r.changed(), r.drag_stopped() || (r.changed() && !r.dragged()))
                }));
                if tabs.count > 0 {
                    track(length_row(ui, &text.tab_width, &mut tabs.width, 0.5..=100.0));
                    track(length_row(ui, &text.tab_height, &mut tabs.height, 0.1..=100.0));
                }
            }
        }
        TAB_HEIGHTS => {
            track(length_row(ui, &text.clearance, &mut c.clearance, 0.5..=500.0));
            track(length_row(ui, &text.bottom_offset, &mut c.bottom_offset, -1000.0..=1000.0));
            ui_kit::text(ui, &text.heights_note, ui_kit::Text::Note("machining_heights_note"));
        }
        TAB_PASSES => {
            let directions: Vec<&str> = text.directions.iter().map(String::as_str).collect();
            let mut direction = DIRECTIONS.iter().position(|d| *d == saved_direction).unwrap_or(0);
            if ui_kit::choice_row(ui, &text.direction, "machining_op_direction", &mut direction, &directions).changed() {
                actions.push(edit(json!({"direction": DIRECTIONS.get(direction).copied().unwrap_or_default()})));
            }
            if let Some(leave) = &mut c.stock_to_leave {
                track(length_row(ui, &text.stock_to_leave, leave, 0.0..=100.0));
            }
            // The stepdown: automatic, a number of passes or a pass depth.
            let auto_depth = match &op.kind {
                Kind::Adaptive(_) => (2.0 * op.tool.diameter).min(op.tool.flute_length),
                _ => op.tool.cutting.stepdown,
            };
            let mut mode = STEP_MODES.iter().position(|m| *m == c.stepdown.mode).unwrap_or(0);
            let modes: Vec<&str> = text.step_modes.iter().map(String::as_str).collect();
            let picked = ui_kit::row(ui, &text.stepdown, |ui| ui_kit::segmented(ui, &mut mode, &modes, ui_kit::Segments::default()));
            if picked && let Some(next) = STEP_MODES.get(mode) {
                // A count or depth not typed yet starts at what the operation cuts now.
                let mut step = c.stepdown;
                step.mode = *next;
                if step.passes == 0 {
                    step.passes = view.passes.and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0).unwrap_or(1);
                }
                if step.depth == 0.0 {
                    step.depth = auto_depth;
                }
                actions.push(edit(json!({"stepdown": step})));
            }
            match c.stepdown.mode {
                StepMode::Auto => {
                    let note = match &op.kind {
                        Kind::Adaptive(_) => &text.step_auto_adaptive,
                        Kind::Drill(_) => &text.step_auto_drill,
                        _ => &text.step_auto,
                    };
                    ui_kit::text(ui, &note.replace("{depth}", &format!("{auto_depth:.2}")), ui_kit::Text::Note("machining_step_auto"));
                    if let Some(peck) = &mut c.peck {
                        track(length_row(ui, &text.peck, peck, 0.0..=100.0));
                    }
                }
                StepMode::Passes => {
                    track(ui_kit::row(ui, &text.pass_count, |ui| {
                        let r =
                            ui_kit::number_field(ui, &mut c.stepdown.passes, 1..=solidcraft_feature_machining::operation::MAX_STEP_PASSES, 0.05, "");
                        (r.changed(), r.drag_stopped() || (r.changed() && !r.dragged()))
                    }));
                }
                StepMode::Depth => {
                    track(length_row(ui, &text.pass_depth, &mut c.stepdown.depth, 0.01..=500.0));
                }
            }
            if let Some(load) = &mut c.load {
                track(length_row(ui, &text.load, load, 0.0..=100.0));
                ui_kit::text(ui, &text.automatic, ui_kit::Text::Note("machining_automatic"));
            }
        }
        _ => {
            ui_kit::text(ui, &text.linking_note, ui_kit::Text::Note("machining_linking_note"));
        }
    }
    if send {
        let mut changes = json!({"bottom_offset": c.bottom_offset, "clearance": c.clearance});
        if let Value::Object(map) = &mut changes {
            if let Some(tabs) = c.tabs {
                map.insert("tabs".into(), json!(tabs));
            }
            if let Some(leave) = c.stock_to_leave {
                map.insert("stock_to_leave".into(), json!(leave));
            }
            if let Some(peck) = c.peck {
                map.insert("peck".into(), json!(peck));
            }
            if let Some(load) = c.load {
                map.insert("load".into(), json!(load));
            }
            if c.stepdown != saved.stepdown {
                map.insert("stepdown".into(), json!({"passes": c.stepdown.passes, "depth": c.stepdown.depth}));
            }
        }
        actions.push(edit(changes));
    } else if changed {
        *new_draft = Some((op.id, c));
    }
    match view.summary {
        Some(Ok(line)) => {
            ui_kit::text(ui, line, ui_kit::Text::Note("machining_path_summary"));
        }
        Some(Err(why)) => {
            ui_kit::text(ui, why, ui_kit::Text::Error("machining_path_problem"));
        }
        None => {}
    }
    if ui_kit::button(ui, text.post.as_str(), ui_kit::Button::Small).clicked() {
        actions.push(Action::Post(setup.id));
    }
    if let Some(posted) = view.posted {
        ui_kit::text(ui, posted, ui_kit::Text::Note("machining_posted"));
    }
}

/// While the card is open: the chosen setup's stock box and its work zero's axes.
pub(crate) fn paint(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    if !app.machining.open {
        return;
    }
    let Some(report) = &app.machining.report else {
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
    let simulated = app.machining.sim.as_ref().filter(|s| s.setup == setup.id);
    if let Some(sim) = simulated {
        sim::paint(sim, painter, proj);
    } else if let Some(path) = &app.machining.path {
        // Cuts in the sketch colour (the stock box is the accent), rapids thin and dim.
        let cut = egui::Stroke::new(1.5, t.sketch_accent);
        let rapid = egui::Stroke::new(1.0, t.text_dim);
        for (is_rapid, points) in &path.strokes {
            let stroke = if *is_rapid { rapid } else { cut };
            for pair in points.windows(2) {
                if let [a, b] = pair
                    && let (Some(a), Some(b)) = (proj.on_screen_at(*a), proj.on_screen_at(*b))
                {
                    painter.line_segment([a, b], stroke);
                }
            }
        }
    }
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
