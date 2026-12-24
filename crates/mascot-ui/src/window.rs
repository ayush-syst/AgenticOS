//! The mascot as a Windows app: a small floating window, the service and the installer.
use crate::setup;
use eframe::egui::{Ui, ViewportBuilder, Visuals, pos2};
use mascot_ui::{App, SMALL};

pub fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let has = |word: &str| args.iter().any(|a| a == word);
    let named_setup = std::env::current_exe().is_ok_and(|e| e.file_name().is_some_and(|n| n.to_string_lossy().starts_with("MascotSetup")));
    let result = match args.first().map(|a| a.to_string_lossy()).as_deref() {
        Some("serve") => agent_core::server::serve(),
        Some("run-low") => std::process::exit(worker_adapters::process::run_low(&args[1..])),
        Some("uninstall") => setup::uninstall(has("--quiet"), has("--delete-data")),
        Some("install") => setup::install(has("--quiet")),
        None if named_setup => setup::install(false),
        _ => window(),
    };
    if let Err(e) = result {
        if has("--quiet") || has("serve") {
            eprintln!("{e}"); // the window reads it
        } else {
            setup::complain(&e);
        }
        std::process::exit(1);
    }
}

fn window() -> Result<(), String> {
    let home = agent_core::data_folder();
    let _ = std::fs::create_dir_all(&home);
    let lock = std::fs::File::create(home.join("window.lock"));
    if lock.as_ref().is_ok_and(|f| f.try_lock().is_err()) {
        return Ok(()); // the mascot is already there
    }
    let window = ViewportBuilder::default()
        .with_title("Mascot")
        .with_inner_size(SMALL)
        .with_position(pos2(-4000.0, 0.0)) // moved to the corner when the screen size is known
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_resizable(false)
        .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/mascot.png")).unwrap_or_default());
    let options = eframe::NativeOptions { viewport: window, renderer: eframe::Renderer::Glow, ..Default::default() };
    eframe::run_native("Mascot", options, Box::new(|cc| Ok(Box::new(Window(App::new(&cc.egui_ctx, false)))))).map_err(|e| format!("The window did not open: {e}"))
}

struct Window(App);

impl eframe::App for Window {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.0.frame(ui);
    }
}
