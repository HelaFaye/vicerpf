//! Player: every mod in the launcher's mods folder in one list, with a switch each, for people who only want to play. As the old
//! window's Player page (/api/mods, /api/switch, /api/uninstall). It shares the Changes tab's state: the launcher, the mod loader and
//! the zips that are installed are the same on both.

use crate::backend::Backend;
use crate::changes::{Act, ChangesView, How, Listed};
use crate::Texts;
use eframe::egui::{self, Color32, RichText};
use std::time::{Duration, Instant};

/// How wide the page gets.
const WIDTH: f32 = 760.0;
/// How long "Uninstall it?" is there for the second click, and how soon after the first a click does not count: it was a double click.
const SURE: Duration = Duration::from_secs(5);
const DOUBLE: Duration = Duration::from_millis(400);

/// The line below a mod's name.
fn about(m: &Listed, t: &Texts) -> String {
    let kind = match m.kind.as_str() {
        _ if m.menu => t.t("Menu (.asi)"),
        "archive" => t.t("Archive"),
        "asi" => ".asi",
        _ => "Lua",
    };
    let mut parts = vec![if m.version.is_empty() { kind.to_string() } else { format!("{kind} {}", m.version) }];
    if !m.author.is_empty() {
        parts.push(format!("{} {}", t.t("by"), m.author));
    }
    // a Lua mod's own name can be another one than its folder's, which is what a person looks for to delete it
    if m.kind == "lua" && m.id != m.name {
        parts.push(t.t("in {folder}").replace("{folder}", &format!("scripts\\{}", m.id)));
    }
    if m.menu && !m.aside {
        parts.push(t.t("only one is on at a time").to_string());
    }
    let said = parts.join(", ");
    if m.aside { format!("{said}. {}", t.t("ViceHook left it out after a crash. ViceMenu turns it on again, under Mods.")) } else { said }
}

/// An on/off switch, for the mouse and for the keyboard.
fn switch(ui: &mut egui::Ui, on: bool, name: &str) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(34.0, 18.0), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), on, name));
    let (back, knob, x) = if on { (Color32::from_rgb(0x1f, 0x7f, 0x86), Color32::WHITE, rect.right() - 9.0) } else { (Color32::from_rgb(0x3a, 0x40, 0x50), Color32::from_rgb(0xc3, 0xc8, 0xd2), rect.left() + 9.0) };
    ui.painter().rect_filled(rect, 9.0, back);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 6.0, knob);
    if r.has_focus() || r.hovered() {
        let line = if r.has_focus() { egui::Stroke::new(2.0, Color32::from_rgb(0x3f, 0xc1, 0xc9)) } else { ui.visuals().widgets.hovered.bg_stroke };
        ui.painter().rect_stroke(rect.expand(2.0), 11.0, line, egui::StrokeKind::Outside);
    }
    r
}

impl ChangesView {
    pub fn player_ui(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts) {
        let ctx = ui.ctx().clone();
        self.shown(&ctx, b, t);
        // a file was put into the folder, or a menu switched one off, while this window was behind the others
        if self.changing.is_empty() && self.busy == 0 && ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
            self.read_again(&ctx, b);
        }
        // the keyboard is on the switch again that it was on before the change
        if self.changing.is_empty() {
            if let Some(id) = self.focus.take().filter(|_| ctx.memory(|m| m.focused().is_none())) {
                ctx.memory_mut(|m| m.request_focus(id));
            }
        }
        // where it is read from any place of a long list
        if let Some((n, how)) = &self.note {
            egui::Panel::bottom("player-note").show(ui, |ui| ui.add(egui::Label::new(RichText::new(n).color(how.color())).wrap()));
        }
        egui::ScrollArea::vertical().id_salt(self.gta5.open).auto_shrink([false, false]).show(ui, |ui| {
            let mut page = ui.available_rect_before_wrap();
            page.min.x += ((page.width() - WIDTH) / 2.0).max(0.0);
            page.set_width(page.width().min(WIDTH));
            ui.scope_builder(egui::UiBuilder::new().max_rect(page), |ui| if self.gta5.open { self.gta5_ui(ui, &ctx, b, t) } else { self.page(ui, &ctx, b, t) });
        });
    }

    fn page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, b: &Backend, t: &Texts) {
        // before the pick no folder is the player's
        let known = self.launcher.as_ref().is_some_and(|l| l.chosen);
        let all: &[Listed] = if known { &self.mods.all } else { &[] };
        let any = |kind: &str| all.iter().any(|m| m.kind == kind);
        let (archives, asi, lua) = (any("archive"), any("asi"), any("lua"));
        ui.add_space(4.0);
        ui.heading(t.t("Mods"));
        self.launcher_ui(ui, ctx, b, t, true);
        // only an archive mod needs the loader: before the first one it is no warning
        self.loader_ui(ui, ctx, b, t, archives);
        ui.add_space(6.0);
        self.list(ui, ctx, b, t, known);
        ui.add_space(12.0);
        self.zips_ui(ui, t, true);
        ui.add_space(6.0);
        self.gta5_button(ui, t);
        ui.add_space(12.0);
        if archives {
            ui.weak(t.t("Turning an archive mod on or off rebuilds the archives it changes. For a big one that can take a few minutes."));
        }
        if archives || asi || lua {
            ui.weak(t.t("Close the game before you change a mod."));
        }
        if known {
            if let Some(l) = &self.mods.leftover {
                ui.colored_label(How::Warned.color(), l);
            }
            if !self.mods.root.is_empty() {
                ui.weak(t.t("The mods are in {folder}").replace("{folder}", &self.mods.root));
            }
        }
        if asi {
            ui.weak(t.t("To remove an .asi mod, delete its file there."));
        }
        if lua {
            ui.weak(t.t("To remove a Lua mod, delete its folder in scripts there."));
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, b: &Backend, t: &Texts, known: bool) {
        if !known || self.mods.all.is_empty() {
            // the first answers are not here yet
            if self.launcher.is_none() || known && self.mods.root.is_empty() {
                if self.busy > 0 {
                    ui.spinner();
                }
            } else {
                ui.weak(t.t(if known { "No mods yet." } else { "Pick your launcher first. Its mods are listed here then." }));
            }
            return;
        }
        if let Some((_, since)) = &self.sure {
            let left = SURE.saturating_sub(since.elapsed());
            if left.is_zero() {
                self.sure = None;
            } else {
                // drawn again when it is over, whatever else is drawn until then
                ctx.request_repaint_after(left);
            }
        }
        let line = |ui: &mut egui::Ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
            ui.painter().hline(r.x_range(), r.center().y, ui.visuals().widgets.noninteractive.bg_stroke);
        };
        // as wide as either of its texts, so nothing moves when it asks
        let font = egui::TextStyle::Button.resolve(ui.style());
        let text = ["Uninstall", "Uninstall it?"].map(|s| ui.painter().layout_no_wrap(t.t(s).to_string(), font.clone(), Color32::WHITE).size().x).into_iter().fold(0.0, f32::max);
        let button = text + 2.0 * ui.spacing().button_padding.x;
        // one change of the archives at a time
        let building = self.sending() || self.changing.iter().any(|c| c.0.starts_with("archive:"));
        let mut act = None;
        line(ui);
        for m in &self.mods.all {
            let key = m.key();
            let now = self.changing.iter().find(|c| c.0 == key).map(|c| t.t(c.1));
            let archive = m.kind == "archive";
            let stop = now.is_some() || building && archive;
            ui.add_space(4.0);
            let right = if archive { 34.0 + 14.0 + button + 14.0 } else { 34.0 + 14.0 };
            let size = egui::vec2((ui.available_width() - right).max(60.0), 0.0);
            let whole = ui.available_rect_before_wrap().x_range();
            let r = ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let name = RichText::new(&m.name).strong().size(14.0);
                ui.add(egui::Label::new(if m.on { name } else { name.color(ui.visuals().weak_text_color()) }).wrap()).on_hover_text(if m.description.is_empty() { &m.name } else { &m.description });
                ui.add(egui::Label::new(RichText::new(now.map_or_else(|| about(m, t), String::from)).weak()).wrap());
            }).response.rect;
            let row = egui::Rect::from_x_y_ranges(whole, r.y_range());
            // its own id: egui counts the others from the top, so a line that comes or goes there would take the keyboard off the switch
            let mut end = ui.new_child(egui::UiBuilder::new().scope_id(egui::Id::unique(("player", &key))).max_rect(row).layout(egui::Layout::right_to_left(egui::Align::Center)));
            end.spacing_mut().item_spacing.x = 14.0;
            end.add_space(2.0);
            let sw = end.add_enabled_ui(!stop && !m.aside, |ui| switch(ui, m.on, &m.name)).inner;
            if sw.clicked() {
                act = Some(Act::Switch { kind: m.kind.clone(), id: m.id.clone(), name: m.name.clone(), on: !m.on });
            }
            if archive {
                // asked once more, in place: the mod's files are gone after it
                let asks = self.sure.as_ref().filter(|s| s.0 == key).map(|s| s.1);
                let label = t.t(if asks.is_some() { "Uninstall it?" } else { "Uninstall" });
                if end.add_enabled(!stop, egui::Button::new(label).min_size(egui::vec2(button, 0.0))).clicked() {
                    match asks {
                        None => self.sure = Some((key.clone(), Instant::now())),
                        Some(since) if since.elapsed() >= DOUBLE => act = Some(Act::Uninstall(m.name.clone())),
                        Some(_) => {}
                    }
                }
            }
            ui.add_space(4.0);
            line(ui);
        }
        if let Some(act) = act {
            self.sure = None;
            // what an earlier change said is no longer so
            self.note = None;
            self.focus = ctx.memory(|m| m.focused());
            self.go(ctx, b, t, act);
        }
    }
}
