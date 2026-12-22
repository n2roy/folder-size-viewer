use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Margin, RichText, Shadow,
    Stroke, Vec2,
};

use crate::registry::{self, RegistrationStatus};

pub struct SetupApp {
    status: RegistrationStatus,
    scan_depth: usize,
    feedback: Option<(String, bool)>, // (message, is_error)
}

impl SetupApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_dark_theme(&cc.egui_ctx);
        Self {
            status: registry::query_status(),
            scan_depth: registry::load_scan_depth(),
            feedback: None,
        }
    }

    fn refresh_status(&mut self) {
        self.status = registry::query_status();
    }
}

fn load_windows_font(ctx: &egui::Context) {
    let candidates = [r"C:\Windows\Fonts\segoeui.ttf", r"C:\Windows\Fonts\seguisb.ttf"];
    if let Ok(bytes) = std::fs::read(candidates[0]) {
        let mut fonts = FontDefinitions::default();
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
        if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
            prop.insert(0, "segoe_ui".to_owned());
        }
        ctx.set_fonts(fonts);
    }
}

pub fn apply_dark_theme(ctx: &egui::Context) {
    load_windows_font(ctx);
    ctx.set_theme(egui::ThemePreference::Dark);

    let mut visuals = egui::Visuals::dark();
    // Windows 11 Dark Mode File Explorer palette
    visuals.window_fill = Color32::from_rgb(44, 44, 44);
    visuals.window_stroke = Stroke::new(1.0, Color32::from_rgb(64, 64, 64));
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };

    visuals.panel_fill = Color32::from_rgb(25, 25, 25);
    visuals.extreme_bg_color = Color32::from_rgb(32, 32, 32);
    visuals.faint_bg_color = Color32::from_rgb(36, 36, 36);

    // Subtle Windows 11 blue-cyan accent
    visuals.selection.bg_fill = Color32::from_rgb(46, 62, 78);
    visuals.selection.stroke = Stroke::new(1.0, Color32::from_rgb(96, 205, 255));

    visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(32, 32, 32);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(52, 52, 52));
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(218, 218, 218));

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(43, 43, 43);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(58, 58, 58));
    visuals.widgets.inactive.corner_radius = CornerRadius::same(5);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(236, 236, 236));

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(56, 56, 56);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(76, 76, 76));
    visuals.widgets.hovered.corner_radius = CornerRadius::same(5);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::from_rgb(255, 255, 255));

    visuals.widgets.active.bg_fill = Color32::from_rgb(66, 66, 66);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, Color32::from_rgb(96, 205, 255));
    visuals.widgets.active.corner_radius = CornerRadius::same(5);

    visuals.widgets.open.bg_fill = Color32::from_rgb(54, 54, 54);
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, Color32::from_rgb(76, 76, 76));
    visuals.widgets.open.corner_radius = CornerRadius::same(5);

    ctx.set_visuals(visuals);
}

impl eframe::App for SetupApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let frame = egui::Frame::central_panel(ui.style())
            .fill(Color32::from_rgb(32, 32, 32))
            .inner_margin(Margin::same(22));

        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 10.0);

            ui.label(
                RichText::new("Show Folder Size")
                    .size(21.0)
                    .strong()
                    .color(Color32::from_rgb(245, 245, 245)),
            );
            ui.label(
                RichText::new(
                    "Portable Windows Explorer context menu setup (per-user, no admin required)",
                )
                .size(12.0)
                .color(Color32::from_rgb(168, 168, 168)),
            );

            ui.add_space(2.0);

            // Status card
            let card_frame = egui::Frame::new()
                .fill(Color32::from_rgb(43, 43, 43))
                .stroke(Stroke::new(1.0, Color32::from_rgb(58, 58, 58)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(14));

            card_frame.show(ui, |ui| {
                ui.set_width(ui.available_width());

                let (dot_color, status_text, status_color) = if self.status.is_fully_registered() {
                    if self.status.matches_current_exe() {
                        (
                            Color32::from_rgb(108, 203, 95),
                            "Registered in right-click menu",
                            Color32::from_rgb(166, 232, 158),
                        )
                    } else {
                        (
                            Color32::from_rgb(252, 225, 0),
                            "Registered (points to a different location)",
                            Color32::from_rgb(253, 232, 107),
                        )
                    }
                } else if self.status.is_partially_registered() {
                    (
                        Color32::from_rgb(252, 225, 0),
                        "Partially registered",
                        Color32::from_rgb(253, 232, 107),
                    )
                } else {
                    (
                        Color32::from_rgb(148, 148, 148),
                        "Not registered in right-click menu",
                        Color32::from_rgb(220, 220, 220),
                    )
                };

                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 4.5, dot_color);
                    ui.label(
                        RichText::new(status_text)
                            .size(13.5)
                            .strong()
                            .color(status_color),
                    );
                });

                ui.add_space(3.0);
                ui.label(
                    RichText::new(format!("Current exe: {}", self.status.current_exe))
                        .size(11.5)
                        .color(Color32::from_rgb(172, 172, 172)),
                );

                if let Some(err) = &self.status.current_exe_error {
                    ui.label(
                        RichText::new(err)
                            .size(11.5)
                            .color(Color32::from_rgb(255, 153, 164)),
                    );
                } else if self.status.is_fully_registered() && !self.status.matches_current_exe() {
                    let existing = self
                        .status
                        .registered_dir_exe
                        .as_deref()
                        .or(self.status.registered_bg_exe.as_deref())
                        .unwrap_or("unknown");
                    ui.label(
                        RichText::new(format!(
                            "Registered exe: {existing}\nClick Add below to update the menu to this location."
                        ))
                        .size(11.5)
                        .color(Color32::from_rgb(253, 232, 107)),
                    );
                }
            });

            // Default scan depth selector (1..=10)
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Default scan depth:")
                        .size(12.0)
                        .color(Color32::from_rgb(200, 200, 200)),
                );
                let prev = self.scan_depth;
                egui::ComboBox::from_id_salt("setup_depth_combo")
                    .selected_text(format!("{}", self.scan_depth))
                    .width(58.0)
                    .show_ui(ui, |ui| {
                        for d in registry::MIN_SCAN_DEPTH..=registry::MAX_SCAN_DEPTH {
                            ui.selectable_value(&mut self.scan_depth, d, format!("{d}"));
                        }
                    });
                if self.scan_depth != prev {
                    registry::save_scan_depth(self.scan_depth);
                }
                ui.label(
                    RichText::new("cache depth (1–10); totals always include all nested files")
                        .size(11.0)
                        .color(Color32::from_rgb(142, 142, 142)),
                );
            });

            ui.add_space(2.0);

            // Action buttons
            ui.horizontal(|ui| {
                let add_btn = egui::Button::new(
                    RichText::new("Add 'Show Folder Size' to Right-Click Menu")
                        .size(12.5)
                        .strong()
                        .color(Color32::from_rgb(12, 12, 12)),
                )
                .fill(Color32::from_rgb(76, 194, 255))
                .stroke(Stroke::new(1.0, Color32::from_rgb(112, 208, 255)))
                .corner_radius(CornerRadius::same(5))
                .min_size(Vec2::new(272.0, 34.0));

                if ui.add(add_btn).clicked() {
                    match registry::register() {
                        Ok(()) => {
                            self.refresh_status();
                            self.feedback = Some((
                                "Added 'Show Folder Size' to the Explorer right-click menu."
                                    .to_string(),
                                false,
                            ));
                        }
                        Err(e) => {
                            self.feedback = Some((e, true));
                        }
                    }
                }

                let remove_btn = egui::Button::new(
                    RichText::new("Remove from Right-Click Menu")
                        .size(12.5)
                        .color(Color32::from_rgb(236, 236, 236)),
                )
                .fill(Color32::from_rgb(51, 51, 51))
                .stroke(Stroke::new(1.0, Color32::from_rgb(68, 68, 68)))
                .corner_radius(CornerRadius::same(5))
                .min_size(Vec2::new(190.0, 34.0));

                if ui
                    .add_enabled(
                        self.status.directory_registered || self.status.background_registered,
                        remove_btn,
                    )
                    .clicked()
                {
                    match registry::unregister() {
                        Ok(()) => {
                            self.refresh_status();
                            self.feedback = Some((
                                "Removed 'Show Folder Size' from the right-click menu.".to_string(),
                                false,
                            ));
                        }
                        Err(e) => {
                            self.feedback = Some((e, true));
                        }
                    }
                }
            });

            if let Some((msg, is_error)) = &self.feedback {
                let color = if *is_error {
                    Color32::from_rgb(255, 153, 164)
                } else {
                    Color32::from_rgb(166, 232, 158)
                };
                ui.label(RichText::new(msg).size(12.0).color(color));
            }

            ui.add_space(2.0);
            ui.separator();

            ui.label(
                RichText::new(
                    "Note: On Windows 11, \"Show Folder Size\" appears under \"Show more options\" \
                     (or press Shift+Right-Click on a folder or folder background).",
                )
                .size(11.5)
                .color(Color32::from_rgb(172, 172, 172)),
            );
            ui.label(
                RichText::new(
                    "If you move this executable later, launch it again and click Add to update the registered path.",
                )
                .size(11.0)
                .color(Color32::from_rgb(130, 130, 130)),
            );
        });
    }
}
