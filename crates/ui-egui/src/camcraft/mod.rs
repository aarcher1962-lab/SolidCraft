//! CamCraft (fork-only): the CAM workspace's ribbon tab and its browser card.
//!
//! The card lists the design's CamCraft project (setups now; operations in later bites) and
//! runs `machining.*` commands; the engine keeps the project and its sidecar file
//! (`crates/engine-machining`). Upstream files only name this module, its state field, the tab
//! and the commands that open the card, so syncing with SolidCraft stays easy.

use serde_json::{Value, json};

use crate::{SolveApp, ui_kit};

/// The ribbon tab's registry name.
pub const TAB: &str = "CAMCRAFT";

/// The ribbon tab's label, the same in every language: a product name.
pub const TAB_LABEL: &str = "CamCraft";

/// Commands that open the CamCraft card when started from the ribbon (a program gets data).
pub const OPENS_CARD: &[&str] = &["machining.project", "machining.save", "machining.setup.add"];

/// Fork-only messages kept in English alone: the translation checks skip them (other languages
/// fall back to English). CamCraft's own keys, and the fork's compact ribbon labels.
const ENGLISH_ONLY_PREFIXES: &[&str] = &["cmd.machining.", "help.machining.", "ui.camcraft."];
const ENGLISH_ONLY_KEYS: &[&str] = &["CAMCRAFT", "CamCraft", "McMaster", "Project", "Save"];

/// Whether `key` is a fork-only message that has no translations by design.
pub fn english_only(key: &str) -> bool {
    ENGLISH_ONLY_PREFIXES.iter().any(|p| key.starts_with(p)) || ENGLISH_ONLY_KEYS.contains(&key)
}

/// The card's state, kept on the app.
#[derive(Default)]
pub struct CamCraft {
    /// The card is showing.
    open: bool,
    /// The last project report, refreshed after each command.
    report: Option<Value>,
    /// The last refusal, shown in the card until the next command.
    error: Option<String>,
}

impl CamCraft {
    /// The card is showing.
    pub fn is_open(&self) -> bool {
        self.open
    }
}

/// A ribbon command for CamCraft: runs it and opens the card on the result.
pub(crate) fn start(app: &mut SolveApp, id: &str) {
    app.camcraft.open = true;
    run(app, id, &json!({}));
}

/// Runs `id` and refreshes the card from the project it reports.
fn run(app: &mut SolveApp, id: &str, params: &Value) {
    match app.session.execute(id, params) {
        Ok(reply) => {
            app.camcraft.error = None;
            app.camcraft.report = Some(reply.get("project").cloned().unwrap_or(reply));
        }
        Err(e) => {
            let text = e.to_string();
            app.set_status(text.clone(), true);
            app.camcraft.error = Some(text);
            refresh(app);
        }
    }
}

/// Reads the project again (after a refusal, or when the design changed).
fn refresh(app: &mut SolveApp) {
    if let Ok(reply) = app.session.execute("machining.project", &json!({})) {
        app.camcraft.report = Some(reply);
    }
}

/// The card's rows: each setup's name.
fn setup_names(report: &Value) -> Vec<String> {
    report
        .get("setups")
        .and_then(Value::as_array)
        .map(|setups| setups.iter().filter_map(|s| s.get("name").and_then(Value::as_str).map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Draws the CamCraft card while it is open.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.camcraft.open {
        return;
    }
    let report = app.camcraft.report.clone().unwrap_or(Value::Null);
    let names = setup_names(&report);
    let sidecar = report.get("sidecar").and_then(Value::as_str).map(str::to_string);
    let saved = report.get("saved").and_then(Value::as_bool).unwrap_or(true);
    let title = TAB_LABEL.to_string();
    let setups_heading = tr!(app, "ui.camcraft.setups").to_string();
    let no_setups = tr!(app, "ui.camcraft.no_setups").to_string();
    let new_setup = tr!(app, "cmd.machining.setup.add").to_string();
    let operations_heading = tr!(app, "ui.camcraft.operations").to_string();
    let no_operations = tr!(app, "ui.camcraft.no_operations").to_string();
    let kept = match (&sidecar, saved) {
        (Some(path), true) => tr!(app, "ui.camcraft.kept_in", file = path).to_string(),
        (Some(path), false) => tr!(app, "ui.camcraft.not_written", file = path).to_string(),
        (None, _) => tr!(app, "ui.camcraft.save_design_first").to_string(),
    };
    let error = app.camcraft.error.clone();
    let mut clicked_new = false;
    let closed = ui_kit::Window::new(egui::Id::unique("sc_camcraft"), "list", &title).show_body(ctx, |ui| {
        ui_kit::text(ui, &setups_heading, ui_kit::Text::Heading("camcraft_setups"));
        if names.is_empty() {
            ui_kit::text(ui, &no_setups, ui_kit::Text::Note("camcraft_no_setups"));
        }
        for name in &names {
            ui_kit::text(ui, name, ui_kit::Text::Cell);
        }
        clicked_new = ui_kit::button(ui, new_setup.as_str(), ui_kit::Button::Small).clicked();
        ui_kit::text(ui, &operations_heading, ui_kit::Text::Heading("camcraft_operations"));
        ui_kit::text(ui, &no_operations, ui_kit::Text::Note("camcraft_no_operations"));
        if let Some(error) = &error {
            ui_kit::text(ui, error, ui_kit::Text::Error("camcraft_error"));
        }
        ui_kit::text(ui, &kept, ui_kit::Text::Note("camcraft_kept"));
    });
    if clicked_new {
        run(app, "machining.setup.add", &json!({}));
    }
    if closed {
        app.camcraft.open = false;
    }
}

#[cfg(test)]
mod tests;
