//! Insert McMaster-Carr Component (`parts.mcmaster`): the McMaster-Carr catalog in a panel over
//! the window, as a supplier library to insert parts from.
//!
//! This crate draws the panel's card and keeps its state; the host draws the web page into the
//! card's page area. The Windows desktop app has a web view for it (`apps/solidcraft`,
//! `mcmaster_view.rs`) and says so with [`McMaster::set_native`]; every other host opens the
//! catalog in the system browser instead, where Insert STEP takes the saved model.
//!
//! Each frame the host reads [`page_rect`] (in points; `None` while closed) and puts its web view
//! there. A STEP model saved from the catalog is handed back with [`saved`]: it is inserted
//! beside the window as Insert STEP does, not linked to the downloaded file, then selected and
//! placed with Move, and the panel closes.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::{SolveApp, file_load, ui_kit};

/// The catalog the panel opens on when the engine does not say.
const FALLBACK_URL: &str = "https://www.mcmaster.com/";

/// The panel's state, kept on the app.
#[derive(Default)]
pub struct McMaster {
    /// The panel is showing.
    open: bool,
    /// Where the web page goes this frame, in points: the card's page area, clipped to the
    /// window. `None` while the panel is closed.
    page: Option<egui::Rect>,
    /// The host draws web pages inside the window.
    native: bool,
    /// The catalog to open in the system browser on the next frame (hosts without a web view).
    browser: Option<String>,
    /// Bumped each time the panel opens, so the host knows to load the catalog afresh.
    generation: u64,
    /// An inserted model waiting for Move: the insert's reply, kept until the part has finished
    /// loading and any "stand this part up?" offer is answered ([`landed`]).
    placing: Option<Value>,
    /// When `placing` started waiting (the frame clock), for the diagnostic note while it waits.
    placing_since: Option<f64>,
    /// The diagnostic note about the wait was said once.
    placing_said: bool,
}

impl McMaster {
    /// The host can show the catalog inside the window (the Windows desktop app).
    pub fn set_native(&mut self, native: bool) {
        self.native = native;
    }

    /// The panel is showing.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Changes each time the panel opens: the host loads the catalog's home page again.
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

/// The catalog's address, as `parts.mcmaster` gives it.
pub fn url(app: &mut SolveApp) -> String {
    app.session
        .execute("parts.mcmaster", &json!({}))
        .ok()
        .and_then(|v| v.get("url").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| FALLBACK_URL.to_string())
}

/// Where the host puts its web page this frame, in points; `None` while the panel is closed.
pub fn page_rect(app: &SolveApp) -> Option<egui::Rect> {
    app.mcmaster.open.then_some(app.mcmaster.page).flatten()
}

/// The folder STEP models saved from the catalog go to: `McMaster-Carr` in SolidCraft's
/// per-user data folder, so a part inserted once can be inserted again with Insert STEP.
pub fn downloads_dir() -> Option<PathBuf> {
    solidcraft_engine::recovery::data_dir().map(|d| d.join("McMaster-Carr"))
}

/// The web view's own data (cookies, cache), beside the downloads.
pub fn web_data_dir() -> Option<PathBuf> {
    solidcraft_engine::recovery::data_dir().map(|d| d.join("McMasterWebView"))
}

/// Whether a saved file is a model this command inserts: STEP (`.step`, `.stp`).
pub fn is_step(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("step") || e.eq_ignore_ascii_case("stp"))
}

/// Started from the ribbon: show the panel, or open the catalog in the browser where the host has
/// no web view.
pub(crate) fn open(app: &mut SolveApp) {
    let url = url(app);
    if app.mcmaster.native {
        app.mcmaster.open = true;
        app.mcmaster.page = None;
        app.mcmaster.generation = app.mcmaster.generation.wrapping_add(1);
    } else {
        app.mcmaster.browser = Some(url);
        let text = tr!(app, "ui.mcmaster.opened_in_browser").to_string();
        app.set_status(text, false);
    }
}

/// Close the panel (its close button, Esc, or once a model is in).
pub fn close(app: &mut SolveApp) {
    app.mcmaster.open = false;
    app.mcmaster.page = None;
}

/// The host could not show the catalog: say why and close the panel.
pub fn host_failed(app: &mut SolveApp, why: &str) {
    close(app);
    let text = tr!(app, "ui.mcmaster.failed", error = why).to_string();
    app.set_status(text, true);
}

/// A download from the catalog finished: `path` is the file, `ok` whether it arrived whole. A STEP
/// model is inserted and placed with Move, and the panel closes; anything else leaves the panel
/// open and says to choose the STEP format.
pub fn saved(app: &mut SolveApp, path: Option<PathBuf>, ok: bool) {
    let Some(path) = path.filter(|_| ok) else {
        let text = tr!(app, "ui.mcmaster.download_failed").to_string();
        app.set_status(text, true);
        return;
    };
    if !is_step(&path) {
        let text = tr!(app, "ui.mcmaster.not_step").to_string();
        app.set_status(text, true);
        return;
    }
    let path = path.to_string_lossy().into_owned();
    let mut request = file_load::Request::new(&path, file_load::Kind::Insert);
    // The download folder is the panel's, not the design's: the part is copied in, not linked.
    request.options.insert("link".into(), json!(false));
    request.tab = Some(app.docs.active_tab());
    request.then_move = true;
    match file_load::begin_request(app, request) {
        Ok(()) => close(app),
        Err(why) => app.set_status(why, true),
    }
}

/// A model saved from the catalog has landed. Move starts on it once it is ready for it
/// ([`ready_to_place`]): a STEP file from another program often brings the offer to stand the
/// part up, which would take Move's place if Move started at once.
pub(crate) fn landed(app: &mut SolveApp, result: &Value) {
    log::info!("McMaster-Carr: inserted, Move waits for the part: {result}");
    app.mcmaster.placing = Some(result.clone());
    app.mcmaster.placing_since = None;
    app.mcmaster.placing_said = false;
}

/// The landed part has finished loading and no offer about it waits for an answer. The offer as
/// a note (which goes by itself) does not hold Move back.
fn ready_to_place(app: &SolveApp) -> bool {
    !app.file_load.busy()
        && !crate::open_meshing::active(app)
        && app.stand_up_later.is_none()
        && (app.stand_up.is_none() || crate::stand_up::note_pending(app))
}

/// Select the landed part's placement and start Move, so its widget shows on the part to put it
/// where it goes.
fn place(app: &mut SolveApp, result: &Value) {
    use solidcraft_engine::Sel;
    let bodies: Vec<String> = result
        .get("created_bodies")
        .or_else(|| result.get("bodies"))
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let path = bodies
        .first()
        .and_then(|body| crate::dialogs::occurrence_path_of_body(&app.session, body))
        .or_else(|| result.get("occurrence").and_then(Value::as_u64).map(|occurrence| vec![occurrence]));
    let selection = match path {
        Some(path) => vec![Sel::Occurrence { path }],
        None => bodies.into_iter().map(|name| Sel::Body { name }).collect(),
    };
    if selection.is_empty() {
        return;
    }
    // The design's first part is grounded as it lands, and a grounded part has no Move: a part
    // from the catalog comes in free, to be put where it goes (Ground puts it back).
    if let Some(occurrence) = result.get("occurrence").and_then(Value::as_u64)
        && app.session.doc.occurrences.iter().any(|o| o.id == occurrence && o.grounded)
        && let Err(why) = app.run("occurrence.ground", json!({ "occurrence": occurrence, "grounded": false }))
    {
        log::warn!("McMaster-Carr: could not unground the inserted part: {why}");
    }
    let picked = selection.len();
    app.session.selection = selection;
    app.start("solid.move");
    // Diagnostic while Move after a McMaster-Carr insert is being proven on Windows.
    let started = app.dialog.as_ref().and_then(|d| d.command());
    log::info!("McMaster-Carr: Move started: {started:?}, picked {picked}");
    if started != Some("solid.move") {
        let status = app.status.as_ref().map_or_else(String::new, |s| s.0.clone());
        app.set_status(format!("[McMaster test] Move did not start: dialog {started:?}, picked {picked}, status \"{status}\""), true);
    }
}

/// Draw the panel while it is open, and open the catalog in the browser when asked to.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(url) = app.mcmaster.browser.take() {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }
    // Another tool started meanwhile: the person moved on, and Move does not take its place.
    if app.mcmaster.placing.is_some() && app.dialog.is_some() {
        let open = app.dialog.as_ref().and_then(|d| d.command());
        app.set_status(format!("[McMaster test] Move skipped: {open:?} was open"), true);
        app.mcmaster.placing = None;
    }
    // Diagnostic: still waiting after a few seconds says what it waits for.
    if app.mcmaster.placing.is_some() {
        let now = ctx.input(|i| i.time);
        let since = *app.mcmaster.placing_since.get_or_insert(now);
        if now - since > 4.0 && !app.mcmaster.placing_said {
            app.mcmaster.placing_said = true;
            let status = format!(
                "[McMaster test] Move waits: loading {}, meshing {}, offer later {}, offer {}",
                app.file_load.busy(),
                crate::open_meshing::active(app),
                app.stand_up_later.is_some(),
                app.stand_up.is_some()
            );
            app.set_status(status, true);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
    if app.mcmaster.placing.is_some()
        && ready_to_place(app)
        && let Some(result) = app.mcmaster.placing.take()
    {
        place(app, &result);
    }
    if !app.mcmaster.open {
        app.mcmaster.page = None;
        return;
    }
    let screen = ctx.content_rect();
    let t = solidcraft_theme::Tokens::get();
    // Most of the window, as a catalog needs room, but never wider or taller than it is.
    let width = (screen.width() * 0.72).clamp(320.0, 1180.0);
    let height = (screen.height() * 0.66).clamp(240.0, 820.0);
    let title = tr!(app, "cmd.parts.mcmaster").to_string();
    let hint = tr!(app, "ui.mcmaster.hint").to_string();
    let loading = tr!(app, "ui.mcmaster.loading").to_string();
    let cards = (width + t.space_12 * 2.0) / t.form_card_width;
    let mut page = None;
    let closed = ui_kit::Window::new(egui::Id::unique("sc_mcmaster"), "library", &title).cards(cards).show_body(ctx, |ui| {
        ui_kit::text(ui, &hint, ui_kit::Text::Note("mcmaster_hint"));
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
        // Shown until the web view covers it, and in place of it while the page loads.
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, &loading, egui::FontId::proportional(t.font_small), t.form_dim);
        let visible = rect.intersect(ui.clip_rect());
        if visible.width() >= 1.0 && visible.height() >= 1.0 {
            page = Some(visible);
        }
    });
    app.mcmaster.page = page;
    if closed {
        close(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A STEP model saved from the catalog lands as a component with Move started on it, its
    /// widget shown, whatever the import offers afterwards (another program's file).
    #[test]
    fn a_saved_model_is_inserted_and_moved() {
        let dir = std::env::temp_dir().join(format!("solidcraft-mcmaster-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("91251A540.STEP");
        let mut src = solidcraft_engine_app::session();
        src.execute("solid.box", &json!({"length": 10, "width": 40, "height": 5})).unwrap();
        src.execute("file.export", &json!({"path": path.to_string_lossy()})).unwrap();
        // Another program's file, as McMaster-Carr's are.
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("'SolidCraft','SolidCraft'", "'SolidCraft','Example CAD'")).unwrap();

        let mut h = crate::scenario::Harness::new();
        h.app.mcmaster.set_native(true);
        h.app.start("parts.mcmaster");
        h.frames(2);
        assert!(h.app.mcmaster.is_open());
        saved(&mut h.app, Some(path.clone()), true);
        assert!(!h.app.mcmaster.is_open(), "the panel closes once the model is on its way");
        let mut log = Vec::new();
        for frame in 0..4000 {
            h.frame();
            let now =
                (h.app.file_load.busy(), h.app.dialog.as_ref().and_then(|d| d.command()), h.app.stand_up.is_some(), h.app.session.selection.len());
            if log.last().map(|(_, l)| l) != Some(&now) {
                log.push((frame, now));
            }
            // The person answers the offer, if it came (Leave it: the file's own orientation).
            if h.app.stand_up.is_some() && !crate::stand_up::note_pending(&h.app) {
                crate::stand_up::leave(&mut h.app);
            }
            if h.app.dialog.as_ref().and_then(|d| d.command()) == Some("solid.move") {
                break;
            }
        }
        // On failure: each change, as frame, (loading, dialog, stand-up offer, selected).
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.move"), "{log:?}");
    }

    #[test]
    fn only_step_models_are_inserted() {
        assert!(is_step(Path::new("91251A540.STEP")));
        assert!(is_step(Path::new("c:/parts/91251A540.stp")));
        assert!(!is_step(Path::new("91251A540.SLDPRT")));
        assert!(!is_step(Path::new("91251A540")));
    }
}
