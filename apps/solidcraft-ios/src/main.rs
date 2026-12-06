//! SolidCraft on iPad (and iPhone).
//!
//! Runs the same [`solidcraft_ui_egui::SolveApp`] as the desktop app through eframe's native
//! runner; winit's iOS backend supplies the UIKit window and touch/Pencil events, wgpu draws with
//! Metal.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod files;
#[cfg(target_os = "ios")]
mod ai;
#[cfg(any(target_os = "ios", test))]
mod ai_data;
#[cfg(target_os = "ios")]
mod keyboard;
#[cfg(target_os = "ios")]
mod pencil;
#[cfg(target_os = "ios")]
mod picker;
#[cfg(any(target_os = "ios", test))]
mod pointers;

use solidcraft_engine::Session;
use solidcraft_ui_egui::SolveApp;

/// A 32-bit float depth buffer, as on the other apps (reversed-depth viewport).
const DEPTH_BITS: u8 = 32;

struct App {
    solve: SolveApp,
    files: files::Files,
    #[cfg(target_os = "ios")]
    ai: ai::State,
    /// The view is moved left to clear the AI window while it is open.
    ai_shifted: bool,
    ai_view: Option<(solidcraft_viewport::Camera, solidcraft_viewport::Camera)>,
    frames: u32,
    synced_at: f64,
    /// The window's touches, Pencil or finger, for the app's raw pointer stream.
    #[cfg(target_os = "ios")]
    pointers: pointers::Pointers,
    #[cfg(target_os = "ios")]
    ctx: egui::Context,
    /// The safe area as UIKit last reported it (egui-winit sends it only when it changes).
    #[cfg(target_os = "ios")]
    insets: egui::SafeAreaInsets,
}

impl App {
    fn logic_inner(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.frames < 4 {
            self.frames += 1;
            let (insets, screen, content) = ctx.input(|i| (i.safe_area_insets(), i.viewport_rect(), i.content_rect()));
            note(&format!("frame {}: insets {insets:?} screen {screen:?} content {content:?}", self.frames));
        }
        // Test hook: `SIMCTL_CHILD_SOLIDCRAFT_IOS_TEST=doc.open` starts that command after start-up.
        if self.frames == 3 {
            self.frames += 1;
            if let Ok(id) = std::env::var("SOLIDCRAFT_IOS_TEST") {
                self.solve.start(&id);
            }
        }
        // Saves of a file opened from iCloud Drive (or another folder) are written back to it.
        #[cfg(target_os = "ios")]
        if picker::linked() {
            let now = ctx.input(|i| i.time);
            if now - self.synced_at >= 1.0 {
                self.synced_at = now;
                for (text, error) in picker::sync() {
                    self.solve.set_status(text, error);
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        #[cfg(target_os = "ios")]
        self.ai.tick(&mut self.solve);
        self.solve.logic(ctx);
    }
    fn raw_input_hook_inner(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        #[cfg(target_os = "ios")]
        self.fit_screen(raw);
        // The software keyboard's Return, as an Enter key press and release.
        #[cfg(target_os = "ios")]
        for _ in 0..keyboard::take_returns() {
            for pressed in [true, false] {
                raw.events.push(egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: Some(egui::Key::Enter),
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        // The pencil's double tap ends the tool in hand, as Escape does; its squeeze opens the menu.
        #[cfg(target_os = "ios")]
        {
            for _ in 0..pencil::take_taps() {
                for pressed in [true, false] {
                    raw.events.push(egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: Some(egui::Key::Escape),
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            // A squeeze opens the context menu at the Pencil's tip: a secondary click there.
            if let Some(at) = pencil::take_squeeze() {
                raw.events.push(egui::Event::PointerMoved(at));
                for pressed in [true, false] {
                    raw.events.push(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE });
                }
            }
            // Pencil mode: the Pencil draws and selects, fingers move the view, a palm is ignored.
            self.solve.raw_input_hook_with_input(_ctx, raw, self.pointers.take());
        }
        #[cfg(not(target_os = "ios"))]
        self.solve.raw_input_hook(raw);
    }
    /// Every touch goes to the raw pointer stream first, with its source (Pencil or finger).
    /// Tell egui the screen ends above the home indicator, or above a docked keyboard when one is
    /// up. SolidCraft places some panels (the timeline at the bottom) by the screen, not by the
    /// safe area, so they sat behind the home indicator and were cut off.
    #[cfg(target_os = "ios")]
    fn fit_screen(&mut self, raw: &mut egui::RawInput) {
        if let Some(insets) = raw.safe_area_insets {
            self.insets = insets;
        }
        let bottom = self.insets.0.bottom.max(keyboard::covered());
        if let Some(screen) = &mut raw.screen_rect {
            screen.max.y = (screen.max.y - bottom).max(screen.min.y + 200.0);
        }
        // No insets for egui at all: SolidCraft mixes the screen and the safe area in places, so
        // both are made the same. The status bar is hidden (Info.plist): SolidCraft places some
        // things from the screen's top (the 3D view, the timeline), and a UI moved down below the
        // status bar drew the scene 17 pt too high and pushed the timeline off the screen.
        raw.safe_area_insets = Some(egui::SafeAreaInsets::default());
    }
    #[cfg(target_os = "ios")]
    fn note_window_event(&mut self, event: &winit::event::WindowEvent) -> Option<bool> {
        self.pointers.note(event, self.ctx.pixels_per_point());
        None
    }
    fn ui_inner(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Inside the status bar, the home indicator and any rounded corners.
        #[allow(unused_mut)]
        let mut safe = ui.ctx().content_rect();
        #[cfg(target_os = "ios")]
        {
            let m = self.insets.0;
            safe.min.x += m.left;
            safe.max.x -= m.right;
            safe.min.y += m.top;
        }
        // A docked keyboard covers the bottom: the UI sits above it, so the field being typed in
        // is never hidden (a floating or split keyboard leaves the layout alone).
        // (The screen egui is told about already ends above both: `fit_screen`.)
        #[cfg(target_os = "ios")]
        {
            keyboard::install(ui.ctx());
            pencil::install(ui.ctx());
        }
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(safe));
        inner.set_clip_rect(safe);
        self.solve.ui(&mut inner);
        self.files.show(ui.ctx());
        #[cfg(target_os = "ios")]
        // The AI window rides above a docked keyboard.
        #[cfg(target_os = "ios")]
        {
            let lift = (keyboard::covered() - ui.ctx().input(|i| i.safe_area_insets().0.bottom)).max(0.0);
            self.ai.show(ui.ctx(), lift);
            // While the window is up the model is framed in the space left of it; closing puts the
            // view back (unless it was moved meanwhile).
            if self.ai.is_open() != self.ai_shifted {
                self.ai_shifted = self.ai.is_open();
                if self.ai_shifted {
                    let before = self.solve.cam;
                    let mut cam = self.solve.fitted(before);
                    cam.distance *= 1.6;
                    cam.pan(-90.0, 0.0, f64::from(safe.height()));
                    self.solve.cam = cam;
                    self.ai_view = Some((before, cam));
                } else if let Some((before, after)) = self.ai_view.take() {
                    let now = self.solve.cam;
                    if now == after {
                        self.solve.cam = before;
                    }
                }
            }
        }
    }
}

/// The stack the app's work runs on. iOS gives the main thread a fixed 1 MiB, and SolveApp alone
/// is about 260 KiB: building it (and some frames) overflowed that, so the app died at start-up.
/// The desktop's main thread has 8 MiB; this gives more, on a stack of its own for each call.
const STACK: usize = 64 * 1024 * 1024;

/// Run `f` on a stack of [`STACK`] bytes (on the calling thread).
fn big<R>(f: impl FnOnce() -> R) -> R {
    stacker::grow(STACK, f)
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        big(|| self.logic_inner(ctx, frame));
    }
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        big(|| self.raw_input_hook_inner(ctx, raw));
    }
    #[cfg(target_os = "ios")]
    fn repaint_on_window_event(&mut self, event: &winit::event::WindowEvent) -> Option<bool> {
        self.note_window_event(event)
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        big(|| self.ui_inner(ui, frame));
    }
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        big(|| storage.set_string(solidcraft_ui_egui::prefs::STORAGE_KEY, self.solve.prefs()));
    }
}

/// Where a failure is written: the simulator and device show no console, so a start that ends
/// at once leaves its reason here (the app's tmp folder).
fn note(text: &str) {
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("solidcraft-last-error.txt")) {
        let _ = writeln!(f, "{text}");
    }
}

/// Sends `log` records (eframe, winit and wgpu report start-up failures there) to the same file.
struct FileLog;

impl log::Log for FileLog {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::Level::Info
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            note(&format!("{} {}: {}", r.level(), r.target(), r.args()));
        }
    }
    fn flush(&self) {}
}

fn main() -> eframe::Result {
    if log::set_logger(&FileLog).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    std::panic::set_hook(Box::new(|info| note(&format!("panic: {info}\n{}", std::backtrace::Backtrace::force_capture()))));
    note("start");
    let result = run();
    match &result {
        Ok(()) => note("run_native returned Ok"),
        Err(e) => note(&format!("exit: {e}")),
    }
    result
}

fn run() -> eframe::Result {
    // The simulator's GPU (and some devices) offers less than wgpu's default limits (15 stage
    // variables, not 16): ask for the lesser of the two.
    let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        let base = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut d = base(adapter);
            d.required_limits = d.required_limits.or_worse_values_from(&adapter.limits());
            d
        });
    }
    // Settings live in the app's Library folder (the platform has no data directory std can find).
    let library = std::env::temp_dir().parent().map(|p| p.join("Library"));
    if let Some(dir) = &library {
        let _ = std::fs::create_dir_all(dir);
    }
    let options = eframe::NativeOptions {
        // The scene draws straight into the window's pass (`set_wgpu`), with its depth.
        depth_buffer: DEPTH_BITS,
        wgpu_options,
        persistence_path: library.map(|d| d.join("app.ron")),
        ..Default::default()
    };
    eframe::run_native(
        "SolidCraft",
        options,
        Box::new(|cc| big(|| {
            note("creating app");
            solidcraft_ui_egui::fonts::setup_fonts(&cc.egui_ctx);
            let files = files::Files::default();
            let mut app = SolveApp::new(Session::default(), files.services());
            // Apple Pencil draws, fingers navigate (Pencil mode), unless the saved settings say otherwise.
            app.preferences.pencil_mode = true;
            if let Some(prefs) = cc.storage.and_then(|s| solidcraft_ui_egui::prefs::stored(|k| s.get_string(k))) {
                app.load_prefs(&prefs);
            }
            if let Some(rs) = &cc.wgpu_render_state {
                // Straight into the window's pass, one sample, as the app has drawn since 0.18.
                app.set_wgpu(rs, DEPTH_BITS, 0, 1);
                solidcraft_ui_egui::gpu::install_picture_renderer(rs);
            }
            // The app opens on an empty design (no sample part).
            note("app created");
            let app: Box<dyn eframe::App> = Box::new(App {
                solve: app,
                files,
                #[cfg(target_os = "ios")]
                ai: ai::State::default(),
                ai_shifted: false,
                ai_view: None,
                frames: 0,
                synced_at: 0.0,
                #[cfg(target_os = "ios")]
                pointers: pointers::Pointers::default(),
                #[cfg(target_os = "ios")]
                ctx: cc.egui_ctx.clone(),
                #[cfg(target_os = "ios")]
                insets: egui::SafeAreaInsets::default(),
            });
            Ok(app)
        })),
    )
}
