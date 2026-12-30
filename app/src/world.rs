//! World data on a tile: collision, navmesh, lights, water and the height map, each drawn from the game's files.
//!
//! Pick a terrain tile (`/api/world` lists them) and a kind; the backend makes that kind of the tile into a model
//! (`/api/glb?p=/world/<tile>/<kind>`, src/world.rs in vicerpf), which the model view draws, turns and exports.
//! VICERPF_APP_WORLD=<tile>/<kind> opens on that tile and kind (for checks).

use crate::backend::Backend;
use crate::model::ModelView;
use crate::Texts;
use eframe::egui;

/// The kinds: the path's word and the English text shown.
pub(crate) const KINDS: [(&str, &str); 5] = [("collision", "Collision"), ("navmesh", "Navmesh"), ("lights", "Lights"), ("water", "Water"), ("height", "Height map")];

/// A tile that has all five kinds: about a quarter of it sea, 8,918 distant lights, collision and navmeshes.
const SAMPLE: &str = "s02_w01";

#[derive(Default)]
pub struct WorldView {
    tiles: Option<Result<Vec<String>, String>>,
    tile: String,
    kind: usize,
    model: ModelView,
}

impl WorldView {
    #[cfg(test)]
    pub fn tiles(&self) -> &[String] {
        self.tiles.as_ref().unwrap().as_ref().unwrap()
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts) {
        if self.tiles.is_none() {
            let Ok(api) = b.api() else {
                ui.label(t.t("Waiting for vicerpf…"));
                return;
            };
            self.tiles = Some(api.json("/api/world").and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string())));
            let (tile, kind) = match std::env::var("VICERPF_APP_WORLD") {
                Ok(w) => w.split_once('/').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((w, String::new())),
                Err(_) => (SAMPLE.to_string(), String::new()),
            };
            self.tile = tile;
            self.kind = KINDS.iter().position(|k| k.0 == kind).unwrap_or(0);
        }
        let tiles = match &self.tiles {
            Some(Ok(t)) => t,
            Some(Err(e)) => {
                ui.colored_label(egui::Color32::LIGHT_RED, e.as_str());
                if ui.button(t.t("Try again")).clicked() {
                    self.tiles = None;
                }
                return;
            }
            None => return,
        };
        ui.horizontal(|ui| {
            ui.label(t.t("Tile"));
            egui::ComboBox::from_id_salt("world-tile").selected_text(self.tile.as_str()).height(400.0).show_ui(ui, |ui| {
                for tile in tiles {
                    ui.selectable_value(&mut self.tile, tile.clone(), tile.as_str());
                }
            });
            ui.separator();
            for (i, (_, text)) in KINDS.iter().enumerate() {
                ui.selectable_value(&mut self.kind, i, t.t(text));
            }
        });
        ui.label(t.t("Each tile is 512 m square. Lights are marked by their colour, larger for a longer range; the height map is coloured from the tile's lowest ground to its highest."));
        let path = format!("/world/{}/{}", self.tile, KINDS[self.kind].0);
        self.model.ui(ui, b, t, &path);
    }
}
