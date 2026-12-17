#![windows_subsystem = "windows"]

mod reduce;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui;
use reduce::{Level, Mode, fmt_size};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const MB: u64 = 1024 * 1024;
/// Same red as the icon (#E20612).
const LOGO_RED: egui::Color32 = egui::Color32::from_rgb(226, 6, 18);

/// The LG1050_JW font, used for the "PDFres" name at the top (same font as the icon).
fn logo_family() -> egui::FontFamily {
    egui::FontFamily::Name("lg1050".into())
}

fn install_logo_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "LG1050_JW".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../assets/LG1050_JW.ttf"))),
    );
    fonts.families.insert(logo_family(), vec!["LG1050_JW".to_owned()]);
    ctx.set_fonts(fonts);
}

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Mb3,
    Mb4,
    Mb5,
    Custom,
    High,
    Medium,
    Low,
}

enum Msg {
    Status(usize, String),
    Done(usize, Result<reduce::Outcome, String>),
    Finished,
}

#[derive(Clone)]
enum State {
    Waiting,
    Working(String),
    Ok(String),
    Warn(String),
    Err(String),
}

struct Item {
    path: PathBuf,
    size: u64,
    state: State,
}

struct App {
    items: Vec<Item>,
    choice: Choice,
    custom_mb: f32,
    same_folder: bool,
    out_dir: Option<PathBuf>,
    rx: Option<Receiver<Msg>>,
    done: usize,
}

impl App {
    fn new(initial: Vec<PathBuf>) -> Self {
        let mut app = Self {
            items: Vec::new(),
            choice: Choice::Mb4,
            custom_mb: 2.0,
            same_folder: true,
            out_dir: None,
            rx: None,
            done: 0,
        };
        app.add_paths(initial);
        app
    }

    fn busy(&self) -> bool {
        self.rx.is_some()
    }

    fn mode(&self) -> Mode {
        match self.choice {
            Choice::Mb3 => Mode::Target(3 * MB),
            Choice::Mb4 => Mode::Target(4 * MB),
            Choice::Mb5 => Mode::Target(5 * MB),
            Choice::Custom => Mode::Target((self.custom_mb as f64 * MB as f64) as u64),
            Choice::High => Mode::Quality(Level::High),
            Choice::Medium => Mode::Quality(Level::Medium),
            Choice::Low => Mode::Quality(Level::Low),
        }
    }

    /// Adds PDF files; folders are searched (one level) for PDFs.
    fn add_paths(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for p in paths {
            if p.is_dir() {
                let mut found: Vec<PathBuf> =
                    std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()).filter(|f| is_pdf(f)).collect();
                found.sort();
                for f in found {
                    self.push(f);
                }
            } else if is_pdf(&p) {
                self.push(p);
            }
        }
    }

    fn push(&mut self, path: PathBuf) {
        if self.items.iter().any(|i| i.path == path) {
            return;
        }
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        self.items.push(Item { path, size, state: State::Waiting });
    }

    fn start(&mut self, ctx: &egui::Context) {
        let files: Vec<PathBuf> = self.items.iter().map(|i| i.path.clone()).collect();
        for i in &mut self.items {
            i.state = State::Waiting;
        }
        let mode = self.mode();
        let out_dir = if self.same_folder { None } else { self.out_dir.clone() };
        let (tx, rx) = channel::<Msg>();
        let ctx = ctx.clone();
        self.done = 0;
        std::thread::spawn(move || {
            for (n, file) in files.iter().enumerate() {
                let send = |m: Msg, tx: &Sender<Msg>| {
                    let _ = tx.send(m);
                    ctx.request_repaint();
                };
                let tx2 = tx.clone();
                let ctx2 = ctx.clone();
                let progress = move |s: String| {
                    let _ = tx2.send(Msg::Status(n, s));
                    ctx2.request_repaint();
                };
                let result = reduce::reduce_file(file, out_dir.as_deref(), mode, &progress);
                send(Msg::Done(n, result), &tx);
            }
            let _ = tx.send(Msg::Finished);
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }

    fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        let mut finished = false;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Status(n, s) => self.items[n].state = State::Working(s),
                Msg::Done(n, r) => {
                    self.done += 1;
                    self.items[n].state = match r {
                        Ok(o) => {
                            let pct = 100.0 - o.new_size as f64 * 100.0 / o.old_size.max(1) as f64;
                            let mut text = format!("{} -> {}  (-{pct:.0}%)", fmt_size(o.old_size), fmt_size(o.new_size));
                            if !o.note.is_empty() {
                                text += &format!("  {}", o.note);
                            }
                            if o.reached {
                                State::Ok(text)
                            } else {
                                State::Warn(format!("{text}  - target not reached"))
                            }
                        }
                        Err(e) => State::Err(e),
                    }
                }
                Msg::Finished => finished = true,
            }
        }
        if finished {
            self.rx = None;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        self.poll();

        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() && !self.busy() {
            self.add_paths(dropped);
        }

        egui::Panel::bottom("status").show(root, |ui| {
            ui.horizontal(|ui| {
                if self.busy() {
                    ui.spinner();
                    ui.label(format!("Reducing {}/{}...", self.done + 1, self.items.len()));
                } else {
                    ui.label(format!("{} file(s) in list", self.items.len()));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.weak(format!("v{VERSION}"));
                });
            });
        });

        egui::CentralPanel::default().show(root, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("PDFres").family(logo_family()).size(34.0).color(LOGO_RED));
                ui.add_space(6.0);
                ui.weak("PDF size reducer");
            });
            ui.add_space(6.0);

            ui.add_enabled_ui(!self.busy(), |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Add PDF files...").clicked() {
                        if let Some(files) =
                            rfd::FileDialog::new().add_filter("PDF documents", &["pdf"]).set_title("Select PDF files").pick_files()
                        {
                            self.add_paths(files);
                        }
                    }
                    if ui.button("Add folder...").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().set_title("Select folder with PDF files").pick_folder() {
                            self.add_paths([dir]);
                        }
                    }
                    if ui.button("Clear list").clicked() {
                        self.items.clear();
                    }
                });
            });

            ui.add_space(4.0);
            let list_height = (ui.available_height() - 230.0).max(90.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_height(list_height);
                ui.set_width(ui.available_width());
                if self.items.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(list_height / 2.0 - 10.0);
                        ui.weak("Drop PDF files or folders here, or use 'Add PDF files...'");
                    });
                } else {
                    let mut remove = None;
                    let busy = self.busy();
                    egui::ScrollArea::vertical().id_salt("files").max_height(list_height).show(ui, |ui| {
                        for (i, it) in self.items.iter().enumerate() {
                            ui.horizontal(|ui| {
                                if ui.add_enabled(!busy, egui::Button::new("x").small()).on_hover_text("Remove").clicked() {
                                    remove = Some(i);
                                }
                                ui.label(file_name(&it.path)).on_hover_text(it.path.display().to_string());
                                ui.weak(fmt_size(it.size));
                            });
                            let v = ui.visuals().clone();
                            match &it.state {
                                State::Waiting => {}
                                State::Working(s) => {
                                    ui.horizontal(|ui| {
                                        ui.add_space(24.0);
                                        ui.spinner();
                                        ui.label(s);
                                    });
                                }
                                State::Ok(s) => indent(ui, egui::Color32::from_rgb(40, 160, 70), s),
                                State::Warn(s) => indent(ui, v.warn_fg_color, s),
                                State::Err(s) => indent(ui, v.error_fg_color, s),
                            }
                        }
                    });
                    if let Some(i) = remove {
                        self.items.remove(i);
                    }
                }
            });

            ui.add_space(8.0);
            ui.add_enabled_ui(!self.busy(), |ui| {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.strong("Reduce to maximum file size");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.choice, Choice::Mb3, "3 MB");
                        ui.radio_value(&mut self.choice, Choice::Mb4, "4 MB");
                        ui.radio_value(&mut self.choice, Choice::Mb5, "5 MB");
                        ui.radio_value(&mut self.choice, Choice::Custom, "Other:");
                        let r = ui.add(egui::DragValue::new(&mut self.custom_mb).range(0.2..=500.0).speed(0.1).suffix(" MB"));
                        if r.changed() || r.gained_focus() {
                            self.choice = Choice::Custom;
                        }
                    });
                    ui.add_space(4.0);
                    ui.strong("Or fixed compression");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.choice, Choice::High, "High quality")
                            .on_hover_text("Light compression: JPEG 80, pictures max 3000 px");
                        ui.radio_value(&mut self.choice, Choice::Medium, "Medium")
                            .on_hover_text("JPEG 60, pictures max 1800 px");
                        ui.radio_value(&mut self.choice, Choice::Low, "Smallest file")
                            .on_hover_text("Strong compression: JPEG 40, pictures max 1100 px");
                    });
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Save to:");
                    ui.radio_value(&mut self.same_folder, true, "Same folder as PDF");
                    ui.radio_value(&mut self.same_folder, false, "Other folder");
                    if !self.same_folder {
                        if ui.button("Choose...").clicked() {
                            if let Some(dir) = rfd::FileDialog::new().set_title("Output folder").pick_folder() {
                                self.out_dir = Some(dir);
                            }
                        }
                        match &self.out_dir {
                            Some(d) => ui.label(d.display().to_string()),
                            None => ui.colored_label(ui.visuals().warn_fg_color, "no folder chosen"),
                        };
                    }
                });
                ui.weak("Output is saved as \"name (reduced).pdf\"; the original is not changed.");

                ui.add_space(6.0);
                let can_start = !self.items.is_empty() && (self.same_folder || self.out_dir.is_some());
                if ui.add_enabled(can_start, egui::Button::new("Reduce PDF size").min_size(egui::vec2(150.0, 30.0))).clicked() {
                    self.start(ctx);
                }
            });
        });
    }
}

fn indent(ui: &mut egui::Ui, color: egui::Color32, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(24.0);
        ui.colored_label(color, text);
    });
}

fn is_pdf(p: &Path) -> bool {
    p.is_file() && p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Test mode: pdfres.exe --cli <file.pdf> <3|4|5|MB|high|medium|low> [out_dir]
/// Writes a line to result.txt next to the exe (no console in a windows app).
fn cli(args: &[String]) {
    let input = PathBuf::from(&args[0]);
    let mode = match args.get(1).map(String::as_str).unwrap_or("4") {
        "high" => Mode::Quality(Level::High),
        "medium" => Mode::Quality(Level::Medium),
        "low" => Mode::Quality(Level::Low),
        n => Mode::Target((n.parse::<f64>().unwrap_or(4.0) * MB as f64) as u64),
    };
    let out_dir = args.get(2).map(PathBuf::from);
    let t = std::time::Instant::now();
    let line = match reduce::reduce_file(&input, out_dir.as_deref(), mode, &|_| {}) {
        Ok(o) => format!(
            "OK {} -> {} reached={} {} [{:.1}s] {}",
            o.old_size,
            o.new_size,
            o.reached,
            o.note,
            t.elapsed().as_secs_f32(),
            o.output.display()
        ),
        Err(e) => format!("ERR {e}"),
    };
    let log = std::env::current_exe().unwrap().with_file_name("result.txt");
    let _ = std::fs::write(log, line + "\n");
}

/// Title bar / taskbar icon (same picture as the .exe icon).
fn window_icon() -> egui::IconData {
    let img = image::load_from_memory(include_bytes!("../assets/icon.png")).expect("embedded icon").into_rgba8();
    let (width, height) = img.dimensions();
    egui::IconData { rgba: img.into_raw(), width, height }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--cli") {
        cli(&args[1..]);
        return Ok(());
    }
    let initial: Vec<PathBuf> = args.into_iter().map(PathBuf::from).collect();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("PDF Size Reducer v{VERSION}"))
            .with_inner_size([640.0, 560.0])
            .with_min_inner_size([520.0, 460.0])
            .with_drag_and_drop(true)
            .with_icon(window_icon()),
        ..Default::default()
    };
    eframe::run_native("PDF Size Reducer", options, Box::new(move |cc| {
        install_logo_font(&cc.egui_ctx);
        Ok(Box::new(App::new(initial)))
    }))
}
