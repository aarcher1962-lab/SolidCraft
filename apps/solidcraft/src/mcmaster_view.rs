//! Windows: the web page of Insert McMaster-Carr Component (`solidcraft_ui_egui::mcmaster`).
//!
//! The UI draws the panel's card and says where its page goes ([`mcmaster::page_rect`]); this
//! module keeps a WebView2 child window of the main window there (wry), loads the McMaster-Carr
//! catalog in it, and hands every finished download back to the UI ([`mcmaster::saved`]), which
//! inserts a STEP model and places it with Move. Pages the catalog opens in a new window load in
//! the same view instead.
//!
//! The view is made the first time the panel opens and kept, hidden, after it closes, so the
//! catalog's cookies and the page come back quickly; it goes with the app. Its data (cookies,
//! cache) lives in `McMasterWebView`, and downloads in `McMaster-Carr`, both in SolidCraft's
//! per-user data folder. If WebView2 is missing or fails, the panel closes with the reason in the
//! status line and the view is not tried again in this run.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use raw_window_handle::{HandleError, HasWindowHandle, WindowHandle};
use solidcraft_ui_egui::{SolveApp, mcmaster};
use wry::dpi::{PhysicalPosition, PhysicalSize};

/// A finished download: the file, if the system says where it went, and whether it arrived whole.
type Finished = (Option<PathBuf>, bool);

/// The main window as wry's parent: wry wants a sized handle owner, the app has a `dyn` one.
struct Parent<'a>(&'a dyn HasWindowHandle);

impl HasWindowHandle for Parent<'_> {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

/// The catalog's web view and what it has handed over.
pub struct McMasterView {
    view: Option<wry::WebView>,
    /// Kept as long as the view: it holds the view's data folder.
    _context: Option<wry::WebContext>,
    /// The panel opening the view last loaded the catalog for.
    generation: u64,
    /// Where the view was last put, in physical pixels of the main window's client area.
    bounds: Option<(i32, i32, u32, u32)>,
    /// The view could not be made: don't try again in this run.
    failed: bool,
    finished: (Sender<Finished>, Receiver<Finished>),
    /// Pages the catalog asked to open in a new window.
    popups: (Sender<String>, Receiver<String>),
}

impl Default for McMasterView {
    fn default() -> Self {
        Self { view: None, _context: None, generation: 0, bounds: None, failed: false, finished: channel(), popups: channel() }
    }
}

impl McMasterView {
    /// After the frame's UI: tell the UI this host shows web pages, put the view where the panel's
    /// page is (or hide it), and hand over finished downloads and new-window pages.
    pub fn sync(&mut self, solve: &mut SolveApp, window: &dyn HasWindowHandle, ctx: &egui::Context) {
        solve.mcmaster.set_native(!self.failed);
        while let Ok((path, ok)) = self.finished.1.try_recv() {
            mcmaster::saved(solve, path, ok);
        }
        while let Ok(url) = self.popups.1.try_recv() {
            if let Some(view) = &self.view
                && let Err(e) = view.load_url(&url)
            {
                log::warn!("McMaster-Carr: could not open {url}: {e}");
            }
        }
        let Some(page) = mcmaster::page_rect(solve) else {
            self.hide();
            return;
        };
        let ppp = ctx.pixels_per_point();
        let bounds = (
            (page.min.x * ppp).round() as i32,
            (page.min.y * ppp).round() as i32,
            (page.width() * ppp).round().max(1.0) as u32,
            (page.height() * ppp).round().max(1.0) as u32,
        );
        let generation = solve.mcmaster.generation();
        if self.view.is_none() {
            if self.failed {
                return;
            }
            let url = mcmaster::url(solve);
            match self.create(window, &url, bounds, ctx) {
                Ok(()) => {
                    self.generation = generation;
                    self.bounds = Some(bounds);
                }
                Err(why) => {
                    self.failed = true;
                    solve.mcmaster.set_native(false);
                    log::warn!("McMaster-Carr: the web view could not be made: {why}");
                    mcmaster::host_failed(solve, &why);
                }
            }
            return;
        }
        if self.generation != generation {
            // Opened again: start from the catalog's home page.
            self.generation = generation;
            let url = mcmaster::url(solve);
            if let Some(view) = &self.view
                && let Err(e) = view.load_url(&url)
            {
                log::warn!("McMaster-Carr: could not load {url}: {e}");
            }
        }
        // Hidden since the panel last closed: show it again where the page is now.
        let reopened = self.bounds.is_none();
        if self.bounds != Some(bounds)
            && let Some(view) = &self.view
        {
            match view.set_bounds(rect(bounds)) {
                Ok(()) => self.bounds = Some(bounds),
                Err(e) => log::warn!("McMaster-Carr: could not move the web view: {e}"),
            }
        }
        if reopened
            && let Some(view) = &self.view
            && let Err(e) = view.set_visible(true)
        {
            log::warn!("McMaster-Carr: could not show the web view: {e}");
        }
    }

    /// The panel closed: hide the view and give the keyboard back to the window.
    fn hide(&mut self) {
        if self.bounds.take().is_none() {
            return;
        }
        if let Some(view) = &self.view {
            if let Err(e) = view.set_visible(false) {
                log::warn!("McMaster-Carr: could not hide the web view: {e}");
            }
            if let Err(e) = view.focus_parent() {
                log::warn!("McMaster-Carr: could not give the keyboard back: {e}");
            }
        }
    }

    /// Make the view as a child of the main window at `bounds`, on `url`.
    fn create(&mut self, window: &dyn HasWindowHandle, url: &str, bounds: (i32, i32, u32, u32), ctx: &egui::Context) -> Result<(), String> {
        let downloads = mcmaster::downloads_dir();
        let mut context = wry::WebContext::new(mcmaster::web_data_dir());
        let finished = self.finished.0.clone();
        let popups = self.popups.0.clone();
        let (finished_ctx, popup_ctx) = (ctx.clone(), ctx.clone());
        let view = wry::WebViewBuilder::new_with_web_context(&mut context)
            .with_url(url)
            .with_bounds(rect(bounds))
            .with_focused(true)
            .with_clipboard(true)
            // A download goes to the panel's folder, under the name the catalog gives it.
            .with_download_started_handler(move |_url, path| {
                if let Some(dir) = &downloads {
                    if let Err(e) = std::fs::create_dir_all(dir) {
                        log::warn!("McMaster-Carr: could not make {}: {e}", dir.display());
                        return true;
                    }
                    let name = path.file_name().map(|n| n.to_os_string()).unwrap_or_else(|| "McMaster-Carr part.step".into());
                    *path = dir.join(name);
                }
                true
            })
            .with_download_completed_handler(move |_url, path, ok| {
                // The app may be idle: wake it so the next frame inserts the model.
                let _ = finished.send((path, ok));
                finished_ctx.request_repaint();
            })
            .with_new_window_req_handler(move |url, _features| {
                let _ = popups.send(url);
                popup_ctx.request_repaint();
                wry::NewWindowResponse::Deny
            })
            .build_as_child(&Parent(window))
            .map_err(|e| e.to_string())?;
        self.view = Some(view);
        self._context = Some(context);
        Ok(())
    }
}

/// wry's rectangle for `bounds` in physical pixels.
fn rect((x, y, width, height): (i32, i32, u32, u32)) -> wry::Rect {
    wry::Rect { position: PhysicalPosition::new(x, y).into(), size: PhysicalSize::new(width, height).into() }
}
