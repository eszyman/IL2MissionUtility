//! # airfield.rs — Airfield mode
//!
//! One mode of [`super::GroupGeneratorApp`]. This file owns the Airfield
//! page: load and export panels, the harvest section, the field-spawn
//! aircraft list, and the air-start bank. The two aircraft lists are
//! separate. Harvested airfields from the database folder are listed
//! together; each one keeps its own field-spawn aircraft. Instructions sit
//! at the top of the right column. The list then splits airbases and every
//! air start inside the map area from the rest, then by DPRK or NATO, and
//! marks a field with no runway group as data required. A harvested file
//! whose country sits on the wrong side of the front is left out. A field
//! inside a salient can be placed as NATO or as DPRK. With no front drawn
//! on the map, that line is the 38th parallel.
//!
//! `ui.rs` is the anchor. It owns the app struct (the `airfield_*` /
//! `air_start*` / `harvest_*` fields), the mode rail, and the shortcuts,
//! and it calls the hooks listed below. State stays on the app.
//!
//! Hooks `ui.rs` calls (keep these `pub(super)`):
//! * `airfield_page` — the tab
//! * `export_airfield` — Generate / Ctrl G
//! * `load_airfield` — Load / Ctrl O
//! * `poll_harvest` — each frame, on every tab
//!
//! Presentation only. Group text is built by [`crate::airfield`],
//! [`crate::harvest`], and [`crate::airstart`].

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, Align2, FontId, Layout, RichText, Sense, Stroke, Vec2};

use crate::aircraft::{COUNTRIES, country_is_nato};
use crate::airfield::{
    EASTERN_PLANE_COALITIONS, WESTERN_PLANE_COALITIONS, clean_airfield, inspect_airfield,
};
use crate::airstart::{self, AirStartPlane};
use crate::ast::Il2Entity;
use crate::frontlines::MapRefGroup;
use crate::harvest::{GenWatcher, HarvestOutcome, find_gen_file, harvest_file, place_field_spawn};
use crate::help::HelpTopic;
use crate::korea_fields::{self, HarvestHit};
use crate::mapclip::{WorldAabb, in_salient_zone, on_dprk_side};
use crate::parser::parse_il2_document;
use crate::provisions::{self, guess_nato};
use crate::scramble::{ScrambleConfig, read_scramble};
use crate::serialize::serialize_group;
use crate::shell;
use crate::theme::{self, c};

use super::{
    AirfieldView, AppMode, MapDrawingMode, Status, builder, center_panel, country_short, dialog,
    group_digits, labeled_slider_suffix, mode_slot, save_with_sidecars, side_panel,
};

/// One harvested file kept so a later front can swap in the other coalition.
/// Aircraft edits stay on the file while that coalition is off the list.
#[derive(Clone)]
pub(super) struct PooledAirbase {
    pub group: MapRefGroup,
    pub from_folder: bool,
    pub planes: Vec<AirStartPlane>,
    pub nato: Option<bool>,
    pub western: Option<bool>,
    pub scramble: Option<ScrambleConfig>,
}

/// One row of `catalog.Group`. Kept so a field inside the map area can be
/// named even when its harvested group file is missing.
#[derive(Clone)]
pub(super) struct IndexedAirbase {
    pub name: String,
    pub x: f64,
    pub z: f64,
    pub file: String,
    pub country: i32,
}

pub(super) fn catalog_index(dir: &Path) -> Vec<IndexedAirbase> {
    crate::harvest::read_catalog(&dir.join("catalog.Group"))
        .unwrap_or_default()
        .into_iter()
        .map(|record| IndexedAirbase {
            name: record.name,
            x: record.x,
            z: record.z,
            file: record.file,
            country: record.country,
        })
        .collect()
}

/// One airfield open on the Airfield tab. `planes` is that field's spawn
/// list, not the air-start bank.
#[derive(Clone)]
pub(super) struct AirbaseSlot {
    pub path: PathBuf,
    pub root: Il2Entity,
    pub info: crate::airfield::AirfieldInfo,
    pub western: bool,
    pub nato: bool,
    pub planes: Vec<AirStartPlane>,
    /// False when the user loaded a file that is not in the database folder.
    pub from_folder: bool,
    /// The side the user chose for this field (true = NATO) with Friendly
    /// plane coalition or the field-spawn coalition. It decides the list
    /// the field is under, whatever its file's country.
    pub side_override: Option<bool>,
    /// AI scramble written into this field (`crate::scramble`).
    pub scramble: ScrambleConfig,
}

fn same_imported_field(slot: &AirbaseSlot, imported: &provisions::AirfieldIdentity) -> bool {
    let id = provisions::airfield_identity(&slot.root, &slot.path);
    if id.key != imported.key {
        return false;
    }
    match (id.country, imported.country) {
        (Some(left), Some(right)) => left == right,
        _ => true,
    }
}

fn slot_from_imported(imported: &crate::airstart::ImportedField) -> AirbaseSlot {
    let id = provisions::airfield_identity(&imported.group, Path::new("field.Group"));
    let country = id
        .country
        .map(|code| format!("_{code}"))
        .unwrap_or_default();
    let path = PathBuf::from(format!(
        "{}{country}.Group",
        crate::airstart::file_stem(&id.key)
    ));
    let nato = guess_nato(&imported.group, &path);
    let info = inspect_airfield(&imported.group);
    AirbaseSlot {
        path,
        root: imported.group.clone(),
        info,
        western: nato,
        nato,
        planes: imported.planes.clone(),
        from_folder: false,
        side_override: None,
        scramble: read_scramble(&imported.group)
            .unwrap_or_else(|| field_scramble_default(&imported.group)),
    }
}

/// Scramble off, with the fighters of the field's own side.
fn field_scramble_default(root: &Il2Entity) -> ScrambleConfig {
    ScrambleConfig::new(field_is_nato(root))
}

/// Side of the field's `Airfield` Country (the side its scramble flies for).
pub(super) fn field_is_nato(root: &Il2Entity) -> bool {
    let mut country = None;
    root.for_each(&mut |e| {
        if country.is_none() && e.block_type == "Airfield" {
            country = e.property("Country").and_then(|v| v.parse::<i32>().ok());
        }
    });
    country.and_then(country_is_nato).unwrap_or(true)
}

impl AirbaseSlot {
    fn scanned(path: PathBuf, root: Il2Entity) -> Self {
        let nato = guess_nato(&root, &path);
        let info = inspect_airfield(&root);
        Self {
            path,
            info,
            western: nato,
            nato,
            planes: Vec::new(),
            from_folder: true,
            side_override: None,
            scramble: read_scramble(&root).unwrap_or_else(|| field_scramble_default(&root)),
            root,
        }
    }
}

impl super::GroupGeneratorApp {
    // ── Airfield (README §5.5) ─────────────────────────────────────────────

    /// Airfields has two sub-modes. Airfields: the fields in this area and
    /// the air starts on the left, the selected field's spawn aircraft in
    /// the middle. Harvester: harvest tools, the database ready to use, and
    /// what Export changes in the selected file.
    pub(super) fn airfield_page(&mut self, ctx: &egui::Context) {
        self.remember_airbase_edits();
        self.sync_airbases();
        match self.airfield_view {
            AirfieldView::Fields => {
                side_panel(ctx, "airfield_left", true, 330.0, |ui| {
                    self.airfield_fields_list(ui)
                });
                center_panel(ctx, "airfield_center", |ui| self.airfield_fields_center(ui));
            }
            AirfieldView::Scramble => self.airfield_scramble_page(ctx),
            AirfieldView::Harvester => {
                side_panel(ctx, "harvest_left", true, 300.0, |ui| {
                    self.harvester_tools_panel(ui)
                });
                side_panel(ctx, "harvest_right", false, 320.0, |ui| {
                    self.harvester_selected_panel(ui)
                });
                center_panel(ctx, "harvest_center", |ui| self.harvester_database_panel(ui));
            }
        }
    }

    fn harvester_tools_panel(&mut self, ui: &mut egui::Ui) {
        shell::section_title(ui, "Get the file", Some("one airfield"));
        numbered_step(
            ui,
            1,
            "In game, open a Freeflight mission and take off from the airfield.",
        );
        numbered_step(
            ui,
            2,
            "Open /missions/_gen.mission in the mission editor. Select the field, then File › Save Selection to File.",
        );
        numbered_step(ui, 3, "Load that file with Load airfield… (Ctrl O).");
        if shell::link(ui, "Help ›").clicked() {
            self.open_help(HelpTopic::Airfield);
        }
        ui.add_space(6.0);
        ui.separator();
        self.harvest_section(ui);
    }

    /// Airfields sub-mode, middle: the selected field, its checkzone side,
    /// and its spawn aircraft (or the selected air start).
    fn airfield_fields_center(&mut self, ui: &mut egui::Ui) {
        if self.airfield_recenter {
            ui.scroll_to_cursor(Some(Align::TOP));
            self.airfield_recenter = false;
        }
        if !(self.air_start_focus && self.air_start_open()) {
            match self.airfield_info.clone() {
                Some(info) => {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&info.name)
                                .font(FontId::new(20.0, theme::heading_family())),
                        );
                        if let Some((x, z)) = info.origin_xz {
                            ui.label(
                                RichText::new(format!("{}, {}", group_digits(x), group_digits(z)))
                                    .monospace()
                                    .color(c::NEUTRAL_700),
                            );
                        }
                    });
                    self.airfield_side_line(ui);
                    ui.horizontal(|ui| {
                        ui.label("Friendly checkzones");
                        shell::segmented(
                            ui,
                            &mut self.airfield_western,
                            &[(true, "NATO [2]"), (false, "DPRK [1]")],
                        );
                    })
                    .response
                    .on_hover_text("The side the field's checkzones watch for when Export Clean Airfield cleans it. Changing it also lists the field under that side (a manual override).");
                    if let Some(i) = self
                        .airfield_path
                        .as_ref()
                        .and_then(|path| self.airbases.iter().position(|s| &s.path == path))
                    {
                        self.field_conversion_hint(ui, i);
                    }
                    ui.add_space(8.0);
                    ui.separator();
                }
                None => {
                    shell::hint(
                        ui,
                        "Pick an airbase or an air start on the left. Harvester adds more airfields.",
                        false,
                    );
                    ui.add_space(8.0);
                }
            }
        }
        self.field_editors(ui);
    }

    fn air_start_bank(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.separator();
        shell::section_title(ui, "Air starts", Some("fake fields"));
        shell::hint(
            ui,
            "A fake field and the aircraft that can launch from it.",
            false,
        );
        if ui
            .add_sized(
                [ui.available_width(), 28.0],
                egui::Button::new("Add air start"),
            )
            .clicked()
        {
            self.add_air_start();
        }
        ui.add_enabled_ui(!self.air_starts.is_empty(), |ui| {
            if ui
                .add_sized(
                    [ui.available_width(), 28.0],
                    egui::Button::new("Export one group…"),
                )
                .on_hover_text("One .Group file with every air start.")
                .clicked()
            {
                self.export_air_starts_one();
            }
            if ui
                .add_sized(
                    [ui.available_width(), 28.0],
                    egui::Button::new("Export each…"),
                )
                .on_hover_text("One .Group file per air start.")
                .clicked()
            {
                self.export_air_starts_each();
            }
        });
    }

    /// What Generate File strips from the selected airfield, what it relinks
    /// and what it keeps.
    fn export_changes(&mut self, ui: &mut egui::Ui, info: &crate::airfield::AirfieldInfo) {
        shell::section_title(ui, "What Generate will change", None);
        shell::hint(
            ui,
            "Strips the player and SP logic, then retargets the checkzones that were linked to the player.",
            false,
        );
        ui.add_space(6.0);
        let side = if self.airfield_western {
            "NATO [2]"
        } else {
            "DPRK [1]"
        };
        shell::blueprint(ui, c::DIVIDER, |ui| {
            shell::section_title(ui, "Removed", None);
            if info.player_planes.is_empty() {
                shell::warning(
                    ui,
                    "No player aircraft found; this file may already be cleaned.",
                );
            } else {
                for p in &info.player_planes {
                    fact_row(
                        ui,
                        &format!("Player · {}", p.name),
                        &country_name(p.country),
                    );
                }
            }
            if info.has_autoremove {
                fact_row(ui, "AutoRemove subgroup", "");
            }
            fact_row(
                ui,
                "Player / SP graph objects",
                &info.strip_count.to_string(),
            );
        });
        ui.add_space(6.0);
        shell::blueprint(ui, c::ACCENT, |ui| {
            let n = info.unlink_zones.len();
            let note = format!("{n} checkzone{}", if n == 1 { "" } else { "s" });
            shell::section_title(ui, &format!("Relinked to {side}"), Some(&note));
            if info.unlink_zones.is_empty() {
                ui.label("No checkzones are linked to the player.");
            }
            for name in &info.unlink_zones {
                fact_row(ui, name, "");
            }
        });
        ui.add_space(6.0);
        shell::blueprint(ui, c::DIVIDER, |ui| {
            shell::section_title(ui, "Kept", None);
            for (n, label) in [
                (info.vehicle_count, "vehicles / ships"),
                (info.ai_plane_count, "AI aircraft"),
                (info.block_count, "blocks"),
                (info.checkzone_count, "checkzones"),
            ] {
                fact_row(ui, label, &n.to_string());
            }
        });
        ui.add_space(6.0);
        shell::warning(
            ui,
            "Still required after export: add planes to fly (Airfields › Field spawn) and set the starting location.",
        );
    }

    /// Harvester, middle: every airfield in the database folder, ready to
    /// use, with the database buttons, the Korea fields still to harvest and
    /// the harvest log.
    fn harvester_database_panel(&mut self, ui: &mut egui::Ui) {
        let shipped = crate::bundled_airfields::shipped_groups();
        let ready = provisions::harvested_airfield_paths(Path::new(self.harvest_db_dir.trim())).len();
        shell::section_title(ui, "Airfields ready to use", Some(&ready.to_string()));
        ui.label(
            RichText::new(format!("Database: {}", self.harvest_db_dir.trim()))
                .small()
                .color(c::NEUTRAL_700),
        );
        if shipped > 0 {
            ui.label(
                RichText::new(format!(
                    "{shipped} harvested airfields ship with the utility. Restore preloaded copies any that are missing into this folder."
                ))
                .small()
                .color(c::NEUTRAL_700),
            );
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Refresh airbases")
                .on_hover_text("Read the database folder again.")
                .clicked()
            {
                self.airbase_scan_dir.clear();
                self.provisions_loaded_for.clear();
            }
            if ui
                .button("Restore preloaded")
                .on_hover_text("Put removed airbases back on the list, and copy the airfields that ship with the utility into the database folder where they are missing.")
                .clicked()
            {
                self.restore_preloaded_airbases();
            }
            if ui
                .button("Add airbase…")
                .on_hover_text("Load one airbase group onto the list.")
                .clicked()
            {
                self.add_airbase_file();
            }
        });
        ui.add_space(6.0);
        // Every airfield file in the folder, also the ones the Airbases list
        // leaves out (the other side's copy, outside the area, removed).
        let mut files = provisions::harvested_airfield_paths(Path::new(self.harvest_db_dir.trim()));
        for slot in &self.airbases {
            if !files.contains(&slot.path) {
                files.push(slot.path.clone());
            }
        }
        files.sort_by_key(|p| {
            p.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
        });
        let mut pick = None;
        let mut remove = None;
        egui::Grid::new("harvest_db_list")
            .num_columns(3)
            .striped(true)
            .spacing([12.0, 2.0])
            .show(ui, |ui| {
                for path in &files {
                    let listed = self.airbases.iter().position(|slot| &slot.path == path);
                    let stem = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("airfield")
                        .to_string();
                    let label = listed.map_or(stem, |i| airbase_label(&self.airbases[i]));
                    let selected = listed.is_some()
                        && !self.air_start_focus
                        && self.airfield_path.as_ref() == Some(path);
                    let clicked = ui
                        .add_enabled_ui(listed.is_some(), |ui| {
                            ui.add_sized(
                                [240.0, 28.0],
                                egui::Button::selectable(selected, label.as_str()).truncate(),
                            )
                        })
                        .inner
                        .on_hover_text(path.display().to_string())
                        .on_disabled_hover_text(
                            "Not on the Airbases list: the other coalition's copy, or removed. Restore preloaded puts removed ones back.",
                        )
                        .clicked();
                    if clicked {
                        pick = listed;
                    }
                    let state = match listed {
                        Some(i) if airbase_needs_data(&self.airbases[i].root) => {
                            RichText::new("Data required").color(c::WARN_TEXT)
                        }
                        Some(i) if self.airbase_in_play(&self.airbases[i]) => {
                            RichText::new("In this area").color(c::ACCENT_700)
                        }
                        Some(_) => RichText::new("Outside the area").color(c::NEUTRAL_700),
                        None if self.airbase_hidden.contains(path) => {
                            RichText::new("Removed").color(c::NEUTRAL_700)
                        }
                        None => RichText::new("Other side's copy").color(c::NEUTRAL_700),
                    };
                    ui.label(state);
                    match listed {
                        Some(i) => {
                            if shell::link(ui, "Remove")
                                .on_hover_text("Take it off the list. The file stays in the folder.")
                                .clicked()
                            {
                                remove = Some(i);
                            }
                        }
                        None => {
                            ui.label("");
                        }
                    }
                    ui.end_row();
                }
            });
        if files.is_empty() {
            shell::hint(
                ui,
                "No airfields yet. Harvest them on the left, or Restore preloaded to copy the shipped set.",
                false,
            );
        }
        if let Some(i) = remove {
            self.remove_listed_airbase(i);
        } else if let Some(i) = pick {
            self.show_airbase(i);
        }
        self.korea_fields_panel(ui);
        self.harvest_log_panel(ui);
    }

    fn field_editors(&mut self, ui: &mut egui::Ui) {
        if self.air_start_focus && self.air_start_open() {
            self.air_start_editor(ui);
            return;
        }
        // The selected airbase keeps its own aircraft. The left-hand Field spawn
        // block is gone; this list is how those planes are set.
        self.field_spawn_panel(ui);
    }

    fn air_start_open(&self) -> bool {
        self.air_start_placed
            .is_some_and(|i| i < self.placed_air_starts.len())
            || self.air_start_edit < self.air_starts.len()
    }

    fn field_spawn_panel(&mut self, ui: &mut egui::Ui) {
        shell::section_title(
            ui,
            "Field spawn",
            Some(&format!("{}", self.field_planes.len())),
        );
        shell::hint(
            ui,
            "Add planes to the selected airbase. Copy aircraft or Copy all, then Paste onto another airfield. A base map writes these planes onto that airfield.",
            false,
        );
        ui.horizontal(|ui| {
            ui.label("New aircraft side");
            shell::segmented(
                ui,
                &mut self.field_spawn_nato,
                &[(true, "NATO"), (false, "DPRK")],
            );
        })
        .response
        .on_hover_text("The side new aircraft on this field fly for. Changing it also lists the field under that side (a manual override).");
        ui.add_space(4.0);
        let mut add_plane = false;
        let mut remove_plane: Option<usize> = None;
        let mut copy_plane: Option<usize> = None;
        let mut copy_all = false;
        let mut paste = false;
        let mut player_on: Option<usize> = None;
        ui.add_enabled_ui(!self.field_planes.is_empty(), |ui| {
            if ui
                .add_sized([ui.available_width(), 28.0], egui::Button::new("Copy all"))
                .clicked()
            {
                copy_all = true;
            }
        });
        ui.add_enabled_ui(!self.plane_clip.is_empty(), |ui| {
            if ui
                .add_sized([ui.available_width(), 28.0], egui::Button::new("Paste"))
                .on_hover_text("Add the copied aircraft to this airfield.")
                .clicked()
            {
                paste = true;
            }
        });
        if ui
            .add_sized(
                [ui.available_width(), 28.0],
                egui::Button::new("Add aircraft"),
            )
            .clicked()
        {
            add_plane = true;
        }
        for pi in 0..self.field_planes.len() {
            let summary = plane_summary(&self.field_planes[pi], true);
            let mut remove = false;
            let mut copy = false;
            egui::CollapsingHeader::new(summary)
                .id_salt(("field_spawn_plane", pi))
                .default_open(false)
                .show(ui, |ui| {
                    if plane_card(ui, &mut self.field_planes[pi], &format!("field_{pi}"), true) {
                        player_on = Some(pi);
                    }
                    if ui
                        .add_sized(
                            [ui.available_width(), 28.0],
                            egui::Button::new("Copy aircraft"),
                        )
                        .clicked()
                    {
                        copy = true;
                    }
                    if ui
                        .add_sized(
                            [ui.available_width(), 28.0],
                            egui::Button::new("Remove aircraft"),
                        )
                        .clicked()
                    {
                        remove = true;
                    }
                });
            if copy {
                copy_plane = Some(pi);
            }
            if remove {
                remove_plane = Some(pi);
            }
        }
        if let Some(pi) = copy_plane {
            self.copy_planes(vec![self.field_planes[pi].clone()]);
        } else if copy_all {
            self.copy_planes(self.field_planes.clone());
        }
        if let Some(pi) = player_on {
            self.claim_single_player(PlayerStart::Airbase(pi));
        }
        if let Some(pi) = remove_plane {
            self.field_planes.remove(pi);
        }
        if add_plane {
            self.field_planes
                .push(new_field_plane(self.field_spawn_nato));
        }
        if paste {
            let clip = self.plane_clip.clone();
            let n = clip.len();
            self.field_planes.extend(clip);
            self.status = Status::Info(format!("Pasted {n} aircraft."));
        }
    }

    fn copy_planes(&mut self, planes: Vec<AirStartPlane>) {
        if planes.is_empty() {
            self.status = Status::Error("There are no aircraft to copy.".into());
            return;
        }
        let n = planes.len();
        self.plane_clip = planes;
        self.status = Status::Info(format!(
            "Copied {n} aircraft. Paste them onto another airfield."
        ));
    }

    /// One single player start in the mission: the aircraft just ticked keeps
    /// it and every other airbase and air start loses it. A placed air start
    /// and its bank entry (same name and side) are one start, so the copy
    /// carrying the same aircraft is ticked too.
    fn claim_single_player(&mut self, keep: PlayerStart) {
        let clear_all = |planes: &mut [AirStartPlane]| {
            for plane in planes {
                plane.single_player = false;
            }
        };
        let keep_only = |planes: &mut [AirStartPlane], pi: usize| {
            for (i, plane) in planes.iter_mut().enumerate() {
                plane.single_player = i == pi;
            }
        };
        let mut others: Vec<String> = Vec::new();
        let current = self.airfield_path.clone();
        let edited = match keep {
            PlayerStart::AirStart(pi) => self
                .edited_air_start()
                .and_then(|f| f.planes.get(pi).map(|p| (f.name.clone(), f.nato, p.type_id.clone()))),
            PlayerStart::Airbase(_) => None,
        };
        let same_start = |field: &airstart::AirStartField| {
            edited
                .as_ref()
                .is_some_and(|(name, nato, _)| &field.name == name && field.nato == *nato)
        };
        for slot in &mut self.airbases {
            let mine = matches!(keep, PlayerStart::Airbase(_)) && current.as_ref() == Some(&slot.path);
            if !mine && slot.planes.iter().any(|p| p.single_player) {
                others.push(slot.info.name.clone());
            }
            clear_all(&mut slot.planes);
        }
        let placed_edit = self
            .air_start_placed
            .filter(|i| *i < self.placed_air_starts.len());
        let bank_edit = self.air_start_edit;
        let fields = self
            .placed_air_starts
            .iter_mut()
            .enumerate()
            .map(|(i, p)| (placed_edit == Some(i), &mut p.field))
            .chain(
                self.air_starts
                    .iter_mut()
                    .enumerate()
                    .map(|(i, f)| (placed_edit.is_none() && i == bank_edit, f)),
            );
        for (is_edited, field) in fields {
            let had = field.planes.iter().any(|p| p.single_player);
            match keep {
                PlayerStart::AirStart(pi) if is_edited => keep_only(&mut field.planes, pi),
                PlayerStart::AirStart(_) if same_start(field) => {
                    let type_id = edited.as_ref().map(|e| e.2.as_str()).unwrap_or("");
                    let at = field.planes.iter().position(|p| p.type_id == type_id);
                    clear_all(&mut field.planes);
                    if let Some(i) = at {
                        field.planes[i].single_player = true;
                    }
                }
                _ => {
                    if had && !others.contains(&field.name) {
                        others.push(field.name.clone());
                    }
                    clear_all(&mut field.planes);
                }
            }
        }
        let (label, place) = match keep {
            PlayerStart::Airbase(pi) => {
                keep_only(&mut self.field_planes, pi);
                let name = self
                    .airbases
                    .iter()
                    .find(|s| current.as_ref() == Some(&s.path))
                    .map(|s| s.info.name.clone())
                    .unwrap_or_else(|| "this airbase".into());
                let label = self
                    .field_planes
                    .get(pi)
                    .map(|p| airstart::aircraft_label(&p.type_id))
                    .unwrap_or_default();
                self.remember_airbase_edits();
                (label, name)
            }
            PlayerStart::AirStart(_) => {
                clear_all(&mut self.field_planes);
                self.remember_airbase_edits();
                let (name, _, type_id) = edited.clone().unwrap_or_default();
                (airstart::aircraft_label(&type_id), name)
            }
        };
        let mut text = format!("Single player start: {label} at {place}.");
        if !others.is_empty() {
            text.push_str(&format!(" Removed from {}.", others.join(", ")));
        }
        self.status = Status::Info(text);
    }

    fn add_air_start(&mut self) {
        let n = self.air_starts.len() + 1;
        self.air_starts
            .push(airstart::default_field(format!("Air start {n}"), true));
        self.air_start_edit = self.air_starts.len() - 1;
        self.air_start_placed = None;
        self.air_start_focus = true;
    }

    fn export_air_starts_one(&mut self) {
        if self.air_starts.is_empty() {
            self.status = Status::Error("Add an air start first.".into());
            return;
        }
        let placed = airstart::parked(&self.air_starts);
        let group = airstart::combined_group(&placed, &vec![0.0; placed.len()]);
        let Some(save_path) = dialog::FileDialog::new()
            .add_filter("IL-2 Group", &["Group"])
            .set_file_name("Air starts.Group")
            .save_file()
        else {
            return;
        };
        self.status = save_with_sidecars(
            &save_path,
            &serialize_group(&group),
            &[],
            "Wrote the air start group",
        );
    }

    fn export_air_starts_each(&mut self) {
        if self.air_starts.is_empty() {
            self.status = Status::Error("Add an air start first.".into());
            return;
        }
        let Some(dir) = dialog::FileDialog::new().pick_folder() else {
            return;
        };
        let mut written = 0usize;
        for (i, field) in self.air_starts.iter().enumerate() {
            let mut stem = airstart::file_stem(&field.name);
            let mut path = dir.join(format!("{stem}.Group"));
            let mut n = 2u32;
            while path.exists() {
                stem = format!("{}_{n}", airstart::file_stem(&field.name));
                path = dir.join(format!("{stem}.Group"));
                n += 1;
            }
            let group = airstart::field_group(field, 40_000.0 + i as f64 * 2_000.0, 40_000.0, 0.0);
            if let Err(err) = std::fs::write(&path, serialize_group(&group)) {
                self.status = Status::Error(format!("Could not write {}: {err}", path.display()));
                return;
            }
            written += 1;
        }
        self.status = Status::Info(format!(
            "Wrote {written} air start group(s) to {}.",
            dir.display()
        ));
    }

    fn air_start_editor(&mut self, ui: &mut egui::Ui) {
        let placed = self
            .air_start_placed
            .filter(|i| *i < self.placed_air_starts.len());
        let count = self.placed_air_starts.len().max(self.air_starts.len());
        shell::section_title(ui, "Air starts", Some(&count.to_string()));
        shell::hint(
            ui,
            "Each air start keeps its own aircraft. Copy aircraft or Copy all, then Paste onto another airfield.",
            false,
        );
        if placed.is_none() && self.air_starts.is_empty() {
            shell::hint(ui, "Add an air start on the right.", false);
            return;
        }
        if placed.is_none() && self.air_start_edit >= self.air_starts.len() {
            self.air_start_edit = self.air_starts.len() - 1;
        }
        let salt = match placed {
            Some(i) => format!("placed_{i}"),
            None => format!("bank_{}", self.air_start_edit),
        };
        let can_paste = !self.plane_clip.is_empty();
        let edit = if let Some(i) = placed {
            air_start_form(ui, &mut self.placed_air_starts[i].field, &salt, can_paste)
        } else {
            let i = self.air_start_edit;
            air_start_form(ui, &mut self.air_starts[i], &salt, can_paste)
        };
        let copied = if let Some(pi) = edit.copy_plane {
            self.edited_air_start()
                .and_then(|field| field.planes.get(pi).cloned())
                .map(|plane| vec![plane])
        } else if edit.copy_all {
            self.edited_air_start().map(|field| field.planes.clone())
        } else {
            None
        };
        if let Some(planes) = copied {
            self.copy_planes(planes);
        }
        if let Some(pi) = edit.player_on {
            self.claim_single_player(PlayerStart::AirStart(pi));
        }
        if let Some(pi) = edit.remove_plane {
            self.edited_air_start()
                .expect("air start")
                .planes
                .remove(pi);
        }
        if edit.add_plane {
            let nato = self.edited_air_start().expect("air start").nato;
            let id = if nato { "f51d" } else { "mig15bis" };
            self.edited_air_start()
                .expect("air start")
                .planes
                .push(airstart::default_plane(id));
        }
        if edit.paste {
            let clip = self.plane_clip.clone();
            let n = clip.len();
            if let Some(field) = self.edited_air_start() {
                field.planes.extend(clip);
            }
            self.status = Status::Info(format!("Pasted {n} aircraft."));
        }
        if edit.remove_field {
            self.remove_edited_air_start();
        }
    }

    fn edited_air_start(&mut self) -> Option<&mut airstart::AirStartField> {
        if let Some(i) = self.air_start_placed
            && i < self.placed_air_starts.len()
        {
            return Some(&mut self.placed_air_starts[i].field);
        }
        self.air_starts.get_mut(self.air_start_edit)
    }

    fn remove_edited_air_start(&mut self) {
        if let Some(i) = self.air_start_placed {
            if i < self.placed_air_starts.len() {
                self.placed_air_starts.remove(i);
                let fix = |slot: &mut Option<usize>| {
                    if let Some(n) = *slot {
                        if n == i {
                            *slot = None;
                        } else if n > i {
                            *slot = Some(n - 1);
                        }
                    }
                };
                fix(&mut self.air_start_drag);
                fix(&mut self.air_start_heading_drag);
                self.air_start_placed = None;
                if !self.placed_air_starts.is_empty() {
                    self.air_start_placed = Some(i.min(self.placed_air_starts.len() - 1));
                } else if self.air_starts.is_empty() {
                    self.air_start_focus = false;
                }
            }
            return;
        }
        let edit = self.air_start_edit;
        if edit >= self.air_starts.len() {
            return;
        }
        self.air_starts.remove(edit);
        if self.air_start_edit >= self.air_starts.len() && !self.air_starts.is_empty() {
            self.air_start_edit = self.air_starts.len() - 1;
        }
        if self
            .air_start_place
            .is_some_and(|i| i == edit || i >= self.air_starts.len())
        {
            self.air_start_place = None;
            if self.map_drawing_mode == MapDrawingMode::PlaceAirStart {
                self.map_drawing_mode = MapDrawingMode::None;
            }
        }
        if self.air_starts.is_empty() {
            self.air_start_focus = false;
        }
    }

    /// The front that decides which coalition owns a field: the line the
    /// Map shows (a drawn front, or the dated front for the strip date, or
    /// the locked or cleared line). With no line at all, the 38th parallel.
    pub(super) fn front_for_sides(&self) -> Vec<(f64, f64)> {
        let line = self.front_line_xz();
        let raw = if line.len() >= 2 {
            line
        } else {
            crate::geo::parallel_38_xz()
        };
        crate::frontlines::densify(&raw, 4_000.0)
    }

    /// Salients ride the Map's front line. They do not ride the 38th.
    pub(super) fn salients_for_sides(&self) -> &[Vec<(f64, f64)>] {
        if self.front_line_xz().len() >= 2 {
            self.salients.as_slice()
        } else {
            &[]
        }
    }

    pub(super) fn airbase_dup_dialog(&mut self, ctx: &egui::Context) {
        let Some(dup) = self.next_airbase_duplicate() else {
            return;
        };
        let mut remove = None;
        let mut keep = false;
        let keep_label = if dup.copies.len() > 2 {
            "Keep all"
        } else {
            "Keep both"
        };
        egui::Window::new("Airbase loaded twice")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(format!(
                    "{} is loaded more than once. Remove one copy, or keep them.",
                    dup.title
                ));
                ui.add_space(8.0);
                for (i, copy) in dup.copies.iter().enumerate() {
                    if ui
                        .add_sized(
                            [ui.available_width(), 28.0],
                            egui::Button::new(format!("Remove {}", copy.label)),
                        )
                        .clicked()
                    {
                        remove = Some(i);
                    }
                }
                if ui
                    .add_sized([ui.available_width(), 28.0], egui::Button::new(keep_label))
                    .clicked()
                {
                    keep = true;
                }
            });
        if keep {
            self.airbase_dup_kept.push(dup.key);
        } else if let Some(i) = remove {
            self.hide_air_copy(&dup.copies[i]);
        }
    }

    fn next_airbase_duplicate(&self) -> Option<AirDup> {
        let area = self.front_aabb;
        let mut buckets: Vec<(String, Vec<AirCopy>)> = Vec::new();
        let mut push = |key: String, copy: AirCopy| {
            if self.airbase_dup_kept.iter().any(|kept| kept == &key) {
                return;
            }
            if let Some((_, copies)) = buckets.iter_mut().find(|(name, _)| name == &key) {
                copies.push(copy);
            } else {
                buckets.push((key, vec![copy]));
            }
        };
        let front = self.front_for_sides();
        let salients = self.salients_for_sides();
        for slot in &self.airbases {
            if !self.airbase_in_play(slot) {
                continue;
            }
            let id = provisions::airfield_identity(&slot.root, &slot.path);
            let base = korea_fields::k_code(&id.key).unwrap_or(id.key);
            let at = airbase_point(&slot.root);
            let in_zone = at.is_some_and(|(x, z)| in_salient_zone(&front, salients, x, z));
            let key = coalition_bucket(base, in_zone, id.country.and_then(country_is_nato));
            let country = id.country.unwrap_or(0);
            push(
                key,
                AirCopy {
                    label: format!("{} · {}", country_name(country), airbase_label(slot)),
                    path: Some(slot.path.clone()),
                    catalog_file: None,
                },
            );
        }
        for record in &self.airbase_index {
            if !area.contains(record.x, record.z) {
                continue;
            }
            if self.catalog_hidden.iter().any(|file| file == &record.file)
                || self
                    .airbase_hidden
                    .iter()
                    .any(|path| same_airbase_file(path, &record.file))
                || self
                    .airbases
                    .iter()
                    .any(|slot| same_airbase_file(&slot.path, &record.file))
            {
                continue;
            }
            if let Some(nato) = country_is_nato(record.country) {
                let on_dprk = on_dprk_side(&front, salients, record.x, record.z);
                let in_zone = in_salient_zone(&front, salients, record.x, record.z);
                if !in_zone && nato == on_dprk {
                    continue;
                }
            }
            let base = korea_fields::k_code(&record.name).unwrap_or_else(|| record.name.clone());
            let key = coalition_bucket(
                base,
                in_salient_zone(&front, salients, record.x, record.z),
                country_is_nato(record.country),
            );
            push(
                key,
                AirCopy {
                    label: format!("{} · {}", country_name(record.country), record.name),
                    path: None,
                    catalog_file: Some(record.file.clone()),
                },
            );
        }
        let (key, copies) = buckets.into_iter().find(|(_, copies)| copies.len() >= 2)?;
        let title = key
            .split('|')
            .next()
            .unwrap_or(&key)
            .to_ascii_uppercase();
        Some(AirDup { key, title, copies })
    }

    fn hide_air_copy(&mut self, copy: &AirCopy) {
        if let Some(path) = &copy.path {
            if !self.airbase_hidden.iter().any(|hidden| hidden == path) {
                self.airbase_hidden.push(path.clone());
            }
            self.airbases.retain(|slot| &slot.path != path);
            self.map_refs.retain(|group| &group.path != path);
            if self.airfield_path.as_ref() == Some(path) {
                self.airfield_path = None;
                self.airfield_root = None;
                self.airfield_info = None;
            }
        }
        if let Some(file) = &copy.catalog_file
            && !self.catalog_hidden.iter().any(|hidden| hidden == file)
        {
            self.catalog_hidden.push(file.clone());
        }
        self.airbase_scan_dir.clear();
        self.provisions_loaded_for.clear();
    }

    /// Harvested airfields for the list and the base map. A copy the user
    /// removed stays out. A file whose country is on the wrong side of the
    /// front stays out too, even when it is the only harvest for that field.
    pub(super) fn airfields_for_map(
        &self,
        groups: Vec<MapRefGroup>,
    ) -> provisions::AirfieldPlacement {
        let visible = groups
            .into_iter()
            .filter(|group| {
                !self
                    .airbase_hidden
                    .iter()
                    .any(|hidden| hidden == &group.path)
                    && !self
                        .catalog_hidden
                        .iter()
                        .any(|file| same_airbase_file(&group.path, file))
            })
            .collect();
        self.place_harvested_airfields(visible)
    }

    fn show_air_start(&mut self, row: &StartRow) {
        self.air_start_focus = true;
        match row.kind {
            StartKind::Bank(i) => {
                self.air_start_placed = None;
                self.air_start_edit = i;
            }
            StartKind::Placed(i) => {
                self.air_start_placed = Some(i);
            }
        }
    }

    fn airbase_side_block(
        &mut self,
        ui: &mut egui::Ui,
        title: &str,
        slots: &[usize],
        gaps: &[AreaGap],
        starts: &[StartRow],
        mark_data: bool,
        pick: &mut Option<usize>,
        remove: &mut Option<usize>,
        start_pick: &mut Option<usize>,
    ) {
        let count = slots.len() + gaps.len() + starts.len();
        if count == 0 {
            return;
        }
        shell::section_title(ui, title, Some(&count.to_string()));
        for &i in slots {
            let slot = &self.airbases[i];
            let selected = !self.air_start_focus && self.airfield_path.as_ref() == Some(&slot.path);
            let (clicked, removed) = airbase_remove_row(
                ui,
                &airbase_label(slot),
                selected,
                mark_data && airbase_needs_data(&slot.root),
            );
            if clicked {
                *pick = Some(i);
            }
            if removed {
                *remove = Some(i);
            }
        }
        for gap in gaps {
            ui.add_sized(
                [ui.available_width(), 28.0],
                egui::Label::new(RichText::new(&gap.name).color(c::TEXT)).truncate(),
            );
            ui.label(RichText::new("Data required").color(c::WARN_TEXT));
        }
        for row in starts {
            let selected = self.air_start_focus && self.start_row_selected(row);
            if airbase_button(ui, &row.label, selected, false) {
                *start_pick = Some(row.source);
            }
        }
    }

    fn start_row_selected(&self, row: &StartRow) -> bool {
        match row.kind {
            StartKind::Bank(i) => self.air_start_placed.is_none() && i == self.air_start_edit,
            StartKind::Placed(i) => self.air_start_placed == Some(i),
        }
    }

    fn start_rows(&self) -> Vec<StartRow> {
        let mut represented = vec![false; self.air_starts.len()];
        let mut rows = Vec::new();
        for (i, placed) in self.placed_air_starts.iter().enumerate() {
            if let Some(bank) = self
                .air_starts
                .iter()
                .position(|field| field.name == placed.field.name)
            {
                represented[bank] = true;
            }
            rows.push(StartRow {
                source: rows.len(),
                kind: StartKind::Placed(i),
                nato: placed.field.nato,
                label: format!(
                    "{} · {:.0}°",
                    placed.field.name,
                    placed.field.heading_deg.rem_euclid(360.0)
                ),
            });
        }
        for (i, field) in self.air_starts.iter().enumerate() {
            if represented[i] {
                continue;
            }
            rows.push(StartRow {
                source: rows.len(),
                kind: StartKind::Bank(i),
                nato: field.nato,
                label: format!("{} · {}", field.name, field.side_label()),
            });
        }
        let mut seen = Vec::new();
        for row in &mut rows {
            let n = seen
                .iter()
                .filter(|label: &&String| *label == &row.label)
                .count();
            seen.push(row.label.clone());
            if n > 0 {
                row.label = format!("{} ({})", row.label, n + 1);
            }
        }
        rows
    }

    /// Airfields sub-mode, left: the fields in this area by side, then the
    /// air starts.
    fn airfield_fields_list(&mut self, ui: &mut egui::Ui) {
        let area = self.front_aabb;
        let starts = self.start_rows();
        let listed = self
            .airbases
            .iter()
            .filter(|slot| self.airbase_in_play(slot))
            .count();
        let count = listed + starts.len();
        shell::section_title(ui, "Airbases", Some(&count.to_string()));
        shell::hint(
            ui,
            "Fields in the map area. DPRK is north of the front and NATO south; a field in a salient can be either. Data required: no runway group yet — see Harvester.",
            false,
        );
        if self.front_aabb == WorldAabb::full_map() {
            shell::hint(
                ui,
                "The map area is the whole Korea map. Draw a box on the Map tab to crop it.",
                false,
            );
        }
        let front = self.front_for_sides();
        let salients = self.salients_for_sides();
        let mut inside = Vec::new();
        for (i, slot) in self.airbases.iter().enumerate() {
            if self.airbase_in_play(slot) {
                inside.push(i);
            }
        }
        let mut gaps =
            uncovered_in_area(&self.airbase_index, &self.airbases, area, &front, salients);
        gaps.retain(|gap| !self.catalog_hidden.iter().any(|file| file == &gap.file));
        if inside.is_empty() && gaps.is_empty() && starts.is_empty() {
            shell::hint(
                ui,
                "None in this area yet. Harvester lists every airfield ready to use.",
                false,
            );
        } else {
            let in_count = inside.len() + gaps.len() + starts.len();
            if in_count > 0 {
                shell::section_title(ui, "In the area", Some(&in_count.to_string()));
            }
            let mut dprk_slots = Vec::new();
            let mut nato_slots = Vec::new();
            for i in inside {
                if slot_listed_dprk(&self.airbases[i], &front, salients) {
                    dprk_slots.push(i);
                } else {
                    nato_slots.push(i);
                }
            }
            let mut dprk_gaps = Vec::new();
            let mut nato_gaps = Vec::new();
            for gap in gaps {
                if gap.dprk {
                    dprk_gaps.push(gap);
                } else {
                    nato_gaps.push(gap);
                }
            }
            let dprk_starts: Vec<_> = starts.iter().filter(|row| !row.nato).cloned().collect();
            let nato_starts: Vec<_> = starts.iter().filter(|row| row.nato).cloned().collect();
            let mut pick: Option<usize> = None;
            let mut remove: Option<usize> = None;
            let mut start_pick: Option<usize> = None;
            self.airbase_side_block(
                ui,
                "DPRK",
                &dprk_slots,
                &dprk_gaps,
                &dprk_starts,
                true,
                &mut pick,
                &mut remove,
                &mut start_pick,
            );
            self.airbase_side_block(
                ui,
                "NATO",
                &nato_slots,
                &nato_gaps,
                &nato_starts,
                true,
                &mut pick,
                &mut remove,
                &mut start_pick,
            );
            if let Some(i) = remove {
                self.remove_listed_airbase(i);
            } else if let Some(i) = start_pick {
                self.show_air_start(&starts[i]);
            } else if let Some(i) = pick {
                self.show_airbase(i);
            }
        }
        self.air_start_bank(ui);
    }

    /// Harvester, right: the selected file's facts and what Generate File
    /// will change in it.
    fn harvester_selected_panel(&mut self, ui: &mut egui::Ui) {
        shell::section_title(ui, "Selected airfield", None);
        let Some(info) = self.airfield_info.clone() else {
            shell::hint(
                ui,
                "Pick an airfield in the list, or load one with Load airfield… (Ctrl O).",
                false,
            );
            return;
        };
        egui::Grid::new("airfield_facts")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Name").color(c::NEUTRAL_700));
                ui.label(RichText::new(&info.name).font(FontId::new(13.0, theme::bold_family())));
                ui.end_row();
                ui.label(RichText::new("Layout").color(c::NEUTRAL_700));
                ui.label(if info.in_group {
                    "Inside a Group"
                } else {
                    "Blocks at the root"
                });
                ui.end_row();
                if let Some((x, z)) = info.origin_xz {
                    ui.label(RichText::new("Origin").color(c::NEUTRAL_700));
                    ui.label(
                        RichText::new(format!("{}, {}", group_digits(x), group_digits(z)))
                            .monospace(),
                    );
                    ui.end_row();
                }
            });
        ui.add_space(8.0);
        ui.separator();
        self.export_changes(ui, &info);
    }

    pub(super) fn load_airfield(&mut self) {
        let Some(path) = dialog::FileDialog::new()
            .add_filter(
                "IL-2 Group / mission",
                &["Group", "group", "Mission", "mission"],
            )
            .pick_file()
        else {
            return;
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(err) => {
                self.status = Status::Error(format!("Could not read file: {err}"));
                return;
            }
        };
        match parse_il2_document(&text) {
            Ok(root) => {
                let info = inspect_airfield(&root);
                let players = info.player_planes.len();
                let zones = info.unlink_zones.len();
                self.status = if players == 0 {
                    Status::Info(format!("Loaded {} — no player aircraft found.", info.name))
                } else {
                    Status::Info(format!(
                        "Loaded {}: {players} player aircraft, {zones} checkzones to unlink.",
                        info.name
                    ))
                };
                self.open_loaded_airfield(path, root, info);
            }
            Err(err) => {
                self.status = Status::Error(format!("Parse failed: {err}"));
            }
        }
    }

    /// Airfield tab, left panel: the automatic database harvest (watch the
    /// game's _gen.mission and file every start airfield).
    fn harvest_section(&mut self, ui: &mut egui::Ui) {
        shell::section_title(ui, "Harvest automatically", Some("many airfields"));
        shell::hint(
            ui,
            "Instead of the steps above: watch, then start a Freeflight from each airfield in turn. Each new _gen.mission is cut, cleaned for multiplayer and filed in the database.",
            false,
        );
        ui.add_space(4.0);
        let mut watching = self.harvest_watcher.is_some();
        if ui
            .checkbox(&mut watching, "Watch for new airfields")
            .on_hover_text("Polls the Missions folder for a rewritten _gen.mission, on any tab.")
            .changed()
        {
            if watching {
                self.start_harvest_watch();
            } else {
                self.harvest_watcher = None;
            }
        }
        if let Some(w) = &self.harvest_watcher {
            ui.label(
                RichText::new(format!("Watching {}", w.dir().display()))
                    .small()
                    .color(c::ACCENT_700),
            );
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Harvest current")
                .on_hover_text("Harvest the _gen.mission in the Missions folder now")
                .clicked()
            {
                self.harvest_current_gen();
            }
            if ui
                .button("Harvest a file…")
                .on_hover_text("Harvest any .Mission file")
                .clicked()
            {
                if let Some(path) = dialog::FileDialog::new()
                    .add_filter("IL-2 mission", &["Mission", "mission"])
                    .pick_file()
                {
                    self.run_harvest(&path);
                }
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("Missions folder: {}", self.harvest_missions_dir.trim()))
                .small()
                .color(c::NEUTRAL_700),
        );
        ui.label(
            RichText::new(format!("Airfields folder: {}", self.harvest_db_dir.trim()))
                .small()
                .color(c::NEUTRAL_700),
        );
        if shell::link(ui, "Folders, radius and AI planes are in Settings ›").clicked() {
            self.go_page(super::Page::Settings);
        }
    }

    /// Airfield tab, center: what the last harvests did (newest first).
    fn harvest_log_panel(&mut self, ui: &mut egui::Ui) {
        if self.harvest_log.is_empty() {
            return;
        }
        ui.add_space(12.0);
        shell::blueprint(ui, c::DIVIDER, |ui| {
            shell::section_title(ui, "Database harvest", Some("newest first"));
            for line in self.harvest_log.iter().take(12) {
                ui.add(egui::Label::new(RichText::new(line).monospace()).wrap());
            }
        });
    }

    fn harvest_dir(&self) -> PathBuf {
        PathBuf::from(self.harvest_missions_dir.trim())
    }

    fn start_harvest_watch(&mut self) {
        let dir = self.harvest_dir();
        if !dir.is_dir() {
            self.status = Status::Error(format!("Missions folder not found: {}", dir.display()));
            return;
        }
        self.harvest_watcher = Some(GenWatcher::new(dir));
        self.status = Status::Info(
            "Watching for _gen.mission. Start a Freeflight from the next airfield.".into(),
        );
    }

    fn harvest_current_gen(&mut self) {
        let dir = self.harvest_dir();
        let Some(path) = find_gen_file(&dir) else {
            self.status = Status::Error(format!("No _gen.mission in {}", dir.display()));
            return;
        };
        self.run_harvest(&path);
        if let Some(w) = &mut self.harvest_watcher {
            w.acknowledge_current();
        }
    }

    /// Poll the watcher each frame; restart it if the folder field changed.
    pub(super) fn poll_harvest(&mut self, ctx: &egui::Context) {
        let dir = self.harvest_dir();
        let Some(w) = &mut self.harvest_watcher else {
            return;
        };
        if w.dir() != dir.as_path() {
            *w = GenWatcher::new(dir);
        }
        if let Some(path) = w.poll(std::time::Instant::now()) {
            // The watcher runs on every tab; it reports on the Airfield tab's status.
            self.with_tab_status(AppMode::Airfield, |s| s.run_harvest(&path));
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }

    /// Runs `f` with `mode`'s status as `self.status`, so what it reports
    /// lands on that tab even when another tab is shown.
    fn with_tab_status(&mut self, mode: AppMode, f: impl FnOnce(&mut Self)) {
        if mode == self.work_mode() {
            f(self);
            return;
        }
        let slot = mode_slot(mode);
        let shown = std::mem::replace(&mut self.status, std::mem::take(&mut self.tab_status[slot]));
        f(self);
        self.tab_status[slot] = std::mem::replace(&mut self.status, shown);
    }

    fn run_harvest(&mut self, source: &Path) {
        let db = PathBuf::from(self.harvest_db_dir.trim());
        if let Err(err) = std::fs::create_dir_all(&db) {
            self.status = Status::Error(format!("Could not create {}: {err}", db.display()));
            return;
        }
        match harvest_file(source, &db, &self.harvest_cfg) {
            Ok(out) => {
                self.status = Status::Info(format!(
                    "Harvested {} airfield(s) into {}.",
                    out.airfields.len(),
                    db.display()
                ));
                for line in harvest_log_lines(&out).into_iter().rev() {
                    self.harvest_log.insert(0, line);
                }
            }
            Err(err) => {
                self.harvest_log.insert(0, format!("FAILED: {err}"));
                self.status = Status::Error(format!("Harvest failed: {err}"));
            }
        }
        self.harvest_log.truncate(50);
        self.airbase_scan_dir.clear();
        self.provisions_loaded_for.clear();
    }

    /// "Airfield side — NATO · determined by front" (or "· manual override"),
    /// with Use front assignment to clear an override.
    fn airfield_side_line(&mut self, ui: &mut egui::Ui) {
        let Some(path) = self.airfield_path.clone() else {
            return;
        };
        let front = self.front_for_sides();
        let salients = self.salients_for_sides().to_vec();
        let Some(i) = self.airbases.iter().position(|slot| slot.path == path) else {
            return;
        };
        // Edits on the page count before they reach the slot.
        let edited = self.airbases[i].nato != self.field_spawn_nato
            || self.airbases[i].western != self.airfield_western;
        let manual = self.airbases[i].side_override.is_some() || edited;
        let by_front = {
            let mut probe = self.airbases[i].clone();
            probe.side_override = None;
            !slot_listed_dprk(&probe, &front, &salients)
        };
        let shown = if edited {
            self.field_spawn_nato
        } else {
            self.airbases[i].side_override.unwrap_or(by_front)
        };
        let mut reset = false;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "Airfield side — {} · {}",
                    if shown { "NATO" } else { "DPRK" },
                    if manual { "manual override" } else { "determined by front" }
                ))
                .font(FontId::new(13.0, theme::bold_family())),
            );
            if manual {
                reset = ui
                    .button("Use front assignment")
                    .on_hover_text(format!(
                        "Clear the override. The front puts this field on the {} side.",
                        if by_front { "NATO" } else { "DPRK" }
                    ))
                    .clicked();
            }
        });
        if reset {
            let slot = &mut self.airbases[i];
            slot.side_override = None;
            slot.nato = by_front;
            slot.western = by_front;
            self.field_spawn_nato = by_front;
            self.airfield_western = by_front;
            self.status = Status::Info(format!(
                "The field follows the front again: {}.",
                if by_front { "NATO" } else { "DPRK" }
            ));
        }
    }

    /// Copy the selected airbase's aircraft and coalition back into its slot.
    pub(super) fn remember_airbase_edits(&mut self) {
        let Some(path) = self.airfield_path.clone() else {
            return;
        };
        let Some(slot) = self.airbases.iter_mut().find(|s| s.path == path) else {
            return;
        };
        // A coalition the user switched names the side this field is listed under.
        if slot.nato != self.field_spawn_nato {
            slot.side_override = Some(self.field_spawn_nato);
        } else if slot.western != self.airfield_western {
            slot.side_override = Some(self.airfield_western);
        }
        slot.western = self.airfield_western;
        slot.nato = self.field_spawn_nato;
        slot.planes = self.field_planes.clone();
    }

    fn restore_preloaded_airbases(&mut self) {
        self.airbase_hidden.clear();
        self.catalog_hidden.clear();
        self.airbase_scan_dir.clear();
        self.provisions_loaded_for.clear();
        let db = PathBuf::from(self.harvest_db_dir.trim());
        self.status = if crate::bundled_airfields::shipped_groups() == 0 {
            Status::Info("Restored the preloaded airbases.".into())
        } else {
            match crate::bundled_airfields::install(&db) {
                Ok(0) => Status::Info("Restored the preloaded airbases.".into()),
                Ok(n) => Status::Info(format!(
                    "Restored the preloaded airbases and copied {n} shipped file(s) into {}.",
                    db.display()
                )),
                Err(err) => Status::Warn {
                    lead: "Restored the list, but the shipped airfields could not be copied.".into(),
                    items: vec![
                        err,
                        "A folder under Program Files may need the utility run as administrator, or pick another Database folder.".into(),
                    ],
                },
            }
        };
    }

    fn add_airbase_file(&mut self) {
        let Some(path) = dialog::FileDialog::new()
            .add_filter("IL-2 Group", &["Group", "group"])
            .pick_file()
        else {
            return;
        };
        self.airbase_hidden.retain(|hidden| hidden != &path);
        if let Some(i) = self.airbases.iter().position(|slot| slot.path == path) {
            self.show_airbase(i);
            self.status = Status::Info(format!("{} is already on the list.", path.display()));
            return;
        }
        let root = match provisions::load_group(&path) {
            Ok(group) => group.entity,
            Err(err) => {
                self.status = Status::Error(err);
                return;
            }
        };
        let outside = !airbase_in_area(&root, self.front_aabb);
        let side_ok = airbase_matches_side(
            &root,
            &path,
            &self.front_for_sides(),
            self.salients_for_sides(),
        );
        let mut slot = AirbaseSlot::scanned(path.clone(), root);
        slot.from_folder = false;
        self.airbases.push(slot);
        let index = self.airbases.len() - 1;
        if !side_ok {
            self.status = Status::Info(format!(
                "Added {}. Its country is on the wrong side of the front, so it stays off the list.",
                path.display()
            ));
            return;
        }
        if outside {
            self.status = Status::Info(format!(
                "Added {}. It is outside this area, so it stays off the list.",
                path.display()
            ));
            return;
        }
        self.show_airbase(index);
        self.status = Status::Info(format!("Added {}.", path.display()));
    }

    fn remove_listed_airbase(&mut self, index: usize) {
        let Some(slot) = self.airbases.get(index) else {
            return;
        };
        let path = slot.path.clone();
        let name = airbase_label(slot);
        if !self.airbase_hidden.iter().any(|hidden| hidden == &path) {
            self.airbase_hidden.push(path.clone());
        }
        if self.airfield_path.as_ref() == Some(&path) {
            self.airfield_path = None;
            self.airfield_root = None;
            self.airfield_info = None;
        }
        self.airbases.retain(|slot| slot.path != path);
        self.map_refs.retain(|group| group.path != path);
        self.provisions_loaded_for.clear();
        self.status = Status::Info(format!(
            "Removed {name} from the list. The file is still in the folder."
        ));
    }

    pub(super) fn show_airbase(&mut self, index: usize) {
        self.air_start_focus = false;
        self.airfield_recenter = true;
        self.air_start_placed = None;
        self.remember_airbase_edits();
        let Some(slot) = self.airbases.get(index).cloned() else {
            return;
        };
        self.airfield_path = Some(slot.path);
        self.airfield_root = Some(slot.root);
        self.airfield_info = Some(slot.info);
        self.airfield_western = slot.western;
        self.field_spawn_nato = slot.nato;
        self.field_planes = slot.planes;
    }

    fn open_loaded_airfield(
        &mut self,
        path: PathBuf,
        root: Il2Entity,
        info: crate::airfield::AirfieldInfo,
    ) {
        self.remember_airbase_edits();
        let prior = self.airfield_path.clone();
        if let Some(slot) = self.airbases.iter().find(|s| s.path == path) {
            self.field_planes = slot.planes.clone();
            self.field_spawn_nato = slot.nato;
            self.airfield_western = slot.western;
        } else if prior.is_some() {
            let nato = guess_nato(&root, &path);
            self.field_spawn_nato = nato;
            self.airfield_western = nato;
            self.field_planes = vec![new_field_plane(nato)];
        }
        let from_folder =
            provisions::harvested_airfield_paths(Path::new(self.harvest_db_dir.trim()))
                .iter()
                .any(|p| p == &path);
        if let Some(slot) = self.airbases.iter_mut().find(|s| s.path == path) {
            slot.root = root.clone();
            slot.info = info.clone();
            slot.planes = self.field_planes.clone();
            slot.nato = self.field_spawn_nato;
            slot.western = self.airfield_western;
            slot.from_folder = from_folder;
        } else {
            self.airbases.push(AirbaseSlot {
                path: path.clone(),
                root: root.clone(),
                info: info.clone(),
                western: self.airfield_western,
                nato: self.field_spawn_nato,
                planes: self.field_planes.clone(),
                from_folder,
                side_override: None,
                scramble: read_scramble(&root).unwrap_or_else(|| field_scramble_default(&root)),
            });
        }
        self.airfield_info = Some(info);
        self.airfield_root = Some(root);
        self.airfield_path = Some(path);
    }

    /// Fill the airbase list from the harvest folder once per folder choice.
    /// Does not select a field. Map export uses this so it places the same
    /// airfields the Airfield tab lists.
    pub(super) fn ensure_airbase_list(&mut self) {
        if !self.airbase_scan_dir.is_empty() || self.map_open_rx.is_some() {
            return;
        }
        let dir = self.harvest_db_dir.trim().to_string();
        self.rescan_airbases(Path::new(&dir));
        self.airbase_scan_dir = dir;
    }

    fn sync_airbases(&mut self) {
        let first = self.airbase_scan_dir.is_empty();
        self.ensure_airbase_list();
        self.reconcile_airbase_sides();
        // The map area changed (or the list was first read): the selected
        // field must be one in play, so its aircraft and Generate follow the AO.
        if self.airbase_area_seen != Some(self.front_aabb) {
            self.airbase_area_seen = Some(self.front_aabb);
            self.select_airbase_in_play();
        }
        if !first {
            return;
        }
        if self.airfield_path.is_none() && !self.airbases.is_empty() {
            self.select_airbase_in_play();
        } else if let Some(path) = self.airfield_path.clone() {
            if let Some(slot) = self.airbases.iter().find(|s| s.path == path) {
                self.airfield_root = Some(slot.root.clone());
                self.airfield_info = Some(slot.info.clone());
            } else {
                self.airfield_path = None;
                self.airfield_root = None;
                self.airfield_info = None;
            }
        }
    }

    /// Keep the selection on a field in the map area and on its side. A file
    /// loaded by hand (not in the database folder) stays selected. With no
    /// field in play, nothing from the folder stays selected.
    fn select_airbase_in_play(&mut self) {
        if self.air_start_focus {
            return;
        }
        let current = self
            .airfield_path
            .as_ref()
            .and_then(|path| self.airbases.iter().find(|slot| &slot.path == path));
        if current.is_some_and(|slot| !slot.from_folder || self.airbase_in_play(slot)) {
            return;
        }
        match self.airbases.iter().position(|slot| self.airbase_in_play(slot)) {
            Some(i) => self.show_airbase(i),
            None if current.is_some() => {
                self.remember_airbase_edits();
                self.airfield_path = None;
                self.airfield_root = None;
                self.airfield_info = None;
            }
            None => {}
        }
    }

    /// A loaded base map or mission replaces the airfield setup: its air
    /// starts become the placed list and the bank, and every airbase loses
    /// the aircraft, scramble and side it had for the previous mission before
    /// the file's own are put back. Airbases loaded by hand go too.
    pub(super) fn adopt_imported_air(&mut self, read: crate::airstart::MissionAir) {
        self.placed_air_starts = read.air_starts.clone();
        self.air_starts.clear();
        crate::airstart::merge_bank(&mut self.air_starts, &read.air_starts);
        self.air_start_edit = 0;
        self.air_start_placed = None;
        self.airbases.retain(|slot| slot.from_folder);
        for slot in &mut self.airbases {
            slot.planes.clear();
            slot.side_override = None;
            slot.scramble =
                read_scramble(&slot.root).unwrap_or_else(|| field_scramble_default(&slot.root));
        }
        if self
            .airfield_path
            .as_ref()
            .is_some_and(|path| self.airbases.iter().all(|slot| &slot.path != path))
        {
            self.airfield_path = None;
            self.airfield_root = None;
            self.airfield_info = None;
        }
        self.field_planes.clear();
        self.air_start_drag = None;
        self.air_start_heading_drag = None;
        self.air_start_place = None;
        self.imported_fields = read.fields;
        if self.airbase_scan_dir.is_empty() {
            let dir = self.harvest_db_dir.trim().to_string();
            self.rescan_airbases(Path::new(&dir));
            self.airbase_scan_dir = dir;
        }
        self.apply_imported_field_spawns(true);
    }

    /// Copy aircraft from the last base-map load onto matching airbases.
    /// `overwrite` replaces a list the user already edited. A scan uses
    /// `false`, so a later refresh keeps those edits and still fills a
    /// field that has none.
    fn apply_imported_field_spawns(&mut self, overwrite: bool) {
        let pending = self.imported_fields.clone();
        let front = self.front_for_sides();
        let salients = self.salients_for_sides().to_vec();
        let mut filled_folder = Vec::new();
        for imported in &pending {
            let imported_id =
                provisions::airfield_identity(&imported.group, Path::new("field.Group"));
            let folder_idx = self
                .airbases
                .iter()
                .position(|slot| slot.from_folder && same_imported_field(slot, &imported_id));
            let idx = folder_idx.or_else(|| {
                self.airbases
                    .iter()
                    .position(|slot| same_imported_field(slot, &imported_id))
            });
            if let Some(i) = idx {
                if let Some(cfg) = read_scramble(&imported.group)
                    && (overwrite || !self.airbases[i].scramble.enabled)
                {
                    self.airbases[i].scramble = cfg;
                }
                // A field read only for its scramble has no aircraft list.
                if !imported.planes.is_empty() && (overwrite || self.airbases[i].planes.is_empty())
                {
                    self.airbases[i].planes = imported.planes.clone();
                    if self.airfield_path.as_ref() == Some(&self.airbases[i].path) {
                        self.field_planes = imported.planes.clone();
                        self.field_spawn_nato = self.airbases[i].nato;
                    }
                }
                if self.airbases[i].from_folder {
                    filled_folder.push((imported_id.key, imported_id.country));
                }
            } else {
                let slot = slot_from_imported(imported);
                if airbase_matches_side(&slot.root, &slot.path, &front, &salients) {
                    self.airbases.push(slot);
                }
            }
        }
        if !filled_folder.is_empty() {
            self.airbases.retain(|slot| {
                if slot.from_folder {
                    return true;
                }
                let id = provisions::airfield_identity(&slot.root, &slot.path);
                !filled_folder.iter().any(|(key, country)| {
                    id.key == *key
                        && match (id.country, *country) {
                            (Some(a), Some(b)) => a == b,
                            _ => true,
                        }
                })
            });
        }
        if self
            .airfield_path
            .as_ref()
            .is_some_and(|path| self.airbases.iter().all(|slot| &slot.path != path))
        {
            self.airfield_path = None;
            self.airfield_root = None;
            self.airfield_info = None;
        }
    }

    fn rescan_airbases(&mut self, dir: &Path) {
        let loaded = provisions::load_harvested_airfields(dir).groups;
        self.install_airfield_scan(loaded, catalog_index(dir));
    }

    /// Take groups a worker already parsed and build the airbase list.
    pub(super) fn install_airfield_scan(
        &mut self,
        loaded: Vec<MapRefGroup>,
        index: Vec<IndexedAirbase>,
    ) {
        let mut pool = Vec::new();
        for group in loaded {
            pool.push(PooledAirbase {
                group,
                from_folder: true,
                planes: Vec::new(),
                nato: None,
                western: None,
                scramble: None,
            });
        }
        for slot in &self.airbases {
            if slot.from_folder || pool.iter().any(|p| p.group.path == slot.path) {
                continue;
            }
            pool.push(PooledAirbase {
                group: MapRefGroup {
                    path: slot.path.clone(),
                    entity: slot.root.clone(),
                },
                from_folder: false,
                planes: slot.planes.clone(),
                nato: Some(slot.nato),
                western: Some(slot.western),
                scramble: Some(slot.scramble.clone()),
            });
        }
        for extra in &self.airbase_pool {
            if extra.from_folder || pool.iter().any(|p| p.group.path == extra.group.path) {
                continue;
            }
            pool.push(extra.clone());
        }
        self.airbase_pool = pool;
        self.airbase_side_stamp = None;
        self.airbase_index = index;
        self.airbase_scan_dir = self.harvest_db_dir.trim().to_string();
        self.reconcile_airbase_sides();
    }

    /// Rebuild the airbase list from the harvested files when the front, a
    /// salient, or a removal changes which coalition belongs on each side.
    pub(super) fn reconcile_airbase_sides(&mut self) {
        if self.front_stroke.is_some() {
            return;
        }
        let stamp = self.airbase_side_stamp_now();
        if self.airbase_side_stamp == Some(stamp) {
            return;
        }
        if self.airbase_pool.is_empty() {
            self.airbase_side_stamp = Some(stamp);
            return;
        }
        for slot in &self.airbases {
            if let Some(pooled) = self
                .airbase_pool
                .iter_mut()
                .find(|pooled| pooled.group.path == slot.path)
            {
                pooled.planes = slot.planes.clone();
                pooled.nato = Some(slot.nato);
                pooled.western = Some(slot.western);
                pooled.scramble = Some(slot.scramble.clone());
            }
        }
        let groups = self
            .airbase_pool
            .iter()
            .map(|pooled| pooled.group.clone())
            .collect();
        let placed = self.airfields_for_map(groups);
        self.airfield_coalition_notes = placed.notes;
        let old = std::mem::take(&mut self.airbases);
        let mut next = Vec::new();
        for group in placed.groups {
            let from_folder = self
                .airbase_pool
                .iter()
                .find(|pooled| pooled.group.path == group.path)
                .is_none_or(|pooled| pooled.from_folder);
            if let Some(prev) = old.iter().find(|slot| slot.path == group.path) {
                let mut slot = prev.clone();
                slot.root = group.entity;
                slot.info = inspect_airfield(&slot.root);
                slot.from_folder = from_folder;
                next.push(slot);
                continue;
            }
            let mut slot = AirbaseSlot::scanned(group.path.clone(), group.entity);
            slot.from_folder = from_folder;
            if let Some(pooled) = self
                .airbase_pool
                .iter()
                .find(|pooled| pooled.group.path == slot.path)
            {
                slot.planes = pooled.planes.clone();
                if let Some(cfg) = &pooled.scramble {
                    slot.scramble = cfg.clone();
                }
                if let Some(nato) = pooled.nato {
                    slot.nato = nato;
                }
                if let Some(western) = pooled.western {
                    slot.western = western;
                }
            }
            next.push(slot);
        }
        for slot in old {
            // A field the user put on a side stays listed when the front moves.
            if (!slot.from_folder || slot.side_override.is_some())
                && next.iter().all(|kept| kept.path != slot.path)
            {
                next.push(slot);
            }
        }
        next.retain(|slot| !self.airbase_hidden.iter().any(|path| path == &slot.path));
        self.airbases = next;
        self.apply_imported_field_spawns(false);
        if self
            .airfield_path
            .as_ref()
            .is_some_and(|path| self.airbases.iter().all(|slot| &slot.path != path))
        {
            self.airfield_path = None;
            self.airfield_root = None;
            self.airfield_info = None;
        }
        self.airbase_side_stamp = Some(stamp);
    }

    fn airbase_side_stamp_now(&self) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        // The line the Map shows: a date change or a drawn front re-sorts the fields.
        let front = self.front_line_xz();
        front.len().hash(&mut hasher);
        for &(x, z) in &front {
            x.to_bits().hash(&mut hasher);
            z.to_bits().hash(&mut hasher);
        }
        for ring in &self.salients {
            for &(x, z) in ring {
                x.to_bits().hash(&mut hasher);
                z.to_bits().hash(&mut hasher);
            }
        }
        for path in &self.airbase_hidden {
            path.hash(&mut hasher);
        }
        for file in &self.catalog_hidden {
            file.hash(&mut hasher);
        }
        for pooled in &self.airbase_pool {
            pooled.group.path.hash(&mut hasher);
            pooled.from_folder.hash(&mut hasher);
        }
        hasher.finish()
    }

    pub(super) fn place_harvested_airfields(
        &self,
        groups: Vec<MapRefGroup>,
    ) -> provisions::AirfieldPlacement {
        let front = self.front_for_sides();
        let salients = self.salients_for_sides();
        provisions::place_matching_coalition(
            groups,
            |x, z| !on_dprk_side(&front, salients, x, z),
            |x, z| in_salient_zone(&front, salients, x, z),
        )
    }

    /// Says how many objects belong to the other side and become this
    /// field's side at export. Nothing when the field already matches.
    pub(super) fn field_conversion_hint(&self, ui: &mut egui::Ui, i: usize) {
        let slot = &self.airbases[i];
        let nato = self.airbase_listed_nato(slot);
        let n = crate::field_convert::wrong_side_objects(&slot.root, nato);
        if n == 0 {
            return;
        }
        let (side, models, other) = if nato {
            ("NATO", "US", "DPRK")
        } else {
            ("DPRK", "Soviet", "US")
        };
        shell::hint(
            ui,
            &format!(
                "Listed for {side}, but {n} object(s) here are {other} objects. They become {side} objects with {models} models when the field is exported."
            ),
            false,
        );
    }

    /// The side this field is listed under (true = NATO). Its objects are
    /// converted to that side when it is exported (`crate::field_convert`).
    pub(super) fn airbase_listed_nato(&self, slot: &AirbaseSlot) -> bool {
        !slot_listed_dprk(slot, &self.front_for_sides(), self.salients_for_sides())
    }

    /// Inside the map area, and the file's country holds that side of the front.
    pub(super) fn airbase_in_play(&self, slot: &AirbaseSlot) -> bool {
        let area = self.front_aabb;
        airbase_in_area(&slot.root, area)
            && (slot.side_override.is_some()
                || airbase_matches_side(
                &slot.root,
                &slot.path,
                &self.front_for_sides(),
                self.salients_for_sides(),
            ))
    }

    pub(super) fn korea_fields_panel(&self, ui: &mut egui::Ui) {
        let report = korea_fields::ao_harvest(
            &self.harvest_hits(),
            self.front_aabb,
            &self.front_for_sides(),
            self.salients_for_sides(),
        );
        ui.add_space(8.0);
        ui.separator();
        shell::section_title(ui, "Korea fields", Some(&report.inside.len().to_string()));
        if report.inside.is_empty() {
            shell::hint(ui, "No listed Korea fields in this area.", false);
        }
        for row in &report.inside {
            let state = if row.harvested {
                "Harvested"
            } else {
                "Missing"
            };
            let text = format!("{} · {} · {state}", row.name, row.coalition);
            let color = if row.harvested { c::TEXT } else { c::WARN_TEXT };
            ui.label(RichText::new(text).color(color))
                .on_hover_text(row.source);
        }
        ui.label(
            RichText::new(format!("Outside this area: {}", report.outside)).color(c::NEUTRAL_700),
        );
        if !report.unplaced.is_empty() {
            ui.label(
                RichText::new(format!(
                    "No position on this map: {}",
                    report.unplaced.join(", ")
                ))
                .color(c::NEUTRAL_700),
            );
        }
    }

    fn harvest_hits(&self) -> Vec<HarvestHit> {
        let mut hits = Vec::new();
        for row in &self.airbase_index {
            hits.push(HarvestHit {
                name: row.name.clone(),
                country: row.country,
            });
            hits.push(HarvestHit {
                name: row.file.clone(),
                country: row.country,
            });
        }
        for slot in &self.airbases {
            let id = provisions::airfield_identity(&slot.root, &slot.path);
            if let Some(country) = id.country {
                hits.push(HarvestHit {
                    name: id.key,
                    country,
                });
            }
        }
        hits
    }

    #[allow(dead_code)]
    fn field_spawn_aircraft(&self) -> (Vec<AirStartPlane>, i32) {
        let country = if self.field_spawn_nato {
            airstart::COUNTRY_NATO
        } else {
            airstart::COUNTRY_DPRK
        };
        (self.field_planes.clone(), country)
    }

    #[allow(dead_code)]
    fn export_field_spawn(&mut self) {
        self.remember_airbase_edits();
        let Some(mut root) = self.airfield_root.clone() else {
            self.status = Status::Error("Load an airfield first.".into());
            return;
        };
        let (planes, country) = self.field_spawn_aircraft();
        if planes.is_empty() {
            self.status = Status::Error("Add an aircraft to the field spawn first.".into());
            return;
        }
        let takeoff = self.mission_takeoff_heading();
        let spot = match place_field_spawn(&mut root, &planes, takeoff, Some(country)) {
            Ok(spot) => spot,
            Err(err) => {
                self.status = Status::Error(err);
                return;
            }
        };
        if let Some(plane) = airstart::single_player_plane(&planes) {
            airstart::add_player_on_field(
                &mut root,
                plane,
                (spot.x, spot.z, spot.heading_deg),
                Some(country),
            );
        }
        let suggested = self
            .airfield_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .map(|stem| format!("{stem}_field.Group"))
            .unwrap_or_else(|| "Airfield_field.Group".into());
        let Some(save_path) = super::settings::in_folder(dialog::FileDialog::new(), &self.harvest_db_dir)
            .add_filter("IL-2 Group", &["Group"])
            .set_file_name(&suggested)
            .save_file()
        else {
            return;
        };
        let locale = self
            .airfield_path
            .as_ref()
            .map(|p| vec![p.clone()])
            .unwrap_or_default();
        let summary = format!(
            "Field spawn at {:.0}, {:.0}, heading {:.0}°",
            spot.x, spot.z, spot.heading_deg
        );
        self.status = save_with_sidecars(&save_path, &serialize_group(&root), &locale, &summary);
    }

    pub(super) fn export_airfield(&mut self) {
        self.remember_airbase_edits();
        let Some(root) = self.airfield_root.clone() else {
            self.status = Status::Error("Load an airfield first.".into());
            return;
        };
        let mut cleaned = root;
        let coalitions = if self.airfield_western {
            WESTERN_PLANE_COALITIONS
        } else {
            EASTERN_PLANE_COALITIONS
        };
        let report = match clean_airfield(&mut cleaned, coalitions) {
            Ok(r) => r,
            Err(err) => {
                self.status = Status::Error(err);
                return;
            }
        };
        if cleaned.block_type == "Group" {
            if matches!(cleaned.name(), Some("Group") | Some("Airfield") | None) {
                if let Some(stem) = self
                    .airfield_path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .and_then(|s| s.to_str())
                {
                    cleaned.set_name(stem);
                }
            }
        }
        let slot = self
            .airfield_path
            .as_ref()
            .and_then(|path| self.airbases.iter().find(|s| &s.path == path));
        let listed_nato =
            slot.map_or(self.airfield_western, |slot| self.airbase_listed_nato(slot));
        let converted = crate::field_convert::convert_field(&mut cleaned, listed_nato);
        let scramble = slot
            .map(|slot| slot.scramble.clone())
            .filter(|cfg| cfg.enabled);
        let mut scramble_note = String::new();
        if converted.changed() {
            scramble_note = format!(
                ", converted {} object(s) to {}",
                converted.recountried.max(converted.remodeled),
                if listed_nato { "NATO" } else { "DPRK" }
            );
        }
        if let Some(cfg) = scramble {
            let takeoff = self.mission_takeoff_heading();
            match crate::scramble::add_scramble(&mut cleaned, &cfg, takeoff, 0.0) {
                Ok(r) => {
                    scramble_note.push_str(&format!(", scramble {} aircraft", r.aircraft));
                }
                Err(err) => {
                    self.status = Status::Error(format!("Scramble was not written: {err}"));
                    return;
                }
            }
        }
        crate::template::ground_ai_rtb(&mut cleaned);
        let text = serialize_group(&cleaned);
        let suggested = self
            .airfield_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .map(|stem| format!("{stem}_mp.Group"))
            .unwrap_or_else(|| "Airfield_mp.Group".into());
        let Some(save_path) = super::settings::in_folder(dialog::FileDialog::new(), &self.harvest_db_dir)
            .add_filter("IL-2 Group", &["Group"])
            .set_file_name(&suggested)
            .save_file()
        else {
            return;
        };
        let locale = self
            .airfield_path
            .as_ref()
            .map(|p| vec![p.clone()])
            .unwrap_or_default();
        let summary = format!(
            "Exported airfield (stripped {} objects, unlinked {} checkzones to {}{scramble_note})",
            report.stripped, report.unlinked_checkzones, report.plane_coalitions
        );
        self.status = save_with_sidecars(&save_path, &text, &locale, &summary);
    }
}

struct AirStartForm {
    remove_field: bool,
    add_plane: bool,
    remove_plane: Option<usize>,
    copy_plane: Option<usize>,
    copy_all: bool,
    paste: bool,
    /// The single player start was ticked on this aircraft.
    player_on: Option<usize>,
}

/// Where a single player start was just ticked: an aircraft index in the
/// selected airbase's list, or in the air start open in the editor.
#[derive(Clone, Copy)]
enum PlayerStart {
    Airbase(usize),
    AirStart(usize),
}

fn air_start_form(
    ui: &mut egui::Ui,
    field: &mut airstart::AirStartField,
    salt: &str,
    can_paste: bool,
) -> AirStartForm {
    let mut remove_field = false;
    let mut add_plane = false;
    let mut remove_plane = None;
    let mut copy_plane = None;
    let mut copy_all = false;
    let mut paste = false;
    let mut player_on = None;
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut field.name)
                .desired_width(ui.available_width() - 132.0)
                .min_size(Vec2::new(80.0, 28.0)),
        );
        shell::segmented(ui, &mut field.nato, &[(true, "NATO"), (false, "DPRK")]);
    });
    ui.add_space(4.0);
    for pi in 0..field.planes.len() {
        let summary = plane_summary(&field.planes[pi], false);
        let mut remove = false;
        let mut copy = false;
        egui::CollapsingHeader::new(summary)
            .id_salt(("air_start_plane", salt, pi))
            .default_open(false)
            .show(ui, |ui| {
                if plane_card(
                    ui,
                    &mut field.planes[pi],
                    &format!("air_{salt}_{pi}"),
                    false,
                ) {
                    player_on = Some(pi);
                }
                if ui
                    .add_sized(
                        [ui.available_width(), 28.0],
                        egui::Button::new("Copy aircraft"),
                    )
                    .clicked()
                {
                    copy = true;
                }
                if ui
                    .add_sized(
                        [ui.available_width(), 28.0],
                        egui::Button::new("Remove aircraft"),
                    )
                    .clicked()
                {
                    remove = true;
                }
            });
        if copy {
            copy_plane = Some(pi);
        }
        if remove {
            remove_plane = Some(pi);
        }
    }
    ui.add_enabled_ui(!field.planes.is_empty(), |ui| {
        if ui
            .add_sized([ui.available_width(), 28.0], egui::Button::new("Copy all"))
            .clicked()
        {
            copy_all = true;
        }
    });
    ui.add_enabled_ui(can_paste, |ui| {
        if ui
            .add_sized([ui.available_width(), 28.0], egui::Button::new("Paste"))
            .on_hover_text("Add the copied aircraft to this airfield.")
            .clicked()
        {
            paste = true;
        }
    });
    if ui
        .add_sized(
            [ui.available_width(), 28.0],
            egui::Button::new("Add aircraft"),
        )
        .clicked()
    {
        add_plane = true;
    }
    ui.add_space(6.0);
    if ui
        .add_sized(
            [ui.available_width(), 28.0],
            egui::Button::new("Remove air start"),
        )
        .clicked()
    {
        remove_field = true;
    }
    AirStartForm {
        remove_field,
        add_plane,
        remove_plane,
        copy_plane,
        copy_all,
        paste,
        player_on,
    }
}

fn airbase_remove_row(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    data_required: bool,
) -> (bool, bool) {
    let mut clicked = false;
    let mut removed = false;
    // Width is the viewport, measured once. Inside `horizontal`, available
    // width already includes the button about to be added, so each later row
    // was a spacing wider than the one above it and the names walked right.
    let remove_w = 72.0;
    let gap = ui.spacing().item_spacing.x;
    let row_w = (ui.clip_rect().right() - ui.cursor().left()).max(remove_w + 28.0);
    let name_w = (row_w - remove_w - gap).max(28.0);
    ui.allocate_ui_with_layout(
        Vec2::new(row_w, 28.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let button = egui::Button::selectable(selected, (label, egui::Atom::grow()))
                .min_size(Vec2::new(name_w, 28.0))
                .wrap_mode(egui::TextWrapMode::Truncate);
            clicked = ui.add_sized([name_w, 28.0], button).clicked();
            removed = ui
                .add_sized([remove_w, 28.0], egui::Button::new("Remove"))
                .clicked();
        },
    );
    if data_required {
        ui.label(RichText::new("Data required").color(c::WARN_TEXT));
    }
    (clicked, removed)
}

fn airbase_button(ui: &mut egui::Ui, label: &str, selected: bool, data_required: bool) -> bool {
    let button =
        egui::Button::selectable(selected, label).min_size(Vec2::new(ui.available_width(), 28.0));
    let clicked = ui.add_sized([ui.available_width(), 28.0], button).clicked();
    if data_required {
        ui.label(RichText::new("Data required").color(c::WARN_TEXT));
    }
    clicked
}

/// An airbase is in the list when its position is inside the drawn area.
/// The 10 km margin used for scenery does not pull in a field just outside.
pub(super) fn airbase_in_area(root: &Il2Entity, area: WorldAabb) -> bool {
    if let Some((x, z)) = root.pos_xz()
        && area.contains(x, z)
    {
        return true;
    }
    root.children
        .iter()
        .any(|child| airbase_in_area(child, area))
}

/// A field spawn needs one airfield and two runway thresholds. Without those
/// the harvested file cannot take aircraft.
fn airbase_needs_data(root: &Il2Entity) -> bool {
    let mut airfields = 0;
    let mut ends = 0;
    root.for_each(&mut |entity| {
        if entity.block_type == "Airfield"
            && entity.index.is_some()
            && entity.property("LinkTrId").is_some()
        {
            airfields += 1;
        }
        if entity
            .property("RunwayEnd")
            .is_some_and(|value| value.trim() == "0")
        {
            ends += 1;
        }
    });
    airfields != 1 || ends < 2
}

fn airbase_matches_side(
    root: &Il2Entity,
    path: &Path,
    front: &[(f64, f64)],
    salients: &[Vec<(f64, f64)>],
) -> bool {
    let Some((x, z)) = airbase_point(root) else {
        return true;
    };
    if in_salient_zone(front, salients, x, z) {
        return true;
    }
    let nato = guess_nato(root, path);
    nato != on_dprk_side(front, salients, x, z)
}

fn coalition_bucket(base: String, in_zone: bool, nato: Option<bool>) -> String {
    if in_zone {
        let side = if nato == Some(true) { "NATO" } else { "DPRK" };
        format!("{base}|{side}")
    } else {
        base
    }
}

fn slot_listed_dprk(
    slot: &AirbaseSlot,
    front: &[(f64, f64)],
    salients: &[Vec<(f64, f64)>],
) -> bool {
    if let Some(nato) = slot.side_override {
        return !nato;
    }
    let nato = provisions::guess_nato(&slot.root, &slot.path);
    match airbase_point(&slot.root) {
        Some((x, z)) if in_salient_zone(front, salients, x, z) => !nato,
        Some((x, z)) => on_dprk_side(front, salients, x, z),
        None => !nato,
    }
}

fn same_airbase_file(path: &Path, file: &str) -> bool {
    let want = Path::new(file)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(file);
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(want))
}

#[derive(Clone, Copy)]
enum StartKind {
    Bank(usize),
    Placed(usize),
}

#[derive(Clone)]
struct StartRow {
    /// Index into the row list from [`super::GroupGeneratorApp::start_rows`].
    source: usize,
    kind: StartKind,
    nato: bool,
    label: String,
}

struct AirCopy {
    label: String,
    path: Option<PathBuf>,
    catalog_file: Option<String>,
}

struct AirDup {
    key: String,
    title: String,
    copies: Vec<AirCopy>,
}

struct AreaGap {
    name: String,
    file: String,
    dprk: bool,
}

/// Catalog rows inside the area whose group file was not loaded.
fn uncovered_in_area(
    index: &[IndexedAirbase],
    slots: &[AirbaseSlot],
    area: WorldAabb,
    front: &[(f64, f64)],
    salients: &[Vec<(f64, f64)>],
) -> Vec<AreaGap> {
    index
        .iter()
        .filter(|record| {
            if !area.contains(record.x, record.z) {
                return false;
            }
            if slots
                .iter()
                .any(|slot| same_airbase_file(&slot.path, &record.file))
            {
                return false;
            }
            let in_zone = in_salient_zone(front, salients, record.x, record.z);
            if let Some(nato) = country_is_nato(record.country) {
                let on_dprk = on_dprk_side(front, salients, record.x, record.z);
                if !in_zone && nato == on_dprk {
                    return false;
                }
            }
            true
        })
        .map(|record| AreaGap {
            dprk: {
                let nato = country_is_nato(record.country);
                if in_salient_zone(front, salients, record.x, record.z) {
                    nato != Some(true)
                } else {
                    on_dprk_side(front, salients, record.x, record.z)
                }
            },
            file: record.file.clone(),
            name: if record.name.is_empty() {
                Path::new(&record.file)
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Airbase")
                    .to_string()
            } else {
                record.name.clone()
            },
        })
        .collect()
}

fn airbase_point(root: &Il2Entity) -> Option<(f64, f64)> {
    let mut at = None;
    root.for_each(&mut |entity| {
        if at.is_none() && entity.block_type == "Airfield" {
            at = entity.pos_xz();
        }
    });
    at.or_else(|| root.first_xz())
}

fn airbase_label(slot: &AirbaseSlot) -> String {
    let name =
        if slot.info.name.is_empty() || slot.info.name == "Group" || slot.info.name == "Airfield" {
            slot.path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Airbase")
                .to_string()
        } else {
            slot.info.name.clone()
        };
    if slot.planes.is_empty() {
        name
    } else {
        format!("{name} · {}", slot.planes.len())
    }
}

fn new_field_plane(nato: bool) -> AirStartPlane {
    let id = if nato { "f51d" } else { "mig15bis" };
    let mut plane = airstart::default_plane(id);
    plane.altitude_m = 0;
    plane
}

fn plane_summary(plane: &AirStartPlane, field_spawn: bool) -> String {
    let count = if plane.number < 0 {
        "unlimited".to_string()
    } else {
        plane.number.to_string()
    };
    let kind = if field_spawn {
        if plane.parking_snap {
            "Engine off, parking".to_string()
        } else {
            "Engine running".to_string()
        }
    } else {
        format!("{} m", plane.altitude_m)
    };
    let player = if plane.single_player {
        " · Single player start"
    } else {
        ""
    };
    format!(
        "{} · {} · {} · {}{player}",
        airstart::aircraft_label(&plane.type_id),
        builder::skill_name(plane.ai_level),
        kind,
        count
    )
}

/// What the name box stores. A space at the end has to survive a keystroke,
/// or the next word cannot be typed. It is dropped when the box loses focus.
fn plane_name_from_edit(shown: &str, auto: &str, commit: bool) -> String {
    let trimmed = shown.trim();
    if trimmed.is_empty() || (commit && trimmed == auto) || (!commit && shown == auto) {
        String::new()
    } else if commit {
        trimmed.to_string()
    } else {
        shown.to_string()
    }
}

/// Shared aircraft form. `field_spawn` draws the ground-start choice and
/// skips altitude, which a field spawn always writes as 0. Returns true on
/// the frame the Single player start box is ticked, so the caller can clear
/// it everywhere else.
fn plane_card(
    ui: &mut egui::Ui,
    plane: &mut AirStartPlane,
    salt: &str,
    field_spawn: bool,
) -> bool {
    use crate::payloads;
    let ids = airstart::aircraft_ids();
    let current = airstart::aircraft_label(&plane.type_id);
    egui::ComboBox::from_id_salt(format!("{salt}_type"))
        .selected_text(current)
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for id in &ids {
                let label = airstart::aircraft_label(id);
                if ui.selectable_label(plane.type_id == *id, label).clicked() {
                    airstart::apply_type(plane, id);
                }
            }
        });
    ui.add_space(4.0);
    let start_hint = if field_spawn {
        "Also write one aircraft of this type on this airfield's spawn, active at mission start and flown by the player (AI level Player). Engine running or off follows Start. The aircraft list stays as it is for multiplayer. There is one single player start in the mission; ticking this one clears the others."
    } else {
        "Also write one aircraft of this type at this air start, active at mission start and flown by the player (AI level Player), at the altitude below. The aircraft list stays as it is for multiplayer. There is one single player start in the mission; ticking this one clears the others."
    };
    let player_on = ui
        .checkbox(&mut plane.single_player, "Single player start")
        .on_hover_text(start_hint)
        .changed()
        && plane.single_player;
    ui.add_space(4.0);
    let (start_type, snap_to) = if !field_spawn {
        (0, 0)
    } else if plane.parking_snap {
        (2, 2)
    } else {
        (1, 0)
    };
    let auto = airstart::automatic_plane_name(start_type, snap_to, plane.payload_id, plane.fuel);
    let mut shown = if plane.name.trim().is_empty() {
        auto.clone()
    } else {
        plane.name.clone()
    };
    ui.label("Name");
    let edit = ui
        .add(
            egui::TextEdit::singleline(&mut shown)
                .desired_width(ui.available_width())
                .min_size(Vec2::new(0.0, 28.0)),
        )
        .on_hover_text(
            "Filled in from the start and the load. Type over it to keep your own. Clear it to restore the automatic name.",
        );
    if edit.changed() {
        plane.name = plane_name_from_edit(&shown, &auto, false);
    }
    if edit.lost_focus() {
        plane.name = plane_name_from_edit(&plane.name, &auto, true);
    }
    ui.add_space(4.0);
    if field_spawn {
        ui.label("Start");
        let start = if plane.parking_snap {
            "Engine off, parking"
        } else {
            "Engine running"
        };
        egui::ComboBox::from_id_salt(format!("{salt}_start"))
            .selected_text(start)
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(!plane.parking_snap, "Engine running")
                    .clicked()
                {
                    plane.parking_snap = false;
                }
                if ui
                    .selectable_label(plane.parking_snap, "Engine off, parking")
                    .clicked()
                {
                    plane.parking_snap = true;
                }
            });
        ui.add_space(4.0);
    }
    let mut unlimited = plane.number < 0;
    ui.checkbox(&mut unlimited, "Unlimited");
    if unlimited {
        plane.number = -1;
    } else {
        if plane.number < 1 {
            plane.number = 1;
        }
        let mut count = plane.number.clamp(1, 200) as u32;
        labeled_slider_suffix(ui, "Available", &mut count, 1..=200, "");
        plane.number = count as i32;
    }
    ui.label("Skill");
    egui::ComboBox::from_id_salt(format!("{salt}_skill"))
        .selected_text(builder::skill_name(plane.ai_level))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for skill in 0..=4 {
                if ui
                    .selectable_label(plane.ai_level == skill, builder::skill_name(skill))
                    .clicked()
                {
                    plane.ai_level = skill;
                }
            }
        });
    if !field_spawn {
        let mut altitude = plane.altitude_m.clamp(0, 12_000) as u32;
        labeled_slider_suffix(ui, "Altitude", &mut altitude, 0..=12_000, " m");
        plane.altitude_m = altitude as i32;
    }
    let mut fuel_pct = (plane.fuel.clamp(0.0, 1.0) * 100.0).round() as u32;
    labeled_slider_suffix(ui, "Fuel", &mut fuel_pct, 0..=100, "%");
    plane.fuel = fuel_pct as f64 / 100.0;

    let script = plane.script();
    let loadout = payloads::catalog().for_script(&script);
    if loadout.is_some_and(|a| a.has_payloads()) {
        ui.label("Payload");
        let selected = payloads::payload_preview(&script, plane.payload_id);
        egui::ComboBox::from_id_salt(format!("{salt}_payload"))
            .selected_text(selected)
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                if let Some(ac) = payloads::catalog().for_script(&script) {
                    for p in &ac.payloads {
                        let summary = format!("{}  {}", p.id, p.summary());
                        if ui
                            .selectable_label(plane.payload_id == p.id, summary)
                            .clicked()
                        {
                            plane.payload_id = p.id;
                        }
                    }
                }
            });
    }
    if loadout.is_some_and(|a| a.has_mods()) {
        ui.label("Modifications");
        let preview = payloads::mods_preview(&script, &plane.mod_mask);
        let label = if preview == "—" {
            "Select…"
        } else {
            preview.as_str()
        };
        ui.menu_button(label, |ui| {
            ui.set_min_width(240.0);
            let Some(ac) = payloads::catalog().for_script(&script) else {
                return;
            };
            let mut mask = payloads::parse_mod_mask_for(&script, &plane.mod_mask);
            let mut changed = false;
            for slot in &ac.mod_slots {
                if !payloads::slot_has_choices(slot) {
                    continue;
                }
                ui.separator();
                if payloads::slot_choice_count(slot) > 1 {
                    ui.label(payloads::mod_slot_title(&script, slot.number));
                    let none_on = payloads::exclusive_selection(mask, slot).is_none();
                    if ui.selectable_label(none_on, "None").clicked() {
                        mask = payloads::clear_exclusive_for(&script, mask, slot);
                        changed = true;
                    }
                    for opt in &slot.options {
                        if payloads::extra_bits(&opt.binary_id) == 0 {
                            continue;
                        }
                        let selected = payloads::exclusive_selection(mask, slot)
                            .is_some_and(|s| s.binary_id == opt.binary_id);
                        if ui.selectable_label(selected, &opt.description).clicked() {
                            mask = payloads::select_exclusive_for(&script, mask, slot, opt);
                            changed = true;
                        }
                    }
                } else if let Some(opt) = slot
                    .options
                    .iter()
                    .find(|o| payloads::extra_bits(&o.binary_id) != 0)
                {
                    let mut on = payloads::option_selected(mask, opt);
                    if ui.checkbox(&mut on, &opt.description).changed() {
                        mask = payloads::set_toggle_for(&script, mask, opt, on);
                        changed = true;
                    }
                }
            }
            if changed {
                plane.mod_mask = payloads::encode_mod_mask(mask);
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut plane.renewable, "Renewable");
        ui.checkbox(&mut plane.limit_ammo, "Limit ammo");
        ui.checkbox(&mut plane.engageable, "Engageable");
        ui.checkbox(&mut plane.vulnerable, "Vulnerable");
        ui.checkbox(&mut plane.rtb, "AI return to base")
            .on_hover_text("With an AI pilot, the aircraft may leave its orders and land at the nearest runway of either side. Off by default; a tick is kept in the mission.");
    });
    if plane.renewable {
        let mut renew = plane.renew_time_s.clamp(0, 86_400) as u32;
        labeled_slider_suffix(ui, "Renew time", &mut renew, 0..=7_200, " s");
        plane.renew_time_s = renew as i32;
    }
    player_on
}

/// Country name without its code: 601 → "USA".
pub(super) fn country_name(country: i32) -> String {
    COUNTRIES
        .iter()
        .find(|(id, _)| *id == country)
        .and_then(|(_, label)| label.split_whitespace().last())
        .map_or_else(|| format!("country {country}"), str::to_owned)
}

/// A label on the left, a monospace value on the right, a hairline below.
fn fact_row(ui: &mut egui::Ui, label: &str, value: &str) {
    let resp = ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        ui.label(label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).monospace().color(c::NEUTRAL_800));
        });
    });
    let r = resp.response.rect;
    ui.painter().hline(
        r.x_range(),
        r.bottom() + 1.0,
        Stroke::new(1.0_f32, c::DIVIDER),
    );
}

/// "1  In game, …" with a 22 px boxed number.
fn numbered_step(ui: &mut egui::Ui, n: u32, text: &str) {
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
        ui.painter().rect_stroke(
            r,
            0.0,
            Stroke::new(1.0_f32, c::NEUTRAL_500),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            n.to_string(),
            FontId::monospace(12.0),
            c::TEXT,
        );
        ui.add(egui::Label::new(text).wrap());
    });
    ui.add_space(4.0);
}

fn harvest_log_lines(out: &HarvestOutcome) -> Vec<String> {
    let mut lines: Vec<String> = out
        .airfields
        .iter()
        .map(|af| {
            let r = &af.record;
            let mut line = format!(
                "{} ({}) -> {}: {} vehicles, {} blocks, {} logic, {} taxi nodes",
                r.name,
                country_short(r.country),
                r.file,
                r.vehicles,
                r.blocks,
                r.logic,
                r.taxi_nodes
            );
            if af.cleaned.stripped > 0 {
                line.push_str(&format!(
                    "; stripped {} player/SP objects",
                    af.cleaned.stripped
                ));
            }
            if af.ai_planes_removed > 0 {
                line.push_str(&format!("; removed {} AI planes", af.ai_planes_removed));
            }
            if af.via_links > 0 {
                line.push_str(&format!(
                    "; {} logic nodes beyond the radius kept via links",
                    af.via_links
                ));
            }
            line
        })
        .collect();
    if out.models_added > 0 {
        lines.push(format!(
            "  {} new model(s) added to models.tsv",
            out.models_added
        ));
    }
    let raw = out
        .archived
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    lines.push(format!("  raw mission archived as raw/{raw}"));
    lines
}

#[cfg(test)]
mod tests {
    use super::plane_name_from_edit;

    #[test]
    fn a_space_survives_while_the_aircraft_name_is_typed() {
        let auto = "In air - Clean";
        assert_eq!(plane_name_from_edit("Strike ", auto, false), "Strike ");
        assert_eq!(
            plane_name_from_edit("Strike patrol", auto, false),
            "Strike patrol"
        );
        assert_eq!(
            plane_name_from_edit("Strike patrol ", auto, true),
            "Strike patrol"
        );
        assert_eq!(plane_name_from_edit(auto, auto, false), "");
        assert_eq!(plane_name_from_edit("  ", auto, false), "");
    }
}
