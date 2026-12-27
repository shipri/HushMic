//! The window: strength, equaliser, levels and settings.
//!
//! The Linux app is egui as well, so this file reuses its stack (eframe
//! 0.33.3, the same fonts, the same dark palette) and, more importantly, its
//! shape: one place where the strength lives, one where the sound is, and a
//! settings page for everything a call does not need at hand.
//!
//! Nothing here touches audio directly. The window reads a `Session` (see
//! [`crate::live`]): it sends controls and reads meters, so a dropped frame
//! cannot glitch the microphone.

use crate::config::{self, Config};
use crate::devices;
use crate::engine::Settings;
use crate::eq::{self};
use crate::live::{self, Controls, Levels, Session, Targets};
use crate::meters;
use crate::paths::{Layout, ModelKind};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin,
    Rect, RichText, Sense, Stroke, Vec2,
};
use hushmic_denoiser::Mode;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Type and colour
// ---------------------------------------------------------------------------

const GEIST_400: &[u8] = include_bytes!("../../hushmic/fonts/Geist-400-kern.ttf");
const GEIST_500: &[u8] = include_bytes!("../../hushmic/fonts/Geist-500-kern.ttf");
const GEIST_600: &[u8] = include_bytes!("../../hushmic/fonts/Geist-600-kern.ttf");
const GEIST_MONO: &[u8] = include_bytes!("../../hushmic/fonts/GeistMono-400.ttf");

const REGULAR: &str = "geist-400";
const MEDIUM: &str = "geist-500";
const SEMIBOLD: &str = "geist-600";
const MONO: &str = "geist-mono-400";

/// A font at one size, in one of the embedded weights.
fn font(size: f32, weight: &str) -> FontId {
    FontId::new(size, FontFamily::Name(weight.into()))
}

/// One theme's colours. The dark values are the Linux app's own tokens
/// (`crates/hushmic/src/ui/tokens.rs`), so the two builds look related.
#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
    bg: Color32,
    surface: Color32,
    surface_raised: Color32,
    surface_hover: Color32,
    line: Color32,
    line_strong: Color32,
    ink: Color32,
    ink_muted: Color32,
    ink_subtle: Color32,
    accent: Color32,
    on_accent: Color32,
    warn: Color32,
    danger: Color32,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            dark,
            bg: Color32::from_rgb(0x0a, 0x0c, 0x0d),
            surface: Color32::from_rgb(0x12, 0x15, 0x16),
            surface_raised: Color32::from_rgb(0x1b, 0x1f, 0x20),
            surface_hover: Color32::from_rgb(0x23, 0x28, 0x2a),
            line: Color32::from_rgb(0x26, 0x2b, 0x2d),
            line_strong: Color32::from_rgb(0x68, 0x70, 0x71),
            ink: Color32::from_rgb(0xf1, 0xf4, 0xf4),
            ink_muted: Color32::from_rgb(0xa2, 0xaa, 0xab),
            ink_subtle: Color32::from_rgb(0x82, 0x8a, 0x8b),
            accent: Color32::from_rgb(0x00, 0xf0, 0xf8),
            on_accent: Color32::from_rgb(0x00, 0x00, 0x00),
            warn: Color32::from_rgb(0xff, 0xb2, 0x24),
            danger: Color32::from_rgb(0xff, 0x5a, 0x4a),
        }
    } else {
        Palette {
            dark,
            bg: Color32::from_rgb(0xbd, 0xbd, 0xbb),
            surface: Color32::from_rgb(0xdc, 0xdc, 0xda),
            surface_raised: Color32::from_rgb(0xec, 0xec, 0xea),
            surface_hover: Color32::from_rgb(0xcb, 0xcb, 0xc9),
            line: Color32::from_rgb(0xb4, 0xb4, 0xb1),
            line_strong: Color32::from_rgb(0x62, 0x62, 0x60),
            ink: Color32::from_rgb(0x14, 0x14, 0x13),
            ink_muted: Color32::from_rgb(0x3a, 0x3a, 0x38),
            ink_subtle: Color32::from_rgb(0x4a, 0x4a, 0x48),
            accent: Color32::from_rgb(0x00, 0x54, 0x5a),
            on_accent: Color32::from_rgb(0xf4, 0xf4, 0xf3),
            warn: Color32::from_rgb(0x5f, 0x3c, 0x00),
            danger: Color32::from_rgb(0x8f, 0x17, 0x0e),
        }
    }
}

/// The embedded fonts, once per process: Geist for text, its mono cut for
/// numbers that change in place (levels, gains).
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mono_fallback = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    for (name, bytes) in [
        ("geist-400", GEIST_400),
        (MEDIUM, GEIST_500),
        (SEMIBOLD, GEIST_600),
        ("geist-mono-400", GEIST_MONO),
    ] {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    let with_fallback = |list: &[&str]| {
        let mut v: Vec<String> = list.iter().map(|s| s.to_string()).collect();
        v.extend(fallback.iter().cloned());
        v
    };
    fonts.families.insert(
        FontFamily::Proportional,
        with_fallback(&["geist-400", "geist-500"]),
    );
    let mut mono: Vec<String> = vec!["geist-mono-400".into(), "geist-400".into()];
    mono.extend(mono_fallback);
    fonts.families.insert(FontFamily::Monospace, mono);
    // A `FontId` names a family, not a file: every weight this window asks for
    // has to be a family of its own, or egui draws the fallback instead.
    let regular: &[&str] = &["geist-400"];
    let medium: &[&str] = &["geist-500", "geist-400"];
    let semibold: &[&str] = &["geist-600", "geist-500"];
    let mono_files: &[&str] = &["geist-mono-400", "geist-400"];
    for (family, files) in [
        (REGULAR, regular),
        (MEDIUM, medium),
        (SEMIBOLD, semibold),
        (MONO, mono_files),
    ] {
        fonts
            .families
            .insert(FontFamily::Name(family.into()), with_fallback(files));
    }
    ctx.set_fonts(fonts);
}

fn install_style(ctx: &egui::Context, pal: &Palette) {
    let mut visuals = if pal.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.panel_fill = pal.bg;
    visuals.window_fill = pal.surface;
    visuals.extreme_bg_color = pal.surface_raised;
    visuals.faint_bg_color = pal.surface_raised;
    visuals.override_text_color = Some(pal.ink);
    visuals.selection.bg_fill = pal.surface_hover;
    visuals.selection.stroke = Stroke::new(1.0, pal.accent);
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = CornerRadius::same(7);
        widget.bg_stroke = Stroke::new(1.0, pal.line);
    }
    visuals.widgets.noninteractive.bg_fill = pal.bg;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.ink_muted);
    visuals.widgets.inactive.bg_fill = pal.surface_raised;
    visuals.widgets.inactive.weak_bg_fill = pal.surface_raised;
    visuals.widgets.hovered.bg_fill = pal.surface_hover;
    visuals.widgets.hovered.weak_bg_fill = pal.surface_hover;
    visuals.widgets.active.bg_fill = pal.surface_hover;
    visuals.widgets.active.weak_bg_fill = pal.surface_hover;
    visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
    if pal.dark {
        // Light text on near-black at plain coverage draws visibly bolder than
        // the design sets it; the Linux app matches its boards the same way.
        visuals.text_alpha_from_coverage = egui::epaint::AlphaFromCoverage::Gamma(0.85);
    }

    let mut style = egui::Style {
        visuals,
        ..Default::default()
    };
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size = Vec2::new(30.0, 30.0);
    style.animation_time = 0.12;
    style.text_styles = [
        (egui::TextStyle::Small, font(12.0, MEDIUM)),
        (egui::TextStyle::Body, font(14.5, "geist-400".into())),
        (egui::TextStyle::Button, font(14.0, MEDIUM)),
        (egui::TextStyle::Heading, font(20.0, SEMIBOLD)),
        (egui::TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();
    ctx.set_style(style);
}

// ---------------------------------------------------------------------------
// The app
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Live,
    Equaliser,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug)]
struct Notice {
    kind: Kind,
    text: String,
}

impl Notice {
    fn error(text: impl Into<String>) -> Notice {
        Notice {
            kind: Kind::Error,
            text: text.into(),
        }
    }

    fn info(text: impl Into<String>) -> Notice {
        Notice {
            kind: Kind::Info,
            text: text.into(),
        }
    }
}

pub struct HushMic {
    layout: Layout,
    config_path: PathBuf,
    cfg: Config,
    controls: Controls,
    session: Option<Session>,
    inputs: Vec<devices::NamedDevice>,
    outputs: Vec<devices::NamedDevice>,
    in_name: Option<String>,
    out_name: Option<String>,
    page: Page,
    notice: Option<Notice>,
    dark: bool,
    dirty: bool,
    last_save: Instant,
    running_since: Option<Instant>,
    frames: u64,
    /// `--gui-smoke N`: close the window by itself after N frames (CI proves
    /// the window opens at all on a machine with no one at the keyboard).
    smoke: Option<u32>,
}

impl HushMic {
    /// State without I/O, shared by the real window and the headless test.
    fn blank(layout: Layout, config_path: PathBuf, cfg: Config, smoke: Option<u32>) -> HushMic {
        let controls = Controls::from_config(&cfg);
        let dark = cfg.dark();
        HushMic {
            layout,
            config_path,
            cfg,
            controls,
            session: None,
            inputs: Vec::new(),
            outputs: Vec::new(),
            in_name: None,
            out_name: None,
            page: Page::Live,
            notice: None,
            dark,
            dirty: false,
            last_save: Instant::now(),
            running_since: None,
            frames: 0,
            smoke,
        }
    }

    fn new(
        cc: &eframe::CreationContext<'_>,
        layout: Layout,
        config_path: PathBuf,
        cfg: Config,
        smoke: Option<u32>,
    ) -> HushMic {
        install_fonts(&cc.egui_ctx);
        let mut app = HushMic::blank(layout, config_path, cfg, smoke);
        install_style(&cc.egui_ctx, &palette(app.dark));
        app.refresh_devices();
        app.start_session();
        app
    }

    fn refresh_devices(&mut self) {
        match devices::inputs() {
            Ok(list) => self.inputs = list,
            Err(e) => {
                self.inputs.clear();
                self.notice = Some(Notice::error(e));
            }
        }
        match devices::outputs() {
            Ok(list) => self.outputs = list,
            Err(e) => {
                self.outputs.clear();
                self.notice = Some(Notice::error(e));
            }
        }
    }

    /// Stop whatever runs and start again with the current choices.
    fn start_session(&mut self) {
        if let Some(mut old) = self.session.take() {
            old.stop();
        }
        self.running_since = None;
        self.notice = None;

        let input = match &self.in_name {
            Some(name) => self.inputs.iter().find(|d| &d.name == name).cloned(),
            None => devices::default_input().ok(),
        };
        let Some(input) = input else {
            self.notice = Some(Notice::error(
                "no microphone: Windows listed none. Check Settings > Privacy > \
                 Microphone, then press Refresh.",
            ));
            return;
        };

        let output = match &self.out_name {
            Some(name) => self.outputs.iter().find(|d| &d.name == name).cloned(),
            None => devices::find_cable(&self.outputs).cloned(),
        };
        let Some(output) = output else {
            self.notice = Some(Notice::error(live::no_cable(&self.outputs)));
            return;
        };

        let settings = Settings::from_config(&self.cfg, Mode::Process);
        let targets = Targets { input, output };
        match Session::start(&self.layout, &settings, targets, self.controls.clone()) {
            Ok(session) => {
                // Show what actually got picked, not just what was asked for.
                self.in_name = Some(session.input_name.clone());
                self.out_name = Some(session.output_name.clone());
                self.session = Some(session);
                self.running_since = Some(Instant::now());
            }
            Err(e) => {
                self.notice = Some(Notice::error(e));
            }
        }
    }

    /// Hand the current controls to the running pipeline (or remember them).
    fn push_controls(&mut self) {
        self.dirty = true;
        if let Some(session) = &self.session {
            session.shared().set_controls(self.controls.clone());
        }
    }

    fn save_now(&mut self) {
        self.cfg.attenuation_db = Some(self.controls.attenuation_db);
        self.cfg.voice_hold = Some(self.controls.voice_hold);
        self.cfg.set_eq(&self.controls.eq);
        self.cfg.input = self.in_name.clone();
        self.cfg.output = self.out_name.clone();
        self.cfg.theme = Some(if self.dark { "dark" } else { "light" }.to_string());
        match self.cfg.save(&self.config_path) {
            Ok(()) => {
                self.dirty = false;
                self.last_save = Instant::now();
            }
            Err(e) => {
                self.notice = Some(Notice::error(format!("cannot save settings: {e}")));
                self.dirty = false;
            }
        }
    }

    fn tick_save(&mut self) {
        // A slider drag is one change per frame; the file is written once the
        // hand stops.
        if self.dirty && self.last_save.elapsed() > Duration::from_millis(700) {
            self.save_now();
        }
    }

    fn restore_defaults(&mut self) {
        self.cfg = Config::default();
        self.controls = Controls::from_config(&self.cfg);
        self.in_name = None;
        self.out_name = None;
        self.dark = self.cfg.dark();
        self.dirty = true;
        self.start_session();
        self.notice = Some(Notice::info("settings are back at their defaults"));
    }

    // -- drawing ------------------------------------------------------------

    fn ui(&mut self, ctx: &egui::Context) {
        let pal = palette(self.dark);
        let levels = self
            .session
            .as_ref()
            .map(|s| s.levels())
            .unwrap_or_default();
        let notice = self.notice.clone();
        let running = self.session.is_some();

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pal.bg).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        self.header(ui, &pal, running);
                        ui.add_space(10.0);
                        self.nav(ui, &pal);
                        ui.add_space(12.0);
                        if let Some(notice) = &notice {
                            notice_card(ui, &pal, notice);
                            ui.add_space(12.0);
                        }
                        match self.page {
                            Page::Live => self.page_live(ui, &pal, &levels),
                            Page::Equaliser => self.page_equaliser(ui, &pal),
                            Page::Settings => self.page_settings(ui, &pal, &levels),
                        }
                        ui.add_space(8.0);
                    });
            });

        // 30 fps is enough for meters and keeps a laptop idle.
        ctx.request_repaint_after(Duration::from_millis(33));
    }

    fn header(&mut self, ui: &mut egui::Ui, pal: &Palette, running: bool) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("HushMic")
                    .font(font(24.0, SEMIBOLD))
                    .color(pal.ink),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(concat!("Windows ", env!("CARGO_PKG_VERSION")))
                    .font(font(12.0, REGULAR))
                    .color(pal.ink_subtle),
            );

            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let (text, colour) = match (&self.notice, running) {
                    (Some(Notice { kind: Kind::Error, .. }), _) => ("PROBLEM", pal.danger),
                    (Some(Notice { kind: Kind::Warn, .. }), _) => ("ATTENTION", pal.warn),
                    (_, true) => ("CLEANING", pal.accent),
                    _ => ("STOPPED", pal.ink_subtle),
                };
                egui::Frame::new()
                    .fill(pal.surface_raised)
                    .stroke(Stroke::new(1.0, pal.line))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(Margin::symmetric(12, 5))
                    .show(ui, |ui| {
                        ui.label(RichText::new(text).font(font(11.0, SEMIBOLD)).color(colour));
                    });

                let label = if running { "Stop" } else { "Start" };
                let button = egui::Button::new(RichText::new(label).font(font(13.0, MEDIUM)))
                    .fill(pal.surface_raised)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(74.0, 30.0));
                if ui.add(button).clicked() {
                    if running {
                        if let Some(mut session) = self.session.take() {
                            session.stop();
                        }
                        self.running_since = None;
                        self.notice = None;
                    } else {
                        self.start_session();
                    }
                }
            });
        });
    }

    fn nav(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.horizontal(|ui| {
            for (page, label) in [
                (Page::Live, "Live"),
                (Page::Equaliser, "Equaliser"),
                (Page::Settings, "Settings"),
            ] {
                let selected = self.page == page;
                let text = RichText::new(label)
                    .font(font(14.0, MEDIUM))
                    .color(if selected { pal.ink } else { pal.ink_muted });
                let button = egui::Button::new(text)
                    .fill(if selected { pal.surface_raised } else { Color32::TRANSPARENT })
                    .stroke(Stroke::new(
                        1.0,
                        if selected { pal.line } else { Color32::TRANSPARENT },
                    ))
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(96.0, 30.0));
                if ui.add(button).clicked() {
                    self.page = page;
                }
            }
        });
    }

    fn page_live(&mut self, ui: &mut egui::Ui, pal: &Palette, levels: &Levels) {
        // -- strength ------------------------------------------------------
        card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Strength")
                        .font(font(15.0, SEMIBOLD))
                        .color(pal.ink),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("how far everything that is not your voice goes down")
                            .font(font(12.0, REGULAR))
                            .color(pal.ink_subtle),
                    );
                });
            });
            ui.add_space(4.0);
            let current = config::strength_index(self.controls.attenuation_db);
            ui.horizontal(|ui| {
                for (index, (label, db)) in config::STRENGTHS.iter().enumerate() {
                    let selected = index == current;
                    let text = RichText::new(*label)
                        .font(font(14.0, if selected { SEMIBOLD } else { MEDIUM }))
                        .color(if selected { pal.on_accent } else { pal.ink });
                    let button = egui::Button::new(text)
                        .fill(if selected { pal.accent } else { pal.surface_raised })
                        .stroke(Stroke::new(
                            1.0,
                            if selected { pal.accent } else { pal.line },
                        ))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(96.0, 40.0));
                    if ui.add(button).clicked() {
                        self.controls.attenuation_db = *db;
                        self.push_controls();
                    }
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(strength_explanation(current))
                    .font(font(12.5, REGULAR))
                    .color(pal.ink_muted),
            );

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if toggle(ui, pal, "Mute", self.controls.muted, pal.danger) {
                    self.controls.muted = !self.controls.muted;
                    // Mute wins over bypass in the engine, so the two can both
                    // be on: the pill under them says which one apps hear.
                    self.push_controls();
                }
                if toggle(ui, pal, "Bypass", self.controls.bypass, pal.warn) {
                    self.controls.bypass = !self.controls.bypass;
                    self.push_controls();
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new(if self.controls.muted {
                        "apps hear silence"
                    } else if self.controls.bypass {
                        "apps hear the raw microphone"
                    } else {
                        "apps hear the cleaned voice"
                    })
                    .font(font(12.5, REGULAR))
                    .color(pal.ink_subtle),
                );
            });
        });

        // -- what it hears and what it sends -------------------------------
        card(ui, pal, |ui| {
            meter(
                ui,
                pal,
                "Microphone",
                levels.input_rms_db,
                levels.input_peak_db,
                levels.input_hold_db,
                &levels.input_bars,
            );
            ui.add_space(10.0);
            meter(
                ui,
                pal,
                "To your apps",
                levels.output_rms_db,
                levels.output_peak_db,
                levels.output_hold_db,
                &levels.output_bars,
            );
        });

        // -- the cable -----------------------------------------------------
        card(ui, pal, |ui| {
            ui.label(
                RichText::new("Your apps hear")
                    .font(font(15.0, SEMIBOLD))
                    .color(pal.ink),
            );
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(cable_name(&self.out_name))
                        .font(font(13.0, MEDIUM))
                        .color(pal.accent),
                );
                ui.label(
                    RichText::new("pick it in Zoom, Meet, Teams, Discord or OBS as the microphone")
                        .font(font(12.0, REGULAR))
                        .color(pal.ink_subtle),
                );
            });
        });
    }

    fn page_equaliser(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                let mut enabled = self.controls.eq.enabled;
                if ui
                    .checkbox(
                        &mut enabled,
                        RichText::new("Equaliser")
                            .font(font(15.0, SEMIBOLD))
                            .color(pal.ink),
                    )
                    .changed()
                {
                    self.controls.eq.enabled = enabled;
                    self.push_controls();
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let shown = eq::matching_preset(&self.controls.eq.gains_db).unwrap_or("Custom");
                    let mut chosen: Option<&'static str> = None;
                    egui::ComboBox::from_id_salt("eq-preset")
                        .width(150.0)
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            for (name, _) in eq::PRESETS {
                                if ui
                                    .selectable_label(shown == name, name)
                                    .clicked()
                                {
                                    chosen = Some(name);
                                }
                            }
                        });
                    if let Some(name) = chosen {
                        self.controls.eq.apply_preset(name);
                        self.push_controls();
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Flat").font(font(13.0, MEDIUM)))
                                .fill(pal.surface_raised)
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(64.0, 28.0)),
                        )
                        .clicked()
                    {
                        self.controls.eq.set_gains([0.0; eq::BANDS_HZ.len()]);
                        self.push_controls();
                    }
                });
            });
            ui.add_space(2.0);
            ui.label(
                RichText::new(
                    "Ten bands, ±12 dB. Presets are starting points: drag a fader and it \
                     says Custom.",
                )
                .font(font(12.0, REGULAR))
                .color(pal.ink_subtle),
            );
        });

        card(ui, pal, |ui| {
            let bands = eq::BANDS_HZ.len();
            let spacing = 6.0;
            let width = (ui.available_width() - spacing * (bands as f32 - 1.0)) / bands as f32;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = spacing;
                for band in 0..bands {
                    ui.allocate_ui(Vec2::new(width, 210.0), |ui| {
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(eq::band_label(band))
                                    .font(font(11.0, MONO))
                                    .color(pal.ink_subtle),
                            );
                            ui.add_space(4.0);
                            // A copy: `set_gain` rebuilds the filters, which
                            // needs the whole bank back.
                            let mut gain = self.controls.eq.gains_db[band];
                            let response = fader(ui, pal, &mut gain, 150.0);
                            if response.dragged() || response.clicked() {
                                if (gain - self.controls.eq.gains_db[band]).abs() > f32::EPSILON {
                                    self.controls.eq.set_gain(band, gain);
                                    self.push_controls();
                                }
                            }
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!("{:+.1}", self.controls.eq.gains_db[band]))
                                    .font(font(11.0, MONO))
                                    .color(if self.controls.eq.gains_db[band].abs() < 0.05 {
                                        pal.ink_subtle
                                    } else {
                                        pal.accent
                                    }),
                            );
                        });
                    });
                }
            });
        });
    }

    fn page_settings(&mut self, ui: &mut egui::Ui, pal: &Palette, levels: &Levels) {
        // -- devices -------------------------------------------------------
        card(ui, pal, |ui| {
            ui.label(
                RichText::new("Devices")
                    .font(font(15.0, SEMIBOLD))
                    .color(pal.ink),
            );
            ui.add_space(6.0);
            let mut changed = false;
            let mic_names: Vec<String> = self.inputs.iter().map(|d| d.name.clone()).collect();
            let mic_label = self
                .in_name
                .clone()
                .unwrap_or_else(|| "Windows default".to_string());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Microphone")
                        .font(font(13.0, MEDIUM))
                        .color(pal.ink_muted),
                );
                egui::ComboBox::from_id_salt("mic")
                    .width(360.0)
                    .selected_text(mic_label)
                    .show_ui(ui, |ui| {
                        for name in &mic_names {
                            let selected = self.in_name.as_deref() == Some(name.as_str());
                            if ui.selectable_label(selected, name.as_str()).clicked() {
                                self.in_name = Some(name.clone());
                                changed = true;
                            }
                        }
                    });
            });
            let out_names: Vec<String> = self.outputs.iter().map(|d| d.name.clone()).collect();
            let out_label = self
                .out_name
                .clone()
                .unwrap_or_else(|| "the first virtual cable".to_string());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Output")
                        .font(font(13.0, MEDIUM))
                        .color(pal.ink_muted),
                );
                egui::ComboBox::from_id_salt("out")
                    .width(360.0)
                    .selected_text(out_label)
                    .show_ui(ui, |ui| {
                        for name in &out_names {
                            let selected = self.out_name.as_deref() == Some(name.as_str());
                            if ui.selectable_label(selected, name.as_str()).clicked() {
                                self.out_name = Some(name.clone());
                                changed = true;
                            }
                        }
                    });
            });
            if !self.outputs.is_empty() && devices::find_cable(&self.outputs).is_none() {
                ui.label(
                    RichText::new(
                        "No virtual cable found. Install VB-CABLE (free, vb-audio.com) so \
                         other programs can hear the cleaned voice.",
                    )
                    .font(font(12.0, REGULAR))
                    .color(pal.warn),
                );
            }
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Refresh").font(font(13.0, MEDIUM)))
                            .fill(pal.surface_raised)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(84.0, 28.0)),
                    )
                    .clicked()
                {
                    self.refresh_devices();
                    changed = true;
                }
                ui.label(
                    RichText::new("changing either restarts the pipeline")
                        .font(font(12.0, REGULAR))
                        .color(pal.ink_subtle),
                );
            });
            if changed {
                self.dirty = true;
                self.start_session();
            }
        });

        // -- the engine ----------------------------------------------------
        card(ui, pal, |ui| {
            ui.label(
                RichText::new("Suppression")
                    .font(font(15.0, SEMIBOLD))
                    .color(pal.ink),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for (kind, label, note) in [
                    (ModelKind::Best, "Best", "dpdfnet8: the Linux app's model"),
                    (ModelKind::Light, "Light", "dpdfnet2: about half the CPU"),
                ] {
                    let selected = self.cfg.model_kind() == kind;
                    let button = egui::Button::new(
                        RichText::new(format!("{label}  ·  {note}"))
                            .font(font(13.0, MEDIUM))
                            .color(if selected { pal.on_accent } else { pal.ink }),
                    )
                    .fill(if selected { pal.accent } else { pal.surface_raised })
                    .stroke(Stroke::new(
                        1.0,
                        if selected { pal.accent } else { pal.line },
                    ))
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(220.0, 34.0));
                    if ui.add(button).clicked() && !selected {
                        self.cfg.model = Some(kind.name().to_string());
                        self.dirty = true;
                        self.start_session();
                    }
                }
            });
            let mut hold = self.controls.voice_hold;
            if ui
                .checkbox(
                    &mut hold,
                    RichText::new("Ignore voices farther from the microphone")
                        .font(font(13.0, MEDIUM)),
                )
                .changed()
            {
                self.controls.voice_hold = hold;
                self.push_controls();
            }
            ui.label(
                RichText::new(
                    "On, a guest across the table starts cut and stays a few dB lower. \
                     Off for recordings of several people.",
                )
                .font(font(12.0, REGULAR))
                .color(pal.ink_subtle),
            );
        });

        // -- appearance ----------------------------------------------------
        card(ui, pal, |ui| {
            ui.label(
                RichText::new("Appearance")
                    .font(font(15.0, SEMIBOLD))
                    .color(pal.ink),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for (dark, label) in [(true, "Dark"), (false, "Light")] {
                    let selected = self.dark == dark;
                    let button = egui::Button::new(
                        RichText::new(label)
                            .font(font(13.0, MEDIUM))
                            .color(if selected { pal.on_accent } else { pal.ink }),
                    )
                    .fill(if selected { pal.accent } else { pal.surface_raised })
                    .stroke(Stroke::new(
                        1.0,
                        if selected { pal.accent } else { pal.line },
                    ))
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(84.0, 30.0));
                    if ui.add(button).clicked() && !selected {
                        self.dark = dark;
                        self.dirty = true;
                        install_style(ui.ctx(), &palette(dark));
                    }
                }
            });
        });

        // -- files and numbers ---------------------------------------------
        card(ui, pal, |ui| {
            ui.label(
                RichText::new("This copy")
                    .font(font(15.0, SEMIBOLD))
                    .color(pal.ink),
            );
            ui.add_space(4.0);
            let model = self
                .layout
                .model(self.cfg.model_kind())
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "not found".to_string());
            let runtime = self
                .layout
                .onnxruntime()
                .map(|p| format!("{} (found)", p.file_name().unwrap_or_default().to_string_lossy()))
                .unwrap_or_else(|| "onnxruntime.dll (not found)".to_string());
            for (label, value) in [
                ("folder", self.layout.root().display().to_string()),
                ("settings", self.config_path.display().to_string()),
                ("model", model),
                ("runtime", runtime),
            ] {
                ui.horizontal(|ui| {
                    ui.allocate_ui(Vec2::new(76.0, 18.0), |ui| {
                        ui.label(
                            RichText::new(label)
                                .font(font(12.0, MEDIUM))
                                .color(pal.ink_subtle),
                        );
                    });
                    ui.label(
                        RichText::new(value)
                            .font(font(12.0, MONO))
                            .color(pal.ink_muted),
                    );
                });
            }

            ui.add_space(8.0);
            let (dropped, underruns) = self
                .session
                .as_ref()
                .map(|s| s.stats())
                .unwrap_or((levels.dropped, 0));
            let uptime = self
                .running_since
                .map(|t| t.elapsed().as_secs())
                .unwrap_or(0);
            let engine = self
                .session
                .as_ref()
                .map(|s| (s.engine_name, s.latency_ms))
                .unwrap_or((&"-", 0.0));
            ui.label(
                RichText::new(format!(
                    "{} · {:.0} ms latency · running {}s · {} samples dropped · {} gaps",
                    engine.0, engine.1, uptime, dropped, underruns
                ))
                .font(font(12.0, MONO))
                .color(pal.ink_subtle),
            );
            if let Some(error) = &levels.engine_error {
                ui.label(
                    RichText::new(format!("the engine failed on a hop: {error}"))
                        .font(font(12.0, REGULAR))
                        .color(pal.danger),
                );
            }

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Save now").font(font(13.0, MEDIUM)))
                            .fill(pal.surface_raised)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(96.0, 30.0)),
                    )
                    .clicked()
                {
                    self.save_now();
                    self.notice = Some(Notice::info(format!(
                        "saved {}",
                        self.config_path.display()
                    )));
                }
                if ui
                    .add(
                        egui::Button::new(RichText::new("Open folder").font(font(13.0, MEDIUM)))
                            .fill(pal.surface_raised)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(110.0, 30.0)),
                    )
                    .clicked()
                {
                    if let Err(e) = std::process::Command::new("explorer")
                        .arg(self.layout.root())
                        .spawn()
                    {
                        self.notice = Some(Notice::error(format!("cannot open the folder: {e}")));
                    }
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Restore defaults").font(font(13.0, MEDIUM)),
                        )
                        .fill(pal.surface_raised)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(140.0, 30.0)),
                    )
                    .clicked()
                {
                    self.restore_defaults();
                }
            });
        });
    }
}

impl eframe::App for HushMic {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        if ctx.input(|i| i.viewport().close_requested()) {
            self.save_now();
        }
        if let Some(limit) = self.smoke {
            if self.frames >= limit as u64 {
                println!(
                    "hushmic: the window drew {limit} frames ({}, {} microphones, {} outputs)",
                    if self.session.is_some() { "running" } else { "not running" },
                    self.inputs.len(),
                    self.outputs.len()
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.tick_save();
        self.ui(ctx);
    }
}

// ---------------------------------------------------------------------------
// Small pieces of drawing
// ---------------------------------------------------------------------------

fn strength_explanation(index: usize) -> &'static str {
    match index {
        0 => "Off: no suppression at all. Apps hear the raw microphone.",
        1 => "Gentle: the noise goes down a little. Room tone stays, and so does the fan.",
        2 => "Medium: a quiet room; the keyboard is still faintly there.",
        3 => "Strong: the everyday setting. Everything that is not your voice drops far.",
        _ => "Maximum: the pauses go silent too. The most it can do.",
    }
}

/// A card: the surface every block of the window sits on.
fn card(ui: &mut egui::Ui, pal: &Palette, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(pal.surface)
        .stroke(Stroke::new(1.0, pal.line))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui);
        });
    ui.add_space(12.0);
}

fn notice_card(ui: &mut egui::Ui, pal: &Palette, notice: &Notice) {
    let (accent, fill) = match notice.kind {
        Kind::Info => (pal.accent, pal.surface),
        Kind::Warn => (pal.warn, pal.surface),
        Kind::Error => (pal.danger, pal.surface),
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, accent))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new(notice.text.as_str())
                    .font(font(13.0, REGULAR))
                    .color(pal.ink),
            );
        });
}

/// A two-state button that shows its state in its fill. Returns whether it was
/// clicked; the caller flips the state and tells the pipeline.
fn toggle(ui: &mut egui::Ui, pal: &Palette, label: &str, on: bool, on_fill: Color32) -> bool {
    let text = RichText::new(label)
        .font(font(13.5, MEDIUM))
        .color(if on { pal.on_accent } else { pal.ink });
    let button = egui::Button::new(text)
        .fill(if on { on_fill } else { pal.surface_raised })
        .stroke(Stroke::new(1.0, if on { on_fill } else { pal.line }))
        .corner_radius(CornerRadius::same(8))
        .min_size(Vec2::new(84.0, 32.0));
    ui.add(button).clicked()
}

fn level_colour(level: f32, pal: &Palette) -> Color32 {
    if level > 0.94 {
        pal.danger
    } else if level > 0.80 {
        pal.warn
    } else {
        pal.accent
    }
}

/// A name to show for the cable: the device's, or what it will be.
fn cable_name(chosen: &Option<String>) -> String {
    match chosen {
        Some(name) if devices::is_virtual_cable(name) => name.clone(),
        Some(name) => format!("{name} (not a virtual cable)"),
        None => "CABLE Input".to_string(),
    }
}

/// One labelled meter: a spectrum strip, then the level bar with its hold.
fn meter(
    ui: &mut egui::Ui,
    pal: &Palette,
    label: &str,
    rms_db: f32,
    peak_db: f32,
    hold_db: f32,
    bars: &[f32],
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(font(13.0, MEDIUM))
                .color(pal.ink_muted),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{:>4.0} dB", rms_db))
                    .font(font(12.0, MONO))
                    .color(pal.ink_subtle),
            );
        });
    });

    // Spectrum: one bar per band, newest on the left edge of its slot.
    let height = 62.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(8), pal.surface_raised);
    if !bars.is_empty() {
        let gap = 2.0;
        let slot = (rect.width() - gap) / bars.len() as f32;
        for (i, level) in bars.iter().enumerate() {
            let level = level.clamp(0.0, 1.0);
            let h = (level * (height - 8.0)).max(1.0);
            let x = rect.left() + gap * 0.5 + i as f32 * slot;
            let bar = Rect::from_min_max(
                egui::pos2(x + 0.5, rect.bottom() - 4.0 - h),
                egui::pos2(x + slot - 1.0, rect.bottom() - 4.0),
            );
            painter.rect_filled(bar, CornerRadius::same(1), level_colour(level, pal));
        }
    }

    ui.add_space(6.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 14.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(4), pal.surface_raised);
    let span = 0.0 - meters::FLOOR_DB;
    let fraction = |db: f32| ((db - meters::FLOOR_DB) / span).clamp(0.0, 1.0);

    let filled = rect.width() * fraction(rms_db);
    if filled > 0.5 {
        let fill = Rect::from_min_max(
            rect.min,
            egui::pos2(rect.left() + filled, rect.bottom()),
        );
        painter.rect_filled(fill, CornerRadius::same(4), level_colour(fraction(peak_db), pal));
    }
    let hold_x = rect.left() + rect.width() * fraction(hold_db);
    painter.line_segment(
        [
            egui::pos2(hold_x, rect.top() + 1.0),
            egui::pos2(hold_x, rect.bottom() - 1.0),
        ],
        Stroke::new(2.0, pal.ink),
    );
}

/// A vertical fader for one EQ band: click or drag, centre is 0 dB.
fn fader(ui: &mut egui::Ui, pal: &Palette, gain_db: &mut f32, height: f32) -> egui::Response {
    let (rect, mut response) =
        ui.allocate_exact_size(Vec2::new(30.0, height), Sense::click_and_drag());
    let travel = rect.height() * 0.5 - 10.0;

    if response.dragged() || response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let t = ((rect.center().y - pos.y) / travel).clamp(-1.0, 1.0);
            // Half-decibel steps: fine enough to tune, coarse enough to hit.
            let next = ((t * eq::MAX_GAIN_DB) * 2.0).round() / 2.0;
            if (next - *gain_db).abs() > f32::EPSILON {
                *gain_db = next;
                response.mark_changed();
            }
        }
    }

    let painter = ui.painter();
    let track = Rect::from_center_size(rect.center(), Vec2::new(4.0, rect.height() - 4.0));
    painter.rect_filled(track, CornerRadius::same(2), pal.surface_raised);
    // The zero line, so a flat curve reads at a glance.
    painter.line_segment(
        [
            egui::pos2(rect.center().x - 9.0, rect.center().y),
            egui::pos2(rect.center().x + 9.0, rect.center().y),
        ],
        Stroke::new(1.0, pal.line),
    );
    let handle_y = rect.center().y - (*gain_db / eq::MAX_GAIN_DB) * travel;
    let (top, bottom) = if handle_y < rect.center().y {
        (handle_y, rect.center().y)
    } else {
        (rect.center().y, handle_y)
    };
    painter.rect_filled(
        Rect::from_min_max(
            egui::pos2(rect.center().x - 2.0, top),
            egui::pos2(rect.center().x + 2.0, bottom),
        ),
        CornerRadius::same(2),
        pal.accent,
    );
    let handle = egui::pos2(rect.center().x, handle_y);
    if response.hovered() || response.dragged() {
        painter.circle_stroke(handle, 8.0, Stroke::new(1.0, pal.accent));
    }
    painter.circle_filled(handle, 6.0, pal.accent);
    response
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// The window's icon: five bars on the dark ground, drawn here so the zip
/// needs no `.ico` beside it.
fn window_icon() -> egui::IconData {
    const N: u32 = 64;
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    let ground = [0x12u8, 0x15, 0x16, 0xff];
    let accent = [0x00u8, 0xf0, 0xf8, 0xff];
    let heights = [0.30f32, 0.62, 0.90, 0.62, 0.30];
    for y in 0..N {
        for x in 0..N {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            // A 14 px rounded square, transparent outside it.
            let cx = fx.clamp(14.0, N as f32 - 14.0);
            let cy = fy.clamp(14.0, N as f32 - 14.0);
            if ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt() > 14.0 {
                continue;
            }
            let mut pixel = ground;
            for (index, tall) in heights.iter().enumerate() {
                let left = 9.0 + index as f32 * 9.5;
                let half = tall * 30.0 * 0.5;
                if fx >= left && fx < left + 6.5 && (fy - N as f32 * 0.5).abs() <= half {
                    pixel = accent;
                }
            }
            let at = ((y * N + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&pixel);
        }
    }
    egui::IconData {
        rgba,
        width: N,
        height: N,
    }
}

/// Open the window. Returns when it closes.
pub fn run(
    layout: Layout,
    config_path: PathBuf,
    cfg: Config,
    smoke: Option<u32>,
) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("HushMic")
            .with_inner_size([1000.0, 780.0])
            .with_min_inner_size([860.0, 640.0])
            .with_icon(Arc::new(window_icon())),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    let creator = move |cc: &eframe::CreationContext<'_>| {
        let app: Box<dyn eframe::App> =
            Box::new(HushMic::new(cc, layout, config_path, cfg, smoke));
        Ok(app)
    };

    // egui-wgpu panics - rather than returning an error - when the machine has
    // no adapter it can use, which is what a remote session or a virtual
    // machine without a GPU looks like. A panic with no explanation in a
    // portable app is useless, so this one becomes a sentence the user can act
    // on; every other panic is left alone, because those are bugs.
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        eframe::run_native("HushMic", options, Box::new(creator))
    }));
    match outcome {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(format!("cannot open the window: {e}")),
        Err(payload) => {
            let text = panic_text(payload.as_ref());
            if text.contains("adapter") || text.contains("GPU") || text.contains("gpu") {
                Err(format!(
                    "the window needs a Direct3D 12 device and this session has none \
                     ({text}).\n\
                     Remote desktop sessions and virtual machines without a GPU \
                     sometimes have no software renderer either; `hushmic run` is \
                     the same pipeline with no window, and `hushmic --help` lists \
                     the rest."
                ))
            } else {
                std::panic::resume_unwind(payload)
            }
        }
    }
}

/// A panic's message, which is a `&str` for `panic!("literal")` and a `String`
/// for `panic!("{formatted}")`.
fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with no message".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> HushMic {
        HushMic::blank(
            Layout::at(PathBuf::from("C:/hushmic"), true),
            PathBuf::from("C:/hushmic/hushmic.toml"),
            Config::default(),
            None,
        )
    }

    fn draw(app: &mut HushMic) -> egui::FullOutput {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        install_style(&ctx, &palette(app.dark));
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                Vec2::new(1000.0, 780.0),
            )),
            ..Default::default()
        };
        ctx.run(input, |ctx| app.ui(ctx))
    }

    #[test]
    fn every_page_draws() {
        let mut app = app();
        for page in [Page::Live, Page::Equaliser, Page::Settings] {
            app.page = page;
            let output = draw(&mut app);
            assert!(
                !output.shapes.is_empty(),
                "{page:?} produced no geometry at all"
            );
        }
    }

    #[test]
    fn a_second_frame_after_a_change_still_draws() {
        let mut app = app();
        draw(&mut app);
        app.controls.attenuation_db = config::STRENGTH_GENTLE_DB;
        app.controls.eq.apply_preset("Voice");
        app.controls.muted = true;
        app.page = Page::Equaliser;
        let output = draw(&mut app);
        assert!(!output.shapes.is_empty());
    }

    #[test]
    fn the_strength_buttons_cover_every_step() {
        for (index, (label, db)) in config::STRENGTHS.iter().enumerate() {
            assert_eq!(config::strength_index(*db), index, "{label}");
            assert!(!strength_explanation(index).is_empty());
        }
    }

    #[test]
    fn a_named_cable_reads_as_itself() {
        assert_eq!(cable_name(&None), "CABLE Input");
        assert_eq!(
            cable_name(&Some("CABLE Input (VB-Audio Virtual Cable)".into())).starts_with("CABLE"),
            true
        );
        assert!(cable_name(&Some("Speakers".into())).contains("not a virtual cable"));
    }

    #[test]
    fn the_icon_is_a_rgba_square_with_visible_pixels() {
        let icon = window_icon();
        assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
        assert!(icon.rgba.chunks(4).any(|p| p[3] == 255), "no opaque pixel");
        assert!(icon.rgba.chunks(4).any(|p| p[3] == 0), "no rounded corner");
    }
}
