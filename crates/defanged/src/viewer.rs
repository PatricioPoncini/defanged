//! The window: a toolbar, the current page and a notice.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use defanged_ipc::{Dimensions, PageCount, PageIndex, RenderRequest, RgbaImage};
use defanged_supervisor::{Limits, Problem, Session, Update};
use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers};

use crate::dialog::FileDialog;
use crate::layout;
use crate::text;

const FONT: &[u8] = include_bytes!("../assets/roboto/Roboto-Regular.ttf");

const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const ZOOM_IN: [KeyboardShortcut; 2] = [
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Plus),
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Equals),
];
const ZOOM_OUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Minus);
const ZOOM_FIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num0);

pub(crate) struct Viewer {
    /// Creates the command that runs the worker.
    worker: Box<dyn Fn() -> Command>,
    limits: Limits,
    dialog: Option<FileDialog>,
    document: Option<Document>,
    problem: Option<(String, Problem)>,
}

struct Document {
    name: String,
    session: Session,
    pages: Option<PageCount>,
    /// The page the user wants to see, counted from 0.
    page: u32,
    /// What the user is typing in the page field.
    page_field: String,
    zoom: f32,
    /// The last request sent, until it is answered.
    pending: Option<RenderRequest>,
    shown: Option<Shown>,
}

/// The page on screen, which may be older than the one requested.
struct Shown {
    request: RenderRequest,
    size: Dimensions,
    texture: egui::TextureHandle,
}

impl Viewer {
    pub(crate) fn new(ctx: &egui::Context, worker: impl Fn() -> Command + 'static) -> Self {
        install_fonts(ctx);
        // These shortcuts zoom the document instead of the whole interface.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        Self {
            worker: Box::new(worker),
            limits: Limits::default(),
            dialog: None,
            document: None,
            problem: None,
        }
    }

    /// Opens a file, replacing the current one.
    pub(crate) fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        let name = text::display_name(&path);
        self.problem = None;
        self.document = None;
        let repaint = ctx.clone();
        let session = Session::open((self.worker)(), path, self.limits, move || {
            repaint.request_repaint();
        });
        match session {
            Ok(session) => self.document = Some(Document::new(name, session)),
            Err(problem) => self.problem = Some((name, problem)),
        }
    }

    pub(crate) fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        self.handle_input(&ctx);
        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("notice").show(ui, |ui| {
            ui.vertical_centered(|ui| ui.small(text::NOTICE));
        });
        egui::CentralPanel::default().show(ui, |ui| self.content(ui));
    }

    /// Applies everything that arrived since the last frame.
    fn receive(&mut self, ctx: &egui::Context) {
        if let Some(choice) = self.dialog.as_ref().and_then(FileDialog::poll) {
            self.dialog = None;
            if let Some(path) = choice {
                self.open(ctx, path);
            }
        }
        while let Some(document) = &mut self.document {
            match document.session.poll() {
                None => break,
                Some(Update::Opened(pages)) => document.pages = Some(pages),
                Some(Update::Page { request, image }) => document.receive(ctx, request, &image),
                Some(Update::Failed(problem)) => {
                    let name = std::mem::take(&mut document.name);
                    self.problem = Some((name, problem));
                    self.document = None;
                }
            }
        }
    }

    fn handle_input(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|input| {
            let file = input.raw.dropped_files.first()?;
            Some(file.path().to_path_buf())
        });
        if let Some(path) = dropped {
            self.open(ctx, path);
        }
        if ctx.input_mut(|input| input.consume_shortcut(&OPEN)) {
            self.choose_file(ctx);
        }
        let Some(document) = &mut self.document else {
            return;
        };
        let pressed = |shortcut| ctx.input_mut(|input| input.consume_shortcut(shortcut));
        if ZOOM_IN.iter().any(pressed) {
            document.zoom = layout::zoom_in(document.zoom);
        }
        if pressed(&ZOOM_OUT) {
            document.zoom = layout::zoom_out(document.zoom);
        }
        if pressed(&ZOOM_FIT) {
            document.zoom = 1.0;
        }
        // Leave the arrows to the page field while the user is typing in it.
        if !ctx.egui_wants_keyboard_input() {
            let key = |key| ctx.input(|input| input.key_pressed(key));
            if key(Key::ArrowRight) || key(Key::PageDown) {
                document.go_to(document.page.saturating_add(1));
            }
            if key(Key::ArrowLeft) || key(Key::PageUp) {
                document.go_to(document.page.saturating_sub(1));
            }
        }
    }

    fn choose_file(&mut self, ctx: &egui::Context) {
        if self.dialog.is_none() {
            self.dialog = FileDialog::open(ctx);
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open…").clicked() {
                self.choose_file(ui.ctx());
            }
            if let Some(document) = &mut self.document {
                document.controls(ui);
            }
        });
    }

    fn content(&mut self, ui: &mut egui::Ui) {
        if let Some(document) = &mut self.document {
            document.page(ui);
        } else if let Some((name, problem)) = &self.problem {
            centered(ui, |ui| {
                ui.heading(name);
                ui.label(text::explain(*problem));
            });
        } else {
            centered(ui, |ui| {
                ui.heading("Drop a PDF or image here");
                ui.label("or use the Open button");
            });
        }
    }
}

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

impl Document {
    fn new(name: String, session: Session) -> Self {
        Self {
            name,
            session,
            pages: None,
            page: 0,
            page_field: "1".into(),
            zoom: 1.0,
            pending: None,
            shown: None,
        }
    }

    fn receive(&mut self, ctx: &egui::Context, request: RenderRequest, image: &RgbaImage) {
        if self.pending == Some(request) {
            self.pending = None;
        }
        let size = image.dimensions();
        let side = |length: u32| usize::try_from(length).unwrap_or(0);
        let pixels = egui::ColorImage::from_rgba_unmultiplied(
            [side(size.width()), side(size.height())],
            image.pixels(),
        );
        let options = egui::TextureOptions::LINEAR;
        self.shown = Some(Shown {
            request,
            size,
            texture: ctx.load_texture("page", pixels, options),
        });
    }

    /// Goes to a page, or to the nearest one that exists.
    fn go_to(&mut self, page: u32) {
        let last = self.pages.map_or(0, |pages| pages.get().saturating_sub(1));
        self.page = page.min(last);
        self.page_field = self.page.saturating_add(1).to_string();
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        if let Some(pages) = self.pages {
            let last = pages.get().saturating_sub(1);
            if pages.get() > 1 {
                ui.separator();
                let previous = ui.add_enabled(self.page > 0, egui::Button::new("Previous"));
                if previous.clicked() {
                    self.go_to(self.page.saturating_sub(1));
                }
                let label = ui.label("Page");
                let field = egui::TextEdit::singleline(&mut self.page_field)
                    .desired_width(40.0)
                    .char_limit(6);
                if ui.add(field).labelled_by(label.id).lost_focus() {
                    let typed = self.page_field.trim().parse::<u32>();
                    // An invalid number leaves the page as it was.
                    self.go_to(typed.map_or(self.page, |number| number.saturating_sub(1)));
                }
                ui.label(format!("of {}", pages.get()));
                let next = ui.add_enabled(self.page < last, egui::Button::new("Next"));
                if next.clicked() {
                    self.go_to(self.page.saturating_add(1));
                }
            }
            ui.separator();
            if ui.button("Zoom out").clicked() {
                self.zoom = layout::zoom_out(self.zoom);
            }
            if ui.button("Fit").clicked() {
                self.zoom = 1.0;
            }
            if ui.button("Zoom in").clicked() {
                self.zoom = layout::zoom_in(self.zoom);
            }
        }
        ui.separator();
        ui.add(egui::Label::new(&self.name).truncate());
    }

    fn page(&mut self, ui: &mut egui::Ui) {
        self.request_page(ui);
        let Some(shown) = &self.shown else {
            centered(ui, |ui| {
                ui.spinner();
                ui.label("Opening in isolation…");
            });
            return;
        };
        let zoom = self.zoom;
        let is_current = shown.request.page.get() == self.page;
        let size = layout::display_size(
            shown.size,
            shown.request.bounds,
            ui.ctx().pixels_per_point(),
            zoom,
        );
        // Each page keeps its own position, so a new page starts at the top.
        let scroll = egui::ScrollArea::both().id_salt(shown.request.page.get());
        scroll.show(ui, |ui| {
            ui.centered_and_justified(|ui| {
                // Transparent images are shown on white, like paper.
                let image = egui::Image::new((shown.texture.id(), size))
                    .fit_to_exact_size(size)
                    .bg_fill(Color32::WHITE)
                    // Dim the previous page until the new one arrives.
                    .tint(if is_current { Color32::WHITE } else { Color32::GRAY });
                ui.add(image);
            });
        });
    }

    /// Asks for the current page if what is on screen is not what it should be.
    /// Waits for the previous answer, so resizing does not flood the worker.
    fn request_page(&mut self, ui: &egui::Ui) {
        if self.pages.is_none() || self.pending.is_some() {
            return;
        }
        let ctx = ui.ctx();
        let max_texture_side = ctx.input(|input| input.max_texture_side);
        let bounds = layout::render_bounds(
            ui.available_size(),
            ctx.pixels_per_point(),
            self.zoom,
            max_texture_side,
        );
        let (Some(bounds), Ok(page)) = (bounds, PageIndex::new(self.page)) else {
            return;
        };
        let request = RenderRequest { page, bounds };
        if self
            .shown
            .as_ref()
            .is_none_or(|shown| shown.request != request)
        {
            self.session.render(request);
            self.pending = Some(request);
        }
    }
}

/// Uses one font for everything. egui is built without its own fonts.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::empty();
    fonts
        .font_data
        .insert("roboto".into(), Arc::new(egui::FontData::from_static(FONT)));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.insert(family, vec!["roboto".into()]);
    }
    ctx.set_fonts(fonts);
}

/// Shows a short message in the middle of the window.
fn centered(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) {
    let space = ui.available_height() / 3.0;
    ui.vertical_centered(|ui| {
        ui.add_space(space);
        contents(ui);
    });
}

#[cfg(test)]
mod tests;
