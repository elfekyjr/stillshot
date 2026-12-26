use crate::{
    editor::{self, Editor, Mark, Tool},
    imaging,
    library::{self, Library, Save, Writer},
    platform::{self, Capture},
};
use ab_glyph::FontArc;
use eframe::egui::{
    self, Align, Color32, ColorImage, Layout, Pos2, Rect, RichText, Sense, Stroke, TextureHandle,
    TextureOptions, Vec2, ViewportCommand,
};
use image::{ImageFormat, Rgba, RgbaImage};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const INK: Color32 = Color32::from_rgb(237, 240, 248);
const MUTED: Color32 = Color32::from_rgb(183, 190, 203);
const ORANGE: Color32 = Color32::from_rgb(255, 164, 109);
const PANEL: Color32 = Color32::from_rgb(24, 29, 39);
const STAGE: Color32 = Color32::from_rgb(17, 21, 29);
const RIBBON: Color32 = Color32::from_rgb(28, 35, 49);
const CONTROL: Color32 = Color32::from_rgb(35, 44, 59);
const BORDER: Color32 = Color32::from_rgb(43, 54, 73);
const SELECTED: Color32 = Color32::from_rgb(63, 46, 44);

type ImageResult = imaging::Result<RgbaImage>;
enum Event {
    Capture(bool, ImageResult),
    Open(Option<PathBuf>, ImageResult),
    Saved(PathBuf, imaging::Result<()>),
    Done(imaging::Result<String>),
    Thumbnail(PathBuf, Option<ColorImage>),
}

struct Region {
    image: RgbaImage,
    texture: TextureHandle,
}

pub struct Stillshot {
    editor: Editor,
    library: Option<Library>,
    entries: Vec<PathBuf>,
    current: Option<PathBuf>,
    saved: bool,
    dirty: bool,
    queued: bool,
    save_after: Instant,
    writer: Writer,
    tx: mpsc::Sender<Event>,
    rx: mpsc::Receiver<Event>,
    texture: Option<TextureHandle>,
    logo: Option<TextureHandle>,
    thumbs: HashMap<PathBuf, TextureHandle>,
    thumbnail_pending: bool,
    tool: Tool,
    color: Color32,
    stroke: u32,
    points: Vec<(u32, u32)>,
    text_at: Option<(u32, u32)>,
    text: String,
    font: Option<FontArc>,
    zoom: usize,
    delay: u64,
    busy: bool,
    status: String,
    region: Option<Region>,
    export: usize,
    #[cfg(target_os = "macos")]
    requested_permission: bool,
    preview: Option<(PathBuf, u8)>,
    preview_name: Option<String>,
}

pub fn style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = PANEL;
    style.visuals.window_fill = PANEL;
    style.visuals.override_text_color = Some(INK);
    style.visuals.widgets.inactive.bg_fill = CONTROL;
    style.visuals.widgets.inactive.weak_bg_fill = CONTROL;
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(52, 64, 84);
    style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(52, 64, 84);
    style.visuals.widgets.inactive.corner_radius = 7.into();
    style.visuals.widgets.hovered.corner_radius = 7.into();
    style.visuals.widgets.active.corner_radius = 7.into();
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.window_corner_radius = 12.into();
    style.visuals.selection.bg_fill = Color32::from_rgb(83, 55, 43);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, ORANGE);
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 7.0);
    style.spacing.interact_size.y = 30.0;
    ctx.set_style(style);
}

impl Stillshot {
    pub fn new(cc: &eframe::CreationContext<'_>, preview: Option<PathBuf>) -> Self {
        let ctx = &cc.egui_ctx;
        style(ctx);
        let logo = image::load_from_memory(include_bytes!("../../Assets/Stillshot.png"))
            .ok()
            .map(|image| texture(ctx, "logo", &image.thumbnail(128, 128).into_rgba8()));
        let (tx, rx) = mpsc::channel();
        let write_tx = tx.clone();
        let write_ctx = ctx.clone();
        let writer = Writer::new(move |path, result| {
            let _ = write_tx.send(Event::Saved(path, result));
            write_ctx.request_repaint();
        });
        let library = if preview.is_none() {
            library::base().and_then(Library::new).map(Some)
        } else {
            Ok(None)
        };
        let status = library.as_ref().err().cloned().unwrap_or_default();
        let mut app = Self {
            editor: Editor::default(),
            library: library.ok().flatten(),
            entries: vec![],
            current: None,
            saved: false,
            dirty: false,
            queued: false,
            save_after: Instant::now(),
            writer,
            tx,
            rx,
            texture: None,
            logo,
            thumbs: HashMap::new(),
            thumbnail_pending: false,
            tool: Tool::Arrow,
            color: ORANGE,
            stroke: 5,
            points: vec![],
            text_at: None,
            text: String::new(),
            font: system_font(),
            zoom: 0,
            delay: 0,
            busy: false,
            status,
            region: None,
            export: 0,
            #[cfg(target_os = "macos")]
            requested_permission: false,
            preview: preview.map(|p| (p, 0)),
            preview_name: None,
        };
        app.reload();
        if let Some(path) = app.entries.first().cloned() {
            app.load_file(ctx, path, true);
        }
        app
    }

    fn reload(&mut self) {
        if let Some(library) = &self.library {
            match library.entries() {
                Ok(entries) => self.entries = entries,
                Err(error) => self.status = error,
            }
        }
    }

    fn load_image(&mut self, ctx: &egui::Context, image: RgbaImage, path: Option<PathBuf>) {
        self.flush(true);
        self.current = path;
        self.saved = self.current.is_some();
        self.queued = false;
        if self.current.is_none() {
            if let Some(library) = &mut self.library {
                match library.new_path() {
                    Ok(path) => self.current = Some(path),
                    Err(error) => self.status = error,
                }
            }
        }
        self.dirty = !self.saved && self.current.is_some();
        self.editor.load(image);
        self.points.clear();
        self.zoom = 0;
        self.refresh_texture(ctx);
        self.flush(false);
    }

    fn refresh_texture(&mut self, ctx: &egui::Context) {
        self.texture = self.editor.image().map(|pic| texture(ctx, "editor", pic));
    }

    fn flush(&mut self, wait: bool) {
        if !self.dirty || (self.queued && !wait) {
            return;
        }
        if let (Some(path), Some(image)) = (&self.current, self.editor.image()) {
            if self.writer.submit(
                Save {
                    image: image.clone(),
                    path: path.clone(),
                    replace: self.saved || self.queued,
                },
                wait,
            ) {
                self.dirty = false;
                self.queued = true;
            }
        }
    }

    fn changed(&mut self, ctx: &egui::Context) {
        self.refresh_texture(ctx);
        self.dirty = self.current.is_some();
        self.save_after = Instant::now() + Duration::from_millis(350);
        ctx.request_repaint_after(Duration::from_millis(350));
    }

    fn work(&mut self, ctx: &egui::Context, task: impl FnOnce() -> Event + Send + 'static) {
        self.busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(task());
            ctx.request_repaint();
        });
    }

    fn load_file(&mut self, ctx: &egui::Context, path: PathBuf, existing: bool) {
        if self.busy || (existing && self.current.as_ref() == Some(&path)) {
            return;
        }
        self.work(ctx, move || {
            let result = imaging::open(&path);
            Event::Open(existing.then_some(path), result)
        });
    }

    fn capture(&mut self, ctx: &egui::Context, capture: Capture) {
        if self.busy || self.region.is_some() {
            return;
        }
        #[cfg(target_os = "macos")]
        if !platform::preflight() {
            self.status =
                "Allow Screen Recording in System Settings, then reopen Stillshot and retry."
                    .into();
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            // Give the viewport a frame to minimize before invoking the system dialog.
            let first = !self.requested_permission;
            self.requested_permission = true;
            self.work(ctx, move || {
                std::thread::sleep(Duration::from_millis(300));
                platform::request_permission(first);
                Event::Done(Ok(
                    "Enable Screen Recording, then reopen Stillshot and retry.".into(),
                ))
            });
            return;
        }
        let timer = self.delay;
        self.status = if timer == 0 {
            "Preparing capture…".into()
        } else {
            format!("Capture scheduled in {timer} seconds.")
        };
        let select_region = cfg!(windows) && matches!(capture, Capture::Region);
        #[cfg(target_os = "macos")]
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        #[cfg(windows)]
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        self.work(ctx, move || {
            std::thread::sleep(Duration::from_millis(350) + Duration::from_secs(timer));
            Event::Capture(select_region, platform::capture(&capture))
        });
    }

    fn open_dialog(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Images",
                &[
                    "png", "jpg", "jpeg", "tif", "tiff", "bmp", "gif", "webp", "ico",
                ],
            )
            .pick_file()
        {
            self.load_file(ctx, path, false);
        }
    }

    fn stitch_dialog(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        if let Some(mut paths) = rfd::FileDialog::new()
            .set_title("Select overlapping screenshots in filename order")
            .add_filter(
                "Images",
                &["png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp"],
            )
            .pick_files()
        {
            paths.sort_unstable_by(|a, b| natural_key(a).cmp(&natural_key(b)).then(a.cmp(b)));
            self.status = "Stitching overlapping screenshots…".into();
            self.work(ctx, move || Event::Open(None, imaging::stitch(&paths)));
        }
    }

    fn paste(&mut self, ctx: &egui::Context) {
        if !self.busy {
            match platform::paste() {
                Ok(image) => self.load_image(ctx, image, None),
                Err(error) => self.status = error,
            }
        }
    }

    fn copy(&mut self) {
        if let Some(image) = self.editor.image() {
            self.status = platform::copy(image)
                .map(|_| "Copied image".into())
                .unwrap_or_else(|error| error);
        }
    }

    fn export(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        let Some(image) = self.editor.image().cloned() else {
            return;
        };
        let (label, extension, format) = [
            ("PNG", "png", ImageFormat::Png),
            ("JPEG", "jpg", ImageFormat::Jpeg),
            ("TIFF", "tiff", ImageFormat::Tiff),
        ][self.export];
        let Some(mut path) = rfd::FileDialog::new()
            .add_filter(label, &[extension])
            .set_file_name(format!("Stillshot.{extension}"))
            .save_file()
        else {
            return;
        };
        let expected = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case(extension)
                    || (extension == "jpg" && ext.eq_ignore_ascii_case("jpeg"))
                    || (extension == "tiff" && ext.eq_ignore_ascii_case("tif"))
            });
        if !expected {
            path.set_extension(extension);
        }
        let replace = if path.exists() {
            rfd::MessageDialog::new()
                .set_title("Replace existing image?")
                .set_description(format!("Replace {}?", path.display()))
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes
        } else {
            false
        };
        if path.exists() && !replace {
            return;
        }
        self.work(ctx, move || {
            Event::Done(
                imaging::save(&image, &path, format, replace).map(|_| format!("Exported {label}")),
            )
        });
    }

    fn events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Saved(path, result) => {
                    if self.current.as_ref() == Some(&path) {
                        self.queued = false;
                    }
                    match result {
                        Ok(()) => {
                            if self.current.as_ref() == Some(&path) {
                                self.saved = true;
                            }
                            self.thumbs.remove(&path);
                            self.reload();
                        }
                        Err(error) => {
                            self.status = format!("Library save failed: {error}");
                            if self.current.as_ref() == Some(&path) {
                                self.dirty = true;
                                self.save_after = Instant::now() + Duration::from_secs(5);
                            }
                        }
                    }
                }
                Event::Capture(select_region, result) => {
                    self.busy = false;
                    #[cfg(target_os = "macos")]
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    #[cfg(windows)]
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    match result {
                        Ok(image) if select_region => {
                            self.region = Some(Region {
                                texture: texture(ctx, "region selection", &image),
                                image,
                            });
                            self.points.clear();
                            self.status = "Drag to select an area. Press Esc to cancel.".into();
                        }
                        Ok(image) => {
                            self.status.clear();
                            self.load_image(ctx, image, None);
                        }
                        Err(error) => self.status = error,
                    }
                }
                Event::Open(path, result) => {
                    self.busy = false;
                    match result {
                        Ok(image) => {
                            self.status.clear();
                            self.load_image(ctx, image, path);
                        }
                        Err(error) => self.status = error,
                    }
                }
                Event::Done(result) => {
                    self.busy = false;
                    self.status = result.unwrap_or_else(|error| error);
                }
                Event::Thumbnail(path, image) => {
                    self.thumbnail_pending = false;
                    if self.thumbs.len() >= 96 {
                        self.thumbs.clear();
                    }
                    let image = image.unwrap_or_else(|| ColorImage::filled([1, 1], PANEL));
                    self.thumbs.insert(
                        path,
                        ctx.load_texture("library preview", image, TextureOptions::LINEAR),
                    );
                }
            }
        }
        if self.dirty && self.save_after <= Instant::now() {
            self.flush(false);
        }
    }

    fn thumbnail(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.thumbnail_pending {
            return;
        }
        self.thumbnail_pending = true;
        let sender = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let image = imaging::open(&path).ok().map(|image| {
                let thumbnail = image::imageops::thumbnail(&image, 132, 86);
                color_image(&thumbnail)
            });
            let _ = sender.send(Event::Thumbnail(path, image));
            ctx.request_repaint();
        });
    }

    fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .frame(panel(14))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(logo) = &self.logo {
                        ui.image((logo.id(), Vec2::splat(45.0)));
                    }
                    ui.label(RichText::new("Stillshot").size(24.0).strong());
                    #[cfg(windows)]
                    if crate::windows_setup::available() {
                        if ui
                            .button("Remove old install")
                            .on_hover_text("Clean up the previous per-user installation")
                            .clicked()
                        {
                            self.status =
                                crate::windows_setup::remove().unwrap_or_else(|error| error);
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(!self.busy && self.region.is_none(), |ui| {
                            if ui
                                .button("Stitch")
                                .on_hover_text("Combine overlapping screenshots in filename order")
                                .clicked()
                            {
                                self.stitch_dialog(ctx);
                            }
                            egui::ComboBox::from_id_salt("delay")
                                .width(84.0)
                                .selected_text(if self.delay == 0 {
                                    "No delay".into()
                                } else {
                                    format!("{} seconds", self.delay)
                                })
                                .show_ui(ui, |ui| {
                                    for delay in [0, 3, 5, 10] {
                                        ui.selectable_value(
                                            &mut self.delay,
                                            delay,
                                            if delay == 0 {
                                                "No delay".into()
                                            } else {
                                                format!("{delay} seconds")
                                            },
                                        );
                                    }
                                });
                            ui.add_space(5.0);
                            ui.separator();
                            ui.add_space(5.0);
                            if ui
                                .button("Display")
                                .on_hover_text("Capture the primary display")
                                .clicked()
                            {
                                self.capture(ctx, Capture::Display);
                            }
                            #[cfg(target_os = "macos")]
                            if let Some(window) = platform::windows().into_iter().next() {
                                if ui.button("Window").on_hover_text(&window.title).clicked() {
                                    self.capture(ctx, Capture::Window(window));
                                }
                            }
                            #[cfg(windows)]
                            ui.menu_button("Window", |ui| {
                                let windows = platform::windows();
                                if windows.is_empty() {
                                    ui.label("No visible windows.");
                                }
                                egui::ScrollArea::vertical()
                                    .max_height(280.0)
                                    .show(ui, |ui| {
                                        for window in windows {
                                            if ui.button(&window.title).clicked() {
                                                ui.close();
                                                self.capture(ctx, Capture::Window(window));
                                            }
                                        }
                                    });
                            });
                            if ui.add(primary("Capture region")).clicked() {
                                self.capture(ctx, Capture::Region);
                            }
                        });
                    });
                });
            });
    }

    fn ribbon(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("annotation-ribbon")
            .frame(
                egui::Frame::new()
                    .fill(RIBBON)
                    .inner_margin(egui::Margin::symmetric(14, 8))
                    .stroke(Stroke::new(1.0_f32, BORDER)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let tool_width = ((ui.available_width() - 116.0) / Tool::ALL.len() as f32)
                        .clamp(66.0, 100.0);
                    for tool in Tool::ALL {
                        if tool_tile(ui, tool, self.tool == tool, tool_width).clicked() {
                            self.tool = tool;
                            self.points.clear();
                        }
                    }
                });
            });
    }

    fn sidebars(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("library")
            .exact_width(192.0)
            .frame(panel(16))
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(RichText::new("Library").size(16.0).strong());
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    if ui.button("Open image").clicked() {
                        self.open_dialog(ctx);
                    }
                    if ui.button("Paste").clicked() {
                        self.paste(ctx);
                    }
                });
                ui.separator();
                if let Some(name) = &self.preview_name {
                    egui::Frame::new()
                        .fill(SELECTED)
                        .corner_radius(8)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width().max(136.0));
                            ui.label(RichText::new(name).strong().color(ORANGE));
                            ui.label(RichText::new("Sample image").size(12.0).color(MUTED));
                        });
                } else if self.entries.is_empty() {
                    ui.label(RichText::new("Captures and imports appear here.").color(MUTED));
                }
                let entries = self.entries.clone();
                egui::ScrollArea::vertical().show_rows(ui, 57.0, entries.len(), |ui, rows| {
                    for index in rows {
                        let path = &entries[index];
                        let selected = Some(path) == self.current.as_ref();
                        let (space, response) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 53.0),
                            Sense::click(),
                        );
                        if response.hovered() || selected {
                            ui.painter().rect_filled(
                                space,
                                6.0,
                                if selected {
                                    SELECTED
                                } else {
                                    Color32::from_rgb(43, 50, 64)
                                },
                            );
                        }
                        let preview = Rect::from_min_size(
                            space.min + Vec2::new(5.0, 6.0),
                            Vec2::new(58.0, 40.0),
                        );
                        ui.painter().rect_filled(preview, 4.0, STAGE);
                        if let Some(thumbnail) = self.thumbs.get(path) {
                            let scale = (preview.width() / thumbnail.size_vec2().x)
                                .min(preview.height() / thumbnail.size_vec2().y);
                            let fitted = Rect::from_center_size(
                                preview.center(),
                                thumbnail.size_vec2() * scale,
                            );
                            ui.painter()
                                .image(thumbnail.id(), fitted, uv(), Color32::WHITE);
                        } else {
                            self.thumbnail(ctx, path.clone());
                        }
                        ui.painter().text(
                            space.min + Vec2::new(71.0, 12.0),
                            egui::Align2::LEFT_TOP,
                            format!("Screenshot {}", entries.len() - index),
                            egui::FontId::proportional(12.0),
                            INK,
                        );
                        if response
                            .on_hover_text(
                                path.file_name()
                                    .and_then(|name| name.to_str())
                                    .unwrap_or("Screenshot"),
                            )
                            .clicked()
                        {
                            self.load_file(ctx, path.clone(), true);
                        }
                    }
                });
            });
        egui::SidePanel::right("annotations")
            .exact_width(194.0)
            .frame(panel(17))
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(RichText::new("Tool properties").size(16.0).strong());
                ui.add_space(7.0);
                egui::Frame::new()
                    .fill(CONTROL)
                    .corner_radius(10)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width().max(130.0));
                        ui.horizontal(|ui| {
                            let (icon, _) =
                                ui.allocate_exact_size(Vec2::splat(23.0), Sense::hover());
                            paint_tool(ui.painter(), self.tool, icon, ORANGE);
                            ui.label(RichText::new(self.tool.label()).strong().size(15.0));
                        });
                        ui.add_space(2.0);
                        ui.label(RichText::new(tool_hint(self.tool)).color(MUTED).size(12.0));
                    });

                if !matches!(self.tool, Tool::Blur | Tool::Redact | Tool::Crop) {
                    ui.add_space(12.0);
                    ui.label(RichText::new("Color").strong());
                    ui.horizontal(|ui| {
                        for sample in [
                            ORANGE,
                            Color32::from_rgb(252, 220, 114),
                            Color32::from_rgb(113, 216, 185),
                            Color32::from_rgb(114, 176, 255),
                            Color32::from_rgb(253, 132, 159),
                        ] {
                            let (rect, response) =
                                ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                            ui.painter().circle_filled(rect.center(), 7.0, sample);
                            if self.color == sample {
                                ui.painter().circle_stroke(
                                    rect.center(),
                                    9.5,
                                    Stroke::new(1.0_f32, INK),
                                );
                            }
                            if response.clicked() {
                                self.color = sample;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.color_edit_button_srgba(&mut self.color);
                        ui.label(RichText::new("Custom color").size(12.0).color(MUTED));
                    });
                }

                if !matches!(self.tool, Tool::Redact | Tool::Crop) {
                    ui.add_space(12.0);
                    let label = match self.tool {
                        Tool::Text | Tool::Step => "Size",
                        Tool::Blur => "Pixel size",
                        _ => "Stroke width",
                    };
                    ui.label(RichText::new(label).strong());
                    ui.add(egui::Slider::new(&mut self.stroke, 2..=24));
                }
            });
    }

    fn footer(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("footer")
            .frame(panel(10))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(self.editor.can_undo(), egui::Button::new("Undo"))
                        .clicked()
                    {
                        self.editor.undo();
                        self.changed(ctx);
                    }
                    if ui
                        .add_enabled(self.editor.can_redo(), egui::Button::new("Redo"))
                        .clicked()
                    {
                        self.editor.redo();
                        self.changed(ctx);
                    }
                    egui::ComboBox::from_id_salt("zoom")
                        .width(63.0)
                        .selected_text(["Fit", "50%", "100%", "200%"][self.zoom])
                        .show_ui(ui, |ui| {
                            for (index, name) in
                                ["Fit", "50%", "100%", "200%"].into_iter().enumerate()
                            {
                                ui.selectable_value(&mut self.zoom, index, name);
                            }
                        });
                    if let Some(image) = self.editor.image() {
                        ui.label(
                            RichText::new(format!("{} × {} px", image.width(), image.height()))
                                .color(MUTED)
                                .monospace(),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(self.editor.image().is_some(), primary("Export"))
                            .clicked()
                        {
                            self.export(ctx);
                        }
                        egui::ComboBox::from_id_salt("export-format")
                            .width(51.0)
                            .selected_text(["PNG", "JPEG", "TIFF"][self.export])
                            .show_ui(ui, |ui| {
                                for (index, name) in ["PNG", "JPEG", "TIFF"].into_iter().enumerate()
                                {
                                    ui.selectable_value(&mut self.export, index, name);
                                }
                            });
                        if ui
                            .add_enabled(self.editor.image().is_some(), egui::Button::new("Copy"))
                            .clicked()
                        {
                            self.copy();
                        }
                    });
                });
                if !self.status.is_empty() {
                    ui.label(RichText::new(&self.status).color(MUTED));
                    #[cfg(target_os = "macos")]
                    if self.requested_permission
                        && !self.busy
                        && !platform::preflight()
                        && ui.button("Open Screen Recording settings").clicked()
                    {
                        platform::request_permission(false);
                    }
                }
            });
    }

    fn canvas(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let dimensions = self
            .region
            .as_ref()
            .map(|region| region.image.dimensions())
            .or_else(|| self.editor.image().map(|image| image.dimensions()));
        let texture_id = self
            .region
            .as_ref()
            .map(|region| region.texture.id())
            .or_else(|| self.texture.as_ref().map(TextureHandle::id));
        let Some((width, height)) = dimensions else {
            let center = ui.available_rect_before_wrap().center();
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_center_size(center, Vec2::new(390.0, 215.0))),
            );
            egui::Frame::new()
                .fill(RIBBON)
                .stroke(Stroke::new(1.0_f32, BORDER))
                .corner_radius(18)
                .inner_margin(22)
                .show(&mut child, |ui| {
                    ui.set_min_width(344.0);
                    ui.vertical_centered(|ui| {
                        if let Some(logo) = &self.logo {
                            ui.image((logo.id(), Vec2::splat(49.0)));
                        }
                        ui.label(RichText::new("Ready to capture").size(29.0).strong());
                        ui.label(
                            RichText::new("Capture something or open an image to edit.")
                                .size(13.0)
                                .color(MUTED),
                        );
                        ui.add_space(8.0);
                        if ui
                            .add_enabled(!self.busy, primary("Capture region"))
                            .clicked()
                        {
                            self.capture(ctx, Capture::Region);
                        }
                    });
                });
            return;
        };
        let Some(texture_id) = texture_id else {
            return;
        };
        let original = Vec2::new(width as f32, height as f32);
        let avail = (ui.available_size() - Vec2::splat(44.0)).max(Vec2::splat(1.0));
        let fit = (avail.x / original.x).min(avail.y / original.y).min(1.0);
        let scale = if self.region.is_some() {
            fit
        } else {
            [fit, 0.5, 1.0, 2.0][self.zoom]
        };
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let viewport = ui.available_size();
                let image_size = original * scale;
                let outer = (image_size + Vec2::splat(44.0)).max(viewport);
                let (area, _) = ui.allocate_exact_size(outer, Sense::hover());
                let picture = Rect::from_center_size(area.center(), image_size);
                let response = ui.interact(
                    picture,
                    ui.id().with("screenshot-canvas"),
                    Sense::click_and_drag(),
                );
                let painter = ui
                    .painter()
                    .with_clip_rect(ui.clip_rect().intersect(picture.expand(1.0)));
                painter.image(texture_id, picture, uv(), Color32::WHITE);
                painter.rect_stroke(
                    picture,
                    0,
                    Stroke::new(1.0_f32, Color32::from_gray(84)),
                    egui::StrokeKind::Outside,
                );
                let pointer = response
                    .interact_pointer_pos()
                    .or_else(|| ctx.pointer_latest_pos());
                let point = pointer.map(|p| to_pixel(p, picture, width, height));
                let single_click =
                    self.region.is_none() && matches!(self.tool, Tool::Text | Tool::Step);
                if response.clicked() && single_click {
                    if let Some(point) = point {
                        if self.tool == Tool::Text {
                            self.text_at = Some(point);
                            self.text.clear();
                        } else {
                            self.points = vec![point];
                            self.commit(ctx, Tool::Step, "");
                        }
                    }
                } else if !single_click {
                    if response.drag_started() {
                        let down = ctx.input(|input| input.pointer.press_origin()).or(pointer);
                        self.points = down
                            .map(|p| vec![to_pixel(p, picture, width, height)])
                            .unwrap_or_default();
                    }
                    if response.dragged() {
                        if let Some(point) = point {
                            if self.points.last() != Some(&point) {
                                if self.region.is_some()
                                    || !matches!(self.tool, Tool::Pen | Tool::Highlight)
                                {
                                    self.points.truncate(1);
                                }
                                if self.points.len() < 10_000 {
                                    self.points.push(point);
                                }
                            }
                        }
                    }
                    if response.drag_stopped() && !self.points.is_empty() {
                        if let Some(point) = point {
                            self.points.push(point);
                        }
                        if self.region.is_some() {
                            let first = self.points[0];
                            let last = *self.points.last().unwrap();
                            if let Some(image) = self
                                .region
                                .as_ref()
                                .and_then(|region| editor::crop(&region.image, first, last))
                            {
                                self.region = None;
                                self.status.clear();
                                self.load_image(ctx, image, None);
                            }
                            self.points.clear();
                        } else {
                            self.commit(ctx, self.tool, "");
                        }
                    }
                }
                if self.points.len() > 1 {
                    let display = |(x, y): (u32, u32)| {
                        picture.min + Vec2::new(x as f32 * scale, y as f32 * scale)
                    };
                    let first = display(self.points[0]);
                    let last = display(*self.points.last().unwrap());
                    let color = if self.region.is_some() {
                        ORANGE
                    } else {
                        self.color
                    };
                    let stroke = Stroke::new((self.stroke as f32 * scale).max(1.0), color);
                    let tool = if self.region.is_some() {
                        Tool::Crop
                    } else {
                        self.tool
                    };
                    match tool {
                        Tool::Arrow => {
                            painter.arrow(first, last - first, stroke);
                        }
                        Tool::Pen | Tool::Highlight => {
                            let stroke = if tool == Tool::Highlight {
                                Stroke::new(stroke.width * 4.0, color.gamma_multiply(0.45))
                            } else {
                                stroke
                            };
                            painter.add(egui::Shape::line(
                                self.points.iter().copied().map(display).collect(),
                                stroke,
                            ));
                        }
                        Tool::Oval => {
                            let rect = Rect::from_two_pos(first, last);
                            painter.add(egui::Shape::ellipse_stroke(
                                rect.center(),
                                rect.size() / 2.0,
                                stroke,
                            ));
                        }
                        Tool::Box | Tool::Blur | Tool::Redact | Tool::Crop => {
                            let rect = Rect::from_two_pos(first, last);
                            if tool == Tool::Redact {
                                painter.rect_filled(rect, 0, Color32::BLACK);
                            }
                            painter.rect_stroke(rect, 0, stroke, egui::StrokeKind::Inside);
                        }
                        _ => {}
                    }
                }
            });
    }

    fn commit(&mut self, ctx: &egui::Context, tool: Tool, text: &str) {
        if matches!(tool, Tool::Text | Tool::Step) && self.font.is_none() {
            self.status = "No system annotation font is available.".into();
        }
        let color = Rgba([self.color.r(), self.color.g(), self.color.b(), 255]);
        if self.editor.apply(Mark {
            tool,
            points: &self.points,
            color,
            width: self.stroke,
            text,
            font: self.font.as_ref(),
        }) {
            self.changed(ctx);
        }
        self.points.clear();
    }

    fn text_popup(&mut self, ctx: &egui::Context) {
        let Some(point) = self.text_at else {
            return;
        };
        let mut action = None;
        egui::Window::new("Add text")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.text)
                        .char_limit(256)
                        .desired_width(280.0),
                );
                if !edit.has_focus() {
                    edit.request_focus();
                }
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked()
                        || ui.input(|input| input.key_pressed(egui::Key::Escape))
                    {
                        action = Some(false);
                    }
                    if ui.button("Add").clicked()
                        || ui.input(|input| input.key_pressed(egui::Key::Enter))
                    {
                        action = Some(true);
                    }
                });
            });
        if let Some(add) = action {
            if add {
                self.points = vec![point];
                let text = std::mem::take(&mut self.text);
                self.commit(ctx, Tool::Text, &text);
            }
            self.text_at = None;
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        if self.region.is_some() && ctx.input(|input| input.key_pressed(Key::Escape)) {
            self.region = None;
            self.points.clear();
            self.status = "Capture cancelled".into();
            return;
        }
        if ctx.wants_keyboard_input() || self.text_at.is_some() {
            return;
        }
        let consume = |modifiers, key| ctx.input_mut(|input| input.consume_key(modifiers, key));
        if consume(Modifiers::COMMAND, Key::O) {
            self.open_dialog(ctx);
        }
        if consume(Modifiers::COMMAND, Key::V)
            || ctx.input(|input| {
                input
                    .events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Paste(_)))
            })
        {
            self.paste(ctx);
        }
        if consume(Modifiers::COMMAND, Key::C)
            || ctx.input(|input| input.events.iter().any(|e| matches!(e, egui::Event::Copy)))
        {
            self.copy();
        }
        if consume(Modifiers::COMMAND, Key::S) {
            self.export(ctx);
        }
        if consume(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || consume(Modifiers::COMMAND, Key::Y)
        {
            if self.editor.can_redo() {
                self.editor.redo();
                self.changed(ctx);
            }
        } else if consume(Modifiers::COMMAND, Key::Z) && self.editor.can_undo() {
            self.editor.undo();
            self.changed(ctx);
        }
        for (key, mode) in [(Key::Num1, Capture::Region), (Key::Num3, Capture::Display)] {
            if consume(Modifiers::COMMAND | Modifiers::SHIFT, key) {
                self.capture(ctx, mode);
            }
        }
        if consume(Modifiers::COMMAND | Modifiers::SHIFT, Key::Num2) {
            #[cfg(target_os = "macos")]
            if let Some(window) = platform::windows().into_iter().next() {
                self.capture(ctx, Capture::Window(window));
            }
            #[cfg(windows)]
            {
                self.status = "Select a window from Capture → Window.".into();
            }
        }
    }

    fn preview_frame(&mut self, ctx: &egui::Context) {
        let Some((folder, state)) = &mut self.preview else {
            return;
        };
        let screenshot = ctx.input(|input| {
            input.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        match (*state, screenshot) {
            (0, _) => {
                *state = 1;
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::UserData::default()));
            }
            (1, Some(frame)) => {
                write_preview(&folder.join("rust-capture.png"), &frame);
                *state = 2;
                self.preview_name = Some("Project overview".into());
                self.editor.load(sample(self.font.as_ref()));
                self.refresh_texture(ctx);
                ctx.request_repaint();
            }
            (2, _) => {
                *state = 3;
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::UserData::default()));
            }
            (3, Some(frame)) => {
                write_preview(&folder.join("rust-editor.png"), &frame);
                *state = 4;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            _ => {}
        }
    }
}

impl eframe::App for Stillshot {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.events(ctx);
        self.shortcuts(ctx);
        self.header(ctx);
        self.ribbon(ctx);
        self.sidebars(ctx);
        self.footer(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(STAGE))
            .show(ctx, |ui| {
                let area = ui.max_rect();
                let mut x = area.left() + 10.0;
                while x < area.right() {
                    let mut y = area.top() + 10.0;
                    while y < area.bottom() {
                        ui.painter().circle_filled(
                            Pos2::new(x, y),
                            0.65,
                            Color32::from_rgb(37, 48, 65),
                        );
                        y += 20.0;
                    }
                    x += 20.0;
                }
                self.canvas(ui, ctx);
            });
        self.text_popup(ctx);
        self.preview_frame(ctx);
    }
}

impl Drop for Stillshot {
    fn drop(&mut self) {
        self.flush(true);
    }
}

fn primary(label: &str) -> egui::Button<'_> {
    egui::Button::new(
        RichText::new(label)
            .strong()
            .color(Color32::from_rgb(38, 24, 19)),
    )
    .fill(ORANGE)
    .corner_radius(8)
}

fn tool_hint(tool: Tool) -> &'static str {
    match tool {
        Tool::Arrow => "Drag from the tail to the point.",
        Tool::Box => "Drag to draw a rectangular outline.",
        Tool::Oval => "Drag to outline a rounded area.",
        Tool::Pen => "Draw a freehand line on the image.",
        Tool::Highlight => "Drag over an area to add translucent color.",
        Tool::Text => "Click the image to place a text label.",
        Tool::Step => "Click to place the next numbered step.",
        Tool::Blur => "Drag over an area to pixelate it.",
        Tool::Redact => "Drag to replace sensitive pixels with black.",
        Tool::Crop => "Drag to keep only the selected area.",
    }
}

fn tool_tile(ui: &mut egui::Ui, tool: Tool, selected: bool, width: f32) -> egui::Response {
    let (area, response) = ui.allocate_exact_size(Vec2::new(width, 52.0), Sense::click());
    let painter = ui.painter();
    if selected || response.hovered() {
        painter.rect_filled(area, 8.0, if selected { SELECTED } else { CONTROL });
    }
    if selected || response.has_focus() {
        painter.rect_stroke(
            area,
            8.0,
            Stroke::new(
                if response.has_focus() {
                    2.0_f32
                } else {
                    1.0_f32
                },
                if response.has_focus() { INK } else { ORANGE },
            ),
            egui::StrokeKind::Inside,
        );
    }
    let color = if selected { ORANGE } else { INK };
    let icon = Rect::from_center_size(area.center_top() + Vec2::new(0.0, 17.0), Vec2::splat(17.0));
    paint_tool(painter, tool, icon, color);
    painter.text(
        area.center_bottom() - Vec2::new(0.0, 8.0),
        egui::Align2::CENTER_BOTTOM,
        tool.label(),
        egui::FontId::proportional(13.0),
        color,
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            true,
            selected,
            tool.label(),
        )
    });
    response.on_hover_text(tool_hint(tool))
}

fn paint_tool(painter: &egui::Painter, tool: Tool, area: Rect, color: Color32) {
    let rect = area.shrink(2.0);
    let stroke = Stroke::new(1.5_f32, color);
    let p = |x: f32, y: f32| rect.min + rect.size() * Vec2::new(x, y);
    let line =
        |a: (f32, f32), b: (f32, f32)| painter.line_segment([p(a.0, a.1), p(b.0, b.1)], stroke);
    match tool {
        Tool::Arrow => {
            painter.arrow(
                rect.left_bottom(),
                rect.right_top() - rect.left_bottom(),
                stroke,
            );
        }
        Tool::Box => {
            painter.rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
        }
        Tool::Oval => {
            painter.add(egui::Shape::ellipse_stroke(
                rect.center(),
                rect.size() * Vec2::new(0.56, 0.42),
                stroke,
            ));
        }
        Tool::Pen => {
            line((0.04, 0.96), (0.88, 0.12));
            line((0.04, 0.96), (0.17, 0.54));
            line((0.04, 0.96), (0.44, 0.83));
        }
        Tool::Highlight => {
            painter.line_segment(
                [p(0.18, 0.68), p(0.78, 0.08)],
                Stroke::new(5.0_f32, color.gamma_multiply(0.67)),
            );
            line((0.03, 0.92), (0.96, 0.92));
        }
        Tool::Text => {
            line((0.05, 0.16), (0.95, 0.16));
            line((0.50, 0.18), (0.50, 0.93));
            line((0.28, 0.93), (0.72, 0.93));
        }
        Tool::Step => {
            painter.circle_stroke(rect.center(), rect.width() * 0.57, stroke);
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "1",
                egui::FontId::proportional(11.0),
                color,
            );
        }
        Tool::Blur => {
            for y in 0..3 {
                for x in 0..3 {
                    painter.circle_filled(
                        p(x as f32 * 0.43 + 0.08, y as f32 * 0.43 + 0.08),
                        1.38,
                        if (x + y) % 2 == 0 {
                            color
                        } else {
                            color.gamma_multiply(0.45)
                        },
                    );
                }
            }
        }
        Tool::Redact => {
            painter.rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
            painter.rect_filled(rect.shrink(2.4), 1.0, color.gamma_multiply(0.7));
        }
        Tool::Crop => {
            line((0.23, 0.0), (0.23, 0.79));
            line((0.23, 0.79), (1.0, 0.79));
            line((0.0, 0.22), (0.78, 0.22));
            line((0.78, 0.22), (0.78, 1.0));
        }
    }
}

fn panel(inset: i8) -> egui::Frame {
    egui::Frame::new().fill(PANEL).inner_margin(inset)
}
fn uv() -> Rect {
    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
}

fn to_pixel(point: Pos2, picture: Rect, width: u32, height: u32) -> (u32, u32) {
    let x = ((point.x - picture.min.x) / picture.width()).clamp(0.0, 1.0);
    let y = ((point.y - picture.min.y) / picture.height()).clamp(0.0, 1.0);
    ((x * width as f32) as u32, (y * height as f32) as u32)
}

fn color_image(image: &RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

fn texture(ctx: &egui::Context, name: &str, image: &RgbaImage) -> TextureHandle {
    let limit = ctx.input(|input| input.max_texture_side).clamp(256, 4096) as u32;
    if image.width().max(image.height()) <= limit {
        ctx.load_texture(name, color_image(image), TextureOptions::LINEAR)
    } else {
        let width = (u64::from(image.width()) * u64::from(limit)
            / u64::from(image.width().max(image.height())))
        .max(1) as u32;
        let height = (u64::from(image.height()) * u64::from(limit)
            / u64::from(image.width().max(image.height())))
        .max(1) as u32;
        let thumbnail = image::imageops::thumbnail(image, width, height);
        ctx.load_texture(name, color_image(&thumbnail), TextureOptions::LINEAR)
    }
}

fn natural_key(path: &Path) -> Vec<(bool, String)> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let mut items: Vec<(bool, String)> = Vec::new();
    for character in name.chars() {
        let digit = character.is_ascii_digit();
        if let Some((kind, text)) = items.last_mut().filter(|(kind, _)| *kind == digit) {
            let _ = kind;
            text.push(character);
        } else {
            items.push((digit, character.to_string()));
        }
    }
    for (digit, text) in &mut items {
        if *digit {
            let significant = text.trim_start_matches('0');
            *text = format!("{:020}:{}", significant.len(), significant);
        }
    }
    items
}

pub fn system_font() -> Option<FontArc> {
    #[cfg(windows)]
    let candidates = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .into_iter()
        .flat_map(|root| [root.join("Fonts/segoeui.ttf"), root.join("Fonts/arial.ttf")])
        .collect::<Vec<_>>();
    #[cfg(target_os = "macos")]
    let candidates = [
        PathBuf::from("/System/Library/Fonts/Supplemental/Arial.ttf"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Verdana.ttf"),
    ];
    candidates
        .into_iter()
        .find_map(|path| FontArc::try_from_vec(std::fs::read(path).ok()?).ok())
}

fn write_preview(path: &Path, frame: &ColorImage) {
    let bytes: Vec<_> = frame
        .pixels
        .iter()
        .flat_map(|color| color.to_array())
        .collect();
    if let Some(image) = RgbaImage::from_raw(frame.size[0] as u32, frame.size[1] as u32, bytes) {
        if let Err(error) = imaging::save(&image, path, ImageFormat::Png, true) {
            eprintln!("{error}");
        }
    }
}

fn sample(font: Option<&FontArc>) -> RgbaImage {
    use imageproc::{drawing, rect::Rect};
    let mut image = RgbaImage::from_pixel(800, 514, Rgba([246, 242, 232, 255]));
    let ink = Rgba([35, 42, 54, 255]);
    let muted = Rgba([87, 97, 111, 255]);
    let orange = Rgba([194, 65, 26, 255]);
    for (index, title) in [
        "Review the layout",
        "Capture reference images",
        "Share the annotated screenshot",
    ]
    .into_iter()
    .enumerate()
    {
        let top = 197 + index as i32 * 79;
        drawing::draw_filled_rect_mut(
            &mut image,
            Rect::at(52, top).of_size(695, 64),
            Rgba([255, 255, 255, 255]),
        );
        if let Some(font) = font {
            drawing::draw_text_mut(&mut image, ink, 80, top + 20, 27.0, font, title);
        }
    }
    if let Some(font) = font {
        for (x, y, size, color, text) in [
            (52, 42, 20.0, muted, "FIELD NOTES"),
            (52, 76, 54.0, ink, "Project overview"),
            (52, 144, 22.0, muted, "Three tasks for this week"),
            (520, 221, 22.0, orange, "Capture this step"),
        ] {
            drawing::draw_text_mut(&mut image, color, x, y, size, font, text);
        }
    }
    let mut editor = Editor::default();
    editor.load(image);
    for (tool, points) in [
        (Tool::Box, [(67, 287), (391, 331)]),
        (Tool::Arrow, [(525, 252), (412, 307)]),
    ] {
        editor.apply(Mark {
            tool,
            points: &points,
            color: orange,
            width: 4,
            text: "",
            font,
        });
    }
    (**editor.image().unwrap()).clone()
}
