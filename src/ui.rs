//! # ui.rs — egui front-end for the IL-2 Group Generator
//!
//! The GUI entry point. Boots the eframe window, holds all UI state in
//! [`GroupGeneratorApp`], and routes the mode tabs (Template, Army
//! Generator, Mission Tasking, Airfield, Map). Fighter Pack and Exclusive
//! Activation are sections of Mission Tasking.
//! to their panels. The detached Help viewport lives in [`crate::help`]; this file
//! is otherwise the only egui code.
//!
//! Presentation only: no AST parsing and no group generation live here. This
//! file talks to the rest of the crate strictly through public APIs —
//! [`crate::parser`] loads files, [`crate::template`] / [`crate::pack`] /
//! [`crate::flights`] / [`crate::bombers`] / [`crate::recon`] /
//! [`crate::frontlines`] / [`crate::airfield`] / [`crate::airtask`] build them, and
//! [`crate::serialize`] writes them. Anything that needs the AST does so in
//! those modules, not here.
//!
//! ## Layout of this file
//! * `run()` — eframe bootstrap (window size, readable style).
//! * Mode enums: [`AppMode`], [`ReconSubmode`]. Map drawing types live in [`map`].
//! * Slot structs: [`BomberSlot`], [`ReconSlot`]. Map army slots live in [`map`].
//! * [`GroupGeneratorApp`] — all state plus `eframe::App::update`. Template
//!   Builder lives in [`builder`]; Map lives in [`map`]; Airfield lives in
//!   [`airfield`]. The other modes are still methods here (`recon_*`, `fighter_*`, …).
//! * Free functions — shared widgets and `save_with_sidecars` (writes the
//!   group file plus merged translation sidecars). Map UV/world conversions
//!   and Korea map drawing live in [`map`].
//!
//! ## Conventions
//! * World coordinates are game meters: X is north (up on the map), Z is
//!   east. The map image uses UV and the screen uses `Pos2`; convert only
//!   through the functions at the bottom of this file.
//! * Map undo/redo is one history in [`map`] (`MapHistory`): every change to
//!   the map's forces, drawings or AO becomes a step when the frame settles,
//!   so unit drags, drawings and Clears undo in the order they were made.
//! * `status` (`Status`) is the single bottom line: `Info`/`Warn` are soft
//!   placement notes (orange), `Error` is a hard failure.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, FontFamily, FontId, Layout, Pos2, Rect, RichText,
    Sense, Stroke, TextStyle, TextureHandle, Vec2,
};

use crate::aircraft::{
    AIRCRAFT_TYPES, COUNTRIES, default_skill, fighter_pack_filename, linked_fighter_pack_name,
};
use crate::airfield::AirfieldInfo;
use crate::airstart::{AirStartField, AirStartPlane, PlacedAirStart};
use crate::airtask::{self, AirOptions};
use crate::bombers::{
    BomberInput, BomberPlanInfo, MISSION_WINDOW_S, SUGGESTED_END_NAMES, SUGGESTED_TRIGGER_NAMES,
    extract_exclusive_plans, inspect_plan, link_bomber_plans_with, looks_like_exclusive_pack,
};
use crate::duplicate::apply_overrides;
use crate::flights::FlightConfig;
use crate::frontlines::{BATTLES, ImportedFighterPack, MapRefGroup, Season, timeline_index};
use crate::harvest::{DEFAULT_MISSIONS_DIR, GenWatcher, HarvestConfig};
use crate::help::{self, HelpTopic};
use crate::shell::{self, Severity};
use crate::terrain::HeightStore;
use crate::theme::{self, c};

/// Native file dialogs. Tests swap in `ui_tests::dialog`, which answers
/// from a queue of prepared paths instead of opening a window.
#[cfg(not(test))]
mod dialog {
    pub use rfd::FileDialog;
}
/// The clipboard's formatted text. Tests set it without a real clipboard.
#[cfg(not(test))]
mod clipboard {
    pub use crate::richpaste::clipboard_html as html;
}
#[cfg(test)]
use ui_tests::{clipboard, dialog};
#[cfg(test)]
#[path = "ui_tests.rs"]
mod ui_tests;

use crate::locale::{has_sidecars, merge_template_sidecars, write_sidecars};
use crate::mapclip::WorldAabb;
use crate::mapfighters::MapFighterLayout;
use crate::mapground::{GroundKind, MapGroundLayout};
use crate::mapshipping::MapShipLayout;
use crate::model_spec::{self, ModelClass};
use crate::pack::generate_pack;
use crate::parser::{parse_group_file, parse_il2_document};
use crate::recon::{
    ReconBuild, ReconInput, RestoreKind, SUGGESTED_ZONE_NAMES, TypeMix, UnitPlanInfo,
    allocate_copies, allocate_mix, apply_randomizer_typed, combine_placed_packs, generate_recon_ex,
    inspect_placed_pack, inspect_unit, looks_like_placed_pack, restore_always_on, wanted_winners,
};
use crate::serialize::serialize_group;
use crate::template::{
    AIR_ZONE_IN_M, AIR_ZONE_OUT_M, BringUp, CatalogUnit, PlaceLayout, TemplateSeat,
    UnitKind as CatalogKind, WAYPOINT_SPACING_M, ZoneCoalition, ZoneMix, bundled_catalog,
};
use crate::weapon_range::ArmyUnitKind;

/// Template Builder tab (`src/ui/builder.rs`). Map is `src/ui/map.rs`.
/// Airfield is `src/ui/airfield.rs`.
mod builder;
use builder::{TemplateSnapshot, TplSelect, default_template_seats};
#[cfg(test)]
use builder::TplSpecial;
mod map;
use map::{
    DrawnMark, GroundHit, KoreaMapLayer, MAP_TOOLS, MapArmySlot, MapDock,
    MapDrawingMode, ShipHit,
};
mod airfield;
mod cloud_preview;
mod mission;
mod scramble;
mod settings;
pub fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1400.0, 1280.0])
            .with_min_inner_size([1280.0, 800.0])
            .with_decorations(true),
        ..Default::default()
    };
    eframe::run_native(
        "IL-2 Group Generator",
        options,
        Box::new(|cc| {
            theme::apply(&cc.egui_ctx);
            let mut app = GroupGeneratorApp::default();
            app.load_settings();
            if app.settings_saved.is_empty() {
                app.settings_saved = app.settings_text();
            }
            app.mark_saved(AppMode::Template);
            app.mark_saved(AppMode::Map);
            app.release.start(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppMode {
    Template,
    Fighter,
    Exclusive,
    Recon,
    Airfield,
    Map,
    AirTasking,
    Mission,
    /// The Forces overview: units placed on the map.
    Forces,
    /// Folders the utility reads and exports to, and the harvester.
    Settings,
}

/// Status-slot index. Fighter Pack and Exclusive stay addressable after they
/// left the rail, so their lines are not stored on top of Template.
fn mode_slot(mode: AppMode) -> usize {
    match mode {
        AppMode::Template => 0,
        AppMode::Recon => 1,
        AppMode::Fighter => 2,
        AppMode::Exclusive => 3,
        AppMode::Airfield => 4,
        AppMode::Map => 5,
        AppMode::AirTasking => 6,
        AppMode::Mission => 7,
        AppMode::Forces => 8,
        AppMode::Settings => 9,
    }
}

/// Top-level rail items, in order. Ctrl 1–4 follow this list. The app opens
/// on the page that was up when it last closed (`view_key` in
/// `settings.ini`), Forces › Template the first time.
const MODES: [(AppMode, &str); 4] = [
    (AppMode::Map, "Map"),
    (AppMode::Forces, "Forces"),
    (AppMode::Mission, "Mission"),
    (AppMode::Settings, "Settings"),
];

/// One item of the navigation tree in the rail.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Map,
    Airfields,
    Forces,
    Template,
    Army,
    Library,
    Activation,
    Fighters,
    Mission,
    Objectives,
    Weather,
    Briefing,
    Settings,
}

/// The rail tree: page, label, depth. A child sits under the item above it
/// with a smaller depth. Every item is always shown.
const NAV: [(Page, &str, u8); 13] = [
    (Page::Map, "Map", 0),
    (Page::Airfields, "Airfields", 1),
    (Page::Forces, "Forces", 0),
    (Page::Template, "Template", 1),
    (Page::Army, "Army Generator", 2),
    (Page::Library, "Air Support Library", 2),
    (Page::Activation, "Activation", 3),
    (Page::Fighters, "Automatic Fighters", 1),
    (Page::Mission, "Mission", 0),
    (Page::Objectives, "Objectives", 1),
    (Page::Weather, "Weather", 1),
    (Page::Briefing, "Briefing", 1),
    (Page::Settings, "Settings", 0),
];

/// The Air Support Library page, or its Activation › Timer sub-mode (same
/// work mode: the sorties and when they may launch).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AirView {
    Library,
    Timer,
    /// Activation › Scramble: airbase scrambles and the shared cap.
    Scramble,
}

/// Activation's sub-modes: sorties on a launch timer, or exclusive plans.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ActivationView {
    Timer,
    Exclusive,
    Scramble,
}

/// Which part of Mission is on screen. All is the summary.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MissionView {
    All,
    Objectives,
    Weather,
    Briefing,
}

impl Page {
    fn mode(self) -> AppMode {
        match self {
            Page::Map => AppMode::Map,
            Page::Airfields => AppMode::Airfield,
            Page::Forces => AppMode::Forces,
            Page::Template => AppMode::Template,
            Page::Army => AppMode::Recon,
            Page::Library | Page::Activation => AppMode::AirTasking,
            Page::Fighters => AppMode::Fighter,
            Page::Mission | Page::Objectives | Page::Weather | Page::Briefing => AppMode::Mission,
            Page::Settings => AppMode::Settings,
        }
    }
}

/// Template Builder sub-mode: place the formation, or edit its orders.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TplView {
    Formation,
    Battle,
}

/// Where Template › Send to puts the template.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TplSend {
    /// A template card on Army Generator › New from templates.
    Army,
    /// A strike package open in Mission Tasking › Air Support Library.
    Missions,
    /// A ground group on Forces › Units.
    Units,
}

/// Template header menu. The name field is the file name the template is
/// kept under in the session library; empty uses `hint`.
fn tpl_send_menu(
    ui: &mut egui::Ui,
    name: &mut String,
    hint: &str,
    air: bool,
    ground: bool,
) -> Option<TplSend> {
    let mut pick = None;
    ui.menu_button("Send to ▾", |ui| {
        ui.set_min_width(240.0);
        ui.label(RichText::new("Name").small().color(c::NEUTRAL_700));
        ui.add(
            egui::TextEdit::singleline(name)
                .hint_text(hint)
                .desired_width(ui.available_width()),
        );
        ui.add_space(4.0);
        let row = |ui: &mut egui::Ui, enabled: bool, label: &str, tip: &str, off: &str| {
            ui.add_enabled(
                enabled,
                egui::Button::new(label).min_size(Vec2::new(ui.available_width(), 28.0)),
            )
            .on_hover_text(tip)
            .on_disabled_hover_text(off)
            .clicked()
        };
        if row(
            ui,
            ground,
            "→ Army Generator",
            "Add this template to Army Generator › New from templates.",
            "Army Generator takes ground units, ships and trains.",
        ) {
            pick = Some(TplSend::Army);
        }
        if row(
            ui,
            air,
            "→ Air Support Library",
            "Open this strike package in the Air Support Library to set its mission.",
            "Missions take aircraft. Add a plane with a Strike order.",
        ) {
            pick = Some(TplSend::Missions);
        }
        if row(
            ui,
            ground,
            "→ Forces › Units",
            "Place this group along the front with the other units.",
            "Units take ground units, ships and trains.",
        ) {
            pick = Some(TplSend::Units);
        }
        ui.add_space(2.0);
        ui.label(
            RichText::new("No file is saved. Use Export Group for a .Group file.")
                .small()
                .color(c::NEUTRAL_700),
        );
        if pick.is_some() {
            ui.close();
        }
    })
    .response
    .on_hover_text("Send this template to Army Generator, the Air Support Library or Forces without saving a file.");
    pick
}

/// Where sent templates and armies are written for this session, so the
/// pages that read groups from disk (Army Generator, the base map's
/// translation merge) find them. The user never has to pick a file.
fn session_library_dir() -> PathBuf {
    std::env::temp_dir()
        .join("IL2MissionUtility")
        .join(format!("Session library {}", std::process::id()))
}

/// A file name for `name` in the session library: path separators and other
/// characters Windows refuses become `_`.
fn library_path(name: &str) -> PathBuf {
    let clean: String = name
        .trim()
        .chars()
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            ch if ch.is_control() => '_',
            ch => ch,
        })
        .collect();
    let clean = clean.trim_end_matches(['.', ' ']).to_string();
    let stem = if clean.is_empty() { "Template".to_string() } else { clean };
    session_library_dir().join(format!("{stem}.Group"))
}

/// Writes `text` and the merged translation tables of `locale_paths` into
/// the session library as `name`. Returns the group path.
fn write_library_group(name: &str, text: &str, locale_paths: &[PathBuf]) -> Result<PathBuf, String> {
    let path = library_path(name);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| format!("Could not create {}: {err}", dir.display()))?;
    }
    std::fs::write(&path, text).map_err(|err| format!("Could not write {}: {err}", path.display()))?;
    let tables = merge_template_sidecars(locale_paths);
    write_sidecars(&path, &tables)?;
    Ok(path)
}

/// Airfields sub-mode: the fields in play, or the harvester and database.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AirfieldView {
    Fields,
    Scramble,
    Harvester,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReconSubmode {
    New,
    Rework,
}

/// A destructive action waiting for its confirmation dialog.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    ResetTemplate,
    ResetFighter,
    ResetAll,
    LoadTemplate,
    LoadBaseMap,
    /// Load mission over a mission with unsaved changes.
    LoadMission,
}

#[derive(Clone)]
struct BomberSlot {
    path: PathBuf,
    root: crate::ast::Il2Entity,
    info: BomberPlanInfo,
    selected_triggers: Vec<i32>,
    selected_completion: Option<i32>,
}

/// Shown at the top of the Air Tasking tab.
fn air_how_it_plays() -> String {
    format!(
        "{} Placed flights are layers on the map. Generate on the map writes them from those placements. Each following group on a base map waits {} s, so they do not share a server tick.",
        airtask::FIRING_HINT,
        crate::recon::WATERFALL_STEP_S
    )
}

struct FlightEstimate {
    /// Index in the map missions.
    index: usize,
    name: String,
    eastern: bool,
    secs: f64,
    /// Preference (1–10) when marks share a minute.
    chance: u32,
    runs: u32,
}

fn waypoint_kmh(group: &crate::ast::Il2Entity) -> f64 {
    let mut speed = None;
    group.for_each(&mut |entity| {
        if speed.is_none() && entity.block_type == "MCU_Waypoint" {
            if let Some(value) = entity
                .property("Speed")
                .and_then(|text| text.parse::<f64>().ok())
            {
                if value >= 1.0 {
                    speed = Some(value);
                }
            }
        }
    });
    speed.unwrap_or(100.0)
}

fn mission_flight_secs(mission: &map::PlacedMission) -> f64 {
    if crate::template::is_cap_group(&mission.root) && mission.cap_minutes > 0 {
        return f64::from(mission.cap_minutes.clamp(1, 180)) * 60.0;
    }
    let legs = [
        (
            (mission.start_x, mission.start_z),
            (mission.ip_x, mission.ip_z),
        ),
        (
            (mission.ip_x, mission.ip_z),
            (mission.target_x, mission.target_z),
        ),
        (
            (mission.target_x, mission.target_z),
            (mission.start_x, mission.start_z),
        ),
    ];
    let meters: f64 = legs.iter().map(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1)).sum();
    airtask::flight_secs(meters, waypoint_kmh(&mission.root))
}

fn flight_estimates(missions: &[map::PlacedMission]) -> Vec<FlightEstimate> {
    missions
        .iter()
        .enumerate()
        .filter(|(_, mission)| mission.air_task && mission.air_enabled)
        .map(|(index, mission)| FlightEstimate {
            index,
            name: mission.name.clone(),
            eastern: mission.eastern,
            secs: mission_flight_secs(mission),
            chance: mission.air_weight.max(1) as u32,
            runs: mission.air_runs.max(1),
        })
        .collect()
}

/// Timer mode: each included mission's marks after the launch gap pushes
/// close ones apart, the way Generate writes them. Same order as
/// `flight_estimates`.
fn timer_schedules(
    options: &AirOptions,
    missions: &[map::PlacedMission],
    flights: &[FlightEstimate],
) -> Vec<Vec<f64>> {
    airtask::dot_marks_by(
        &flights
            .iter()
            .map(|flight| {
                map::sortie_slots(options, &missions[flight.index])
                    .into_iter()
                    .map(|slot| airtask::slot_secs(options, slot))
                    .collect()
            })
            .collect::<Vec<_>>(),
        &airtask::dot_sides(
            options,
            &flights
                .iter()
                .map(|flight| !flight.eastern)
                .collect::<Vec<_>>(),
        ),
        &|t| options.launches_at(t),
    )
}

/// `text` cut to `max` characters with an ellipsis.
fn short_label(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

/// Chance that entry `i` is among `k` drawn one after another by weight,
/// without repeats (the in-game draw: a winner leaves, the rest draw again).
fn drawn_chance(weights: &[f64], i: usize, k: usize) -> f64 {
    if k == 0 || weights.is_empty() {
        return 0.0;
    }
    if k >= weights.len() {
        return 1.0;
    }
    let total: f64 = weights.iter().sum();
    if total <= 0.0 {
        return 0.0;
    }
    let mut p = weights[i] / total;
    for j in 0..weights.len() {
        if j == i {
            continue;
        }
        let rest: Vec<f64> = weights
            .iter()
            .enumerate()
            .filter(|(m, _)| *m != j)
            .map(|(_, w)| *w)
            .collect();
        let at = if i > j { i - 1 } else { i };
        p += weights[j] / total * drawn_chance(&rest, at, k - 1);
    }
    p
}

/// One time slot where several sorties of a side wait: who is in it, how
/// many launch, and each one's chance.
struct SlotDraw {
    slot: u32,
    eastern: bool,
    /// (mission, run, chance 0..1)
    members: Vec<(usize, usize, f64)>,
    launches: u32,
}

/// Every slot shared by more than one launch of a side, with the chances
/// from Preference and the slot's launch count.
fn slot_draws(options: &AirOptions, missions: &[map::PlacedMission]) -> Vec<SlotDraw> {
    let mut groups: Vec<SlotDraw> = Vec::new();
    for (i, mission) in missions.iter().enumerate() {
        if !mission.air_task || !mission.air_enabled {
            continue;
        }
        let eastern = mission.eastern && !options.dots_shared;
        for (run, slot) in map::sortie_slots(options, mission).into_iter().enumerate() {
            match groups.iter_mut().find(|g| g.slot == slot && g.eastern == eastern) {
                Some(g) => g.members.push((i, run, 1.0)),
                None => groups.push(SlotDraw {
                    slot,
                    eastern,
                    members: vec![(i, run, 1.0)],
                    launches: options.launches_in_slot(slot),
                }),
            }
        }
    }
    groups.retain(|g| g.members.len() > 1);
    for g in &mut groups {
        let draws = airtask::dot_draws(g.launches, g.members.len());
        let weights: Vec<f64> = g
            .members
            .iter()
            .map(|(i, _, _)| f64::from(missions[*i].air_weight.clamp(1, 10)))
            .collect();
        for k in 0..g.members.len() {
            g.members[k].2 = drawn_chance(&weights, k, draws);
        }
    }
    groups.sort_by_key(|g| (g.slot, g.eastern));
    groups
}

/// Launches that find their side full (row, run), and the (launch, back)
/// times of the ones that fly.
type SlotOccupancy = (std::collections::HashSet<(usize, usize)>, Vec<(f64, f64)>);

/// Which launches find their side full (they miss their slot), and the
/// (launch, back) times of the ones that fly, as the credits work in game.
fn slot_occupancy(
    options: &AirOptions,
    missions: &[map::PlacedMission],
    flights: &[FlightEstimate],
    schedules: &[Vec<f64>],
    draws: &[SlotDraw],
    slot_s: f64,
) -> SlotOccupancy {
    // Who is airborne when, for the side-full check (as the credits work).
    // A slot that draws k of its packages takes k places at most, for as
    // long as its longest flight (whichever wins); left-out sorties take none.
    let mut group_of: std::collections::HashMap<(usize, usize), usize> = Default::default();
    for (g, d) in draws.iter().enumerate() {
        if (airtask::dot_draws(d.launches, d.members.len())) < d.members.len() {
            for (m, run, _) in &d.members {
                group_of.insert((*m, *run), g);
            }
        }
    }
    let mut events: Vec<(f64, usize, usize)> = Vec::new();
    for (row, marks) in schedules.iter().enumerate() {
        if !missions[flights[row].index].air_enabled {
            continue;
        }
        for (run, mark) in marks.iter().enumerate() {
            events.push((*mark, row, run));
        }
    }
    events.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut misses: std::collections::HashSet<(usize, usize)> = Default::default();
    let mut airborne: Vec<(f64, bool)> = Vec::new();
    let mut flown: Vec<(f64, f64)> = Vec::new();
    let mut groups_done: std::collections::HashSet<usize> = Default::default();
    let row_of: std::collections::HashMap<usize, usize> =
        flights.iter().enumerate().map(|(row, f)| (f.index, row)).collect();
    for (time, row, run) in &events {
        airborne.retain(|(done, _)| *done > *time);
        let flight = &flights[*row];
        let room = |airborne: &Vec<(f64, bool)>| -> u32 {
            if options.one_at_a_time {
                1u32.saturating_sub(airborne.len() as u32)
            } else {
                let cap = if flight.eastern {
                    options.dprk_active
                } else {
                    options.nato_active
                };
                let out = airborne
                    .iter()
                    .filter(|(_, e)| *e == flight.eastern)
                    .count() as u32;
                cap.max(1).saturating_sub(out)
            }
        };
        if let Some(&g) = group_of.get(&(flight.index, *run)) {
            if !groups_done.insert(g) {
                continue;
            }
            let d = &draws[g];
            let take = (airtask::dot_draws(d.launches, d.members.len()) as u32).min(room(&airborne));
            if take == 0 {
                for (m, r, _) in &d.members {
                    if let Some(row) = row_of.get(m) {
                        misses.insert((*row, *r));
                    }
                }
                continue;
            }
            let longest = d
                .members
                .iter()
                .filter_map(|(m, _, _)| row_of.get(m).map(|row| flights[*row].secs))
                .fold(0.0, f64::max);
            for _ in 0..take {
                airborne.push((time + longest.max(slot_s.min(600.0)), flight.eastern));
            }
            flown.push((*time, time + longest));
            continue;
        }
        if room(&airborne) == 0 {
            misses.insert((*row, *run));
        } else {
            let back = time + flight.secs.max(slot_s.min(600.0));
            airborne.push((back, flight.eastern));
            flown.push((*time, time + flight.secs));
        }
    }
    (misses, flown)
}

/// One scramble row on the slot timeline: its label and side.
struct ScrambleRow {
    label: String,
    eastern: bool,
}

/// What the slot timeline did this frame.
#[derive(Default)]
struct SlotTimelineOut {
    /// A row or block was clicked: that mission.
    clicked: Option<usize>,
    /// A block was dragged to another slot.
    moved: bool,
    /// A slot's launch count was clicked: (slot, new count, 0 = all).
    launches: Option<(u32, u32)>,
    /// A slot's count was dragged: every launch in it moves (from, to).
    column: Option<(u32, u32)>,
}

/// Width of the name column on the slot timeline.
const SLOT_LABEL_W: f32 = 150.0;
/// Height of the launches-per-slot strip above the rows.
const SLOT_STRIP_H: f32 = 20.0;

/// The timer timeline: the mission split into time slots, one row per
/// sortie with a block for every firing in its slot (drag a block to move
/// it), and a row per side for airbase scrambles showing the windows they
/// may go up in. A block drawn hollow misses its slot: its side is full.
fn slot_timeline(
    ui: &mut egui::Ui,
    options: &AirOptions,
    missions: &mut [map::PlacedMission],
    selected: Option<usize>,
    scrambles: &[ScrambleRow],
    hold_s: f64,
) -> SlotTimelineOut {
    let mut out = SlotTimelineOut::default();
    let count = airtask::slot_count(options);
    let slot_s = airtask::slot_len_secs(options);
    let window_s = slot_s * f64::from(count);
    let flights = flight_estimates(missions);
    let schedules = timer_schedules(options, missions, &flights);
    let window_label = format!("{count} slots of {} min", options.slot_min);
    shell::section_title(ui, "Timeline", Some(&window_label));
    let rows = flights.len() + scrambles.len();
    let draws = slot_draws(options, missions);
    let chance: std::collections::HashMap<(usize, usize), f64> = draws
        .iter()
        .flat_map(|g| g.members.iter().map(|(i, run, p)| ((*i, *run), *p)))
        .collect();
    let height = 24.0 + SLOT_STRIP_H + rows.max(1) as f32 * TIMELINE_ROW + 22.0;
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(rect);
    let label = FontId::new(12.0, FontFamily::Proportional);
    let bold = FontId::new(12.0, theme::bold_family());
    let x0 = rect.left() + SLOT_LABEL_W;
    let x1 = rect.right() - 6.0;
    let top = rect.top() + 20.0 + SLOT_STRIP_H;
    let slot_w = (x1 - x0) / count as f32;
    let at = |secs: f64| x0 + ((secs / window_s).clamp(0.0, 1.0) as f32) * (x1 - x0);
    let slot_of = |x: f32| (((x - x0) / slot_w).floor().max(0.0) as u32).min(count - 1);
    let row_y = |row: usize| top + row as f32 * TIMELINE_ROW;
    // Slot grid and time labels (every 30 min, or every slot when sparse).
    let label_every = ((30 / options.slot_min.max(1)).max(1)) as usize;
    for k in 0..=count {
        let x = x0 + k as f32 * slot_w;
        let strong = (k as usize).is_multiple_of(label_every);
        painter.line_segment(
            [
                Pos2::new(x, top - 4.0),
                Pos2::new(x, top + rows.max(1) as f32 * TIMELINE_ROW),
            ],
            Stroke::new(
                1.0_f32,
                if strong {
                    c::NEUTRAL_700.linear_multiply(0.6)
                } else {
                    c::NEUTRAL_700.linear_multiply(0.2)
                },
            ),
        );
        if strong {
            painter.text(
                Pos2::new(x, rect.top() + 2.0),
                Align2::CENTER_TOP,
                mission_time(slot_s * k as f64),
                label.clone(),
                c::NEUTRAL_700,
            );
        }
    }
    // Launches per slot, shown where a slot holds more than one launch of a
    // side; a click cycles all → 1 → 2 … → all.
    let strip_y = rect.top() + 20.0;
    let mut shown: std::collections::HashSet<u32> = Default::default();
    for g in &draws {
        if !shown.insert(g.slot) {
            continue;
        }
        let most = draws
            .iter()
            .filter(|d| d.slot == g.slot)
            .map(|d| d.members.len() as u32)
            .max()
            .unwrap_or(1);
        let cell = Rect::from_min_max(
            Pos2::new(x0 + g.slot as f32 * slot_w + 1.0, strip_y),
            Pos2::new(x0 + (g.slot + 1) as f32 * slot_w - 1.0, strip_y + SLOT_STRIP_H - 2.0),
        );
        let resp = ui
            .interact(cell, ui.id().with(("slot_cap", g.slot)), Sense::click_and_drag())
            .on_hover_text(format!(
                "{} launches wait in this slot. Click to set how many of each side launch from it: all, or 1, 2 … picked by Preference. Drag to move the whole slot left or right.",
                draws
                    .iter()
                    .filter(|d| d.slot == g.slot)
                    .map(|d| d.members.len())
                    .sum::<usize>()
            ));
        let now = g.launches;
        let text = if now == 0 || now >= most {
            "all".to_string()
        } else {
            format!("{now} of {most}")
        };
        let fill = if resp.hovered() {
            c::ACCENT.linear_multiply(0.25)
        } else {
            c::NEUTRAL_700.linear_multiply(0.12)
        };
        painter.rect_filled(cell, 3.0, fill);
        painter.text(cell.center(), Align2::CENTER_CENTER, text, label.clone(), c::TEXT);
        if resp.dragged()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            // The whole column moves; the user may put it anywhere.
            let to = slot_of(pos.x);
            // Show where the column will land; it moves on release.
            let ghost = Rect::from_min_max(
                Pos2::new(x0 + to as f32 * slot_w + 1.0, strip_y),
                Pos2::new(x0 + (to + 1) as f32 * slot_w - 1.0, rect.bottom() - 20.0),
            );
            painter.rect_stroke(ghost, 3.0, Stroke::new(2.0_f32, c::ACCENT), egui::StrokeKind::Inside);
            ui.ctx().data_mut(|d| d.insert_temp(ui.id().with("slot_column_to"), to));
        }
        if resp.drag_stopped() {
            let to = ui
                .ctx()
                .data(|d| d.get_temp::<u32>(ui.id().with("slot_column_to")))
                .unwrap_or(g.slot);
            if to != g.slot {
                out.column = Some((g.slot, to));
            }
        }
        if resp.clicked() {
            let next = if now == 0 || now >= most {
                1
            } else if now + 1 >= most {
                0
            } else {
                now + 1
            };
            out.launches = Some((g.slot, next));
        }
    }
    let (misses, flown) = slot_occupancy(options, missions, &flights, &schedules, &draws, slot_s);
    // Every mark also rolls the overall launch chance.
    let overall = f64::from(overall_launch_pct(options)) / 100.0;
    let gold = Color32::from_rgba_unmultiplied(196, 148, 58, 90);
    let hover = response.hover_pos();
    for (row, flight) in flights.iter().enumerate() {
        let y = row_y(row);
        let band = Rect::from_min_max(Pos2::new(rect.left(), y), Pos2::new(x1, y + TIMELINE_ROW));
        let is_selected = selected == Some(flight.index);
        if is_selected {
            painter.rect_filled(band, 2.0, c::ACCENT.linear_multiply(0.15));
        } else if hover.is_some_and(|p| band.contains(p)) {
            painter.rect_filled(band, 2.0, c::ACCENT.linear_multiply(0.06));
        }
        let side = if flight.eastern { c::DPRK } else { c::NATO };
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left(), y + 6.0),
                Pos2::new(rect.left() + 4.0, y + 22.0),
            ),
            1.0,
            side,
        );
        let enabled = missions[flight.index].air_enabled;
        let name_resp = ui.interact(
            Rect::from_min_max(
                Pos2::new(rect.left(), y),
                Pos2::new(x0 - 2.0, y + TIMELINE_ROW),
            ),
            ui.id().with(("slot_row", flight.index)),
            Sense::click(),
        );
        if name_resp.clicked() {
            out.clicked = Some(flight.index);
        }
        let name = if flight.runs > 1 {
            format!("{} ×{}", flight.name, flight.runs)
        } else {
            flight.name.clone()
        };
        painter.text(
            Pos2::new(rect.left() + 8.0, y + TIMELINE_ROW / 2.0),
            Align2::LEFT_CENTER,
            short_label(&name, 22),
            if is_selected {
                bold.clone()
            } else {
                label.clone()
            },
            if enabled { c::TEXT } else { c::NEUTRAL_700 },
        );
        let marks = &schedules[row];
        // Route time behind each block, faint.
        for mark in marks {
            if flight.secs > 0.0 {
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(at(*mark), y + 11.0),
                        Pos2::new(at(mark + flight.secs), y + 17.0),
                    ),
                    1.0,
                    gold,
                );
            }
        }
        let mut slots = map::sortie_slots(options, &missions[flight.index]);
        // Past this slot the sortie would still be flying at match end.
        let last_ok = map::last_slot(options, &missions[flight.index]);
        if last_ok + 1 < count {
            let late = Rect::from_min_max(
                Pos2::new(x0 + (last_ok + 1) as f32 * slot_w, y + 2.0),
                Pos2::new(x1, y + TIMELINE_ROW - 2.0),
            );
            painter.rect_filled(late, 0.0, c::NEUTRAL_700.linear_multiply(0.08));
        }
        let mut moved = false;
        for (run, slot) in slots.clone().iter().enumerate() {
            let bx = x0 + *slot as f32 * slot_w;
            let block = Rect::from_min_max(
                Pos2::new(bx + 1.5, y + 4.0),
                Pos2::new(bx + slot_w.max(6.0) - 1.5, y + TIMELINE_ROW - 4.0),
            );
            let resp = ui
                .interact(
                    block,
                    ui.id().with(("slot_block", flight.index, run)),
                    Sense::click_and_drag(),
                )
                .on_hover_text(format!(
                    "{} · launch {} of {} at {}{}{}. Drag to another slot.",
                    flight.name,
                    run + 1,
                    slots.len(),
                    mission_time(marks.get(run).copied().unwrap_or(0.0)),
                    Some(chance.get(&(flight.index, run)).copied().unwrap_or(1.0) * overall)
                        .filter(|p| *p < 0.995)
                        .map(|p| format!(", {:.0}% chance to launch", p * 100.0))
                        .unwrap_or_default(),
                    if *slot > last_ok {
                        ". Still flying when the match ends"
                    } else {
                        ""
                    }
                ));
            if resp.clicked() || resp.drag_started() {
                out.clicked = Some(flight.index);
            }
            if resp.dragged()
                && let Some(pos) = resp.interact_pointer_pos()
            {
                let to = slot_of(pos.x);
                if to != *slot {
                    slots[run] = to;
                    moved = true;
                }
            }
            let missed = misses.contains(&(row, run));
            let p = chance.get(&(flight.index, run)).copied().unwrap_or(1.0) * overall;
            // Colour weight: a sure launch is solid, a 20% one faint.
            let strength = (0.2 + 0.8 * p as f32) * if is_selected { 1.0 } else { 0.8 };
            let fill = if !enabled {
                c::NEUTRAL_700.linear_multiply(0.3)
            } else {
                side.linear_multiply(strength)
            };
            if missed {
                painter.rect_stroke(
                    block,
                    3.0,
                    Stroke::new(2.0_f32, c::WARN),
                    egui::StrokeKind::Inside,
                );
            } else {
                painter.rect_filled(block, 3.0, fill);
            }
            if resp.hovered() || resp.dragged() {
                painter.rect_stroke(
                    block,
                    3.0,
                    Stroke::new(1.5_f32, c::ACCENT),
                    egui::StrokeKind::Outside,
                );
            }
            if slot_w >= 18.0 {
                let text = if p < 0.995 {
                    format!("{:.0}%", p * 100.0)
                } else {
                    format!("{}", run + 1)
                };
                painter.text(
                    block.center(),
                    Align2::CENTER_CENTER,
                    text,
                    label.clone(),
                    if missed { c::WARN_TEXT } else { Color32::WHITE },
                );
            }
        }
        if moved {
            missions[flight.index].air_slots = slots;
            out.moved = true;
        }
    }
    // Scrambles: open windows between the timed launches.
    let open = airtask::scramble_open_windows(&flown, hold_s, slot_s, window_s);
    for (k, row) in scrambles.iter().enumerate() {
        let y = row_y(flights.len() + k);
        let side = if row.eastern { c::DPRK } else { c::NATO };
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left(), y + 6.0),
                Pos2::new(rect.left() + 4.0, y + 22.0),
            ),
            1.0,
            side,
        );
        painter.text(
            Pos2::new(rect.left() + 8.0, y + TIMELINE_ROW / 2.0),
            Align2::LEFT_CENTER,
            short_label(&row.label, 22),
            label.clone(),
            c::TEXT,
        );
        for (a, b) in &open {
            let band = Rect::from_min_max(
                Pos2::new(at(*a) + 1.0, y + 7.0),
                Pos2::new(at(*b) - 1.0, y + TIMELINE_ROW - 7.0),
            );
            painter.rect_filled(band, 3.0, side.linear_multiply(0.25));
            painter.rect_stroke(
                band,
                3.0,
                Stroke::new(1.0_f32, side.linear_multiply(0.7)),
                egui::StrokeKind::Inside,
            );
        }
    }
    if rows == 0 {
        painter.text(
            Pos2::new(x0 + 6.0, top + TIMELINE_ROW / 2.0),
            Align2::LEFT_CENTER,
            "No sorties included yet.",
            label.clone(),
            c::NEUTRAL_700,
        );
    }
    let missed = misses.len();
    let caption = if missed > 0 {
        format!(
            "{missed} launch(es) outlined in amber miss their slot: that side is full (Active at Once)."
        )
    } else if scrambles.is_empty() {
        "Drag a block to another slot. Several sorties can share a slot; they launch 30 s apart."
            .to_string()
    } else {
        "Drag a block to another slot. Shaded scramble windows are when a scramble may go up."
            .to_string()
    };
    painter.text(
        Pos2::new(x0, rect.bottom() - 2.0),
        Align2::LEFT_BOTTOM,
        caption,
        label,
        if missed > 0 {
            c::WARN_TEXT
        } else {
            c::NEUTRAL_700
        },
    );
    out
}

/// Mission time for the slot timeline: "1 min", "30 min", "1 h", "2 h 50".
fn mission_time(secs: f64) -> String {
    let total = (secs / 60.0).round().max(0.0) as u64;
    match (total / 60, total % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m:02}"),
    }
}

/// Skip a turn and Launch chance both roll at a mark; this is the chance
/// that a mark launches anything, as one percent.
fn overall_launch_pct(options: &AirOptions) -> u32 {
    let skip = options.quiet_pct.min(100);
    let launch = options.zone_chance_pct.min(100);
    ((100 - skip) * launch + 50) / 100
}

fn launch_chance_note(pct: u32) -> String {
    match pct {
        0 => "No mark launches anything.".into(),
        100 => "Every mark launches a sortie, if one is free.".into(),
        p => format!(
            "About {} marks in 10 launch a sortie.",
            (p as f32 / 10.0).round() as u32
        ),
    }
}

/// Mission indices sharing each mark, the way Generate groups them: on a
/// timer each sortie has its own marks and only marks on the same minute
/// share a draw; with a check zone every mark is one draw among all of them.
fn shared_marks(options: &AirOptions, missions: &[map::PlacedMission]) -> Vec<(f64, Vec<usize>)> {
    let included: Vec<usize> = (0..missions.len())
        .filter(|&i| missions[i].air_task && missions[i].air_enabled)
        .collect();
    let mut buckets: Vec<(f64, Vec<usize>)> = Vec::new();
    if options.trigger == airtask::AirTrigger::Zone {
        let mut spacing = options.clone();
        spacing.launches = 0;
        spacing.spread = airtask::AirSpread::Even;
        for mark in airtask::schedule_secs(&spacing) {
            buckets.push((mark, included.clone()));
        }
        return buckets;
    }
    let flights = flight_estimates(missions);
    let staggered = timer_schedules(options, missions, &flights);
    for (row, flight) in flights.iter().enumerate() {
        let i = flight.index;
        for &mark in &staggered[row] {
            if let Some((_, members)) = buckets.iter_mut().find(|(t, members)| {
                (*t - mark).abs() < 0.5
                    && (options.dots_shared || missions[members[0]].eastern == missions[i].eastern)
            }) {
                if !members.contains(&i) {
                    members.push(i);
                }
            } else {
                buckets.push((mark, vec![i]));
            }
        }
    }
    buckets
}

/// What the preference of mission `i` actually does, in plain words.
fn preference_note(options: &AirOptions, missions: &[map::PlacedMission], i: usize) -> String {
    let Some(mission) = missions.get(i) else {
        return String::new();
    };
    if !mission.air_enabled {
        return "Left out of the mission, so it is never picked.".into();
    }
    let weight = |k: usize| missions[k].air_weight.clamp(1, 10) as u32;
    let buckets = shared_marks(options, missions);
    let mine: Vec<&Vec<usize>> = buckets
        .iter()
        .filter(|(_, members)| members.contains(&i))
        .map(|(_, members)| members)
        .collect();
    let shared: Vec<u32> = mine
        .iter()
        .filter(|members| members.len() > 1)
        .map(|members| {
            let total: u32 = members.iter().map(|&k| weight(k)).sum();
            (100 * weight(i) + total / 2) / total.max(1)
        })
        .collect();
    if shared.is_empty() {
        let which = if mine.len() == 1 {
            "Its mark does not share a minute with another mission".to_string()
        } else {
            format!("None of its {} marks share a minute with another mission", mine.len())
        };
        return format!("{which}, so it never has to be picked. Preference changes nothing for it.");
    }
    let lo = shared.iter().copied().min().unwrap_or(0);
    let hi = shared.iter().copied().max().unwrap_or(0);
    let odds = if lo == hi {
        format!("{lo}%")
    } else {
        format!("{lo}–{hi}%")
    };
    let which = if shared.len() == mine.len() {
        if mine.len() == 1 {
            "Its mark shares a minute with other missions.".to_string()
        } else {
            format!("All {} of its marks share a minute with other missions.", mine.len())
        }
    } else {
        format!(
            "{} of its {} marks share a minute with other missions.",
            shared.len(),
            mine.len()
        )
    };
    if options.dot_slots >= 2 {
        return format!(
            "{which} Up to {} fly from a shared dot; this one is drawn first {odds} of the time.",
            options.dot_slots
        );
    }
    format!("{which} Only one flies at a shared mark: this one {odds} of the time.")
}

/// What Preference does for mission `i` on the slot timeline: in each slot
/// it shares, its chance to be picked.
fn slot_preference_note(options: &AirOptions, missions: &[map::PlacedMission], i: usize) -> String {
    if !missions.get(i).is_some_and(|m| m.air_enabled) {
        return "Left out of the mission, so it is never picked.".into();
    }
    let draws = slot_draws(options, missions);
    let mut parts: Vec<String> = Vec::new();
    let mut sure = 0;
    for g in &draws {
        for (m, _, p) in &g.members {
            if *m != i {
                continue;
            }
            if *p >= 0.995 {
                sure += 1;
            } else {
                parts.push(format!(
                    "{} {:.0}%",
                    mission_time(airtask::slot_secs(options, g.slot)),
                    p * 100.0
                ));
            }
        }
    }
    if parts.is_empty() {
        return if sure > 0 {
            "It shares a slot, but every launch there flies, so Preference changes nothing. Click the slot's number above the timeline to launch fewer.".into()
        } else {
            "It has a slot to itself, so it always launches. Preference only matters when sorties share a slot that launches fewer than it holds.".into()
        };
    }
    format!(
        "Chance to be picked in its shared slots: {}. Higher preference wins more often (10 against 5 twice as often).",
        parts.join(", ")
    )
}

/// The mission window. Gold bars are route time. Marks are the launch attempts;
/// a dot several missions share reads "1 of N" (and the selected mission's
/// odds there), or "k of N" with k launch slots per dot. The selected
/// mission's bar and marks are highlighted; clicking a bar returns its
/// mission index.
/// Height of one sortie row on the timeline: the 28 px minimum click target.
const TIMELINE_ROW: f32 = 28.0;

fn task_timeline(
    ui: &mut egui::Ui,
    options: &AirOptions,
    _zone_plans: usize,
    missions: &[map::PlacedMission],
    selected: Option<usize>,
) -> Option<usize> {
    let check_zone = options.trigger == airtask::AirTrigger::Zone;
    let flights = flight_estimates(missions);
    let window_s = options.window_secs().max(60.0);
    let window_label = if options.window_min >= 60 && options.window_min % 60 == 0 {
        format!("{} h", options.window_min / 60)
    } else {
        format!("{} min", options.window_min)
    };
    shell::section_title(ui, "Timeline", Some(&window_label));
    let rows = flights.len().max(1) as f32;
    let height = 20.0 + rows * TIMELINE_ROW + if check_zone { 52.0 } else { 40.0 };
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    let painter = ui.painter_at(rect);
    let label = FontId::new(12.0, FontFamily::Proportional);
    let bold = FontId::new(12.0, theme::bold_family());
    let hover = response.hover_pos();
    let mut hovered_row: Option<usize> = None;
    let x0 = rect.left() + 8.0;
    let x1 = rect.right() - 8.0;
    let baseline = rect.top() + 8.0 + rows * TIMELINE_ROW;
    let at = |secs: f64| {
        let t = (secs / window_s).clamp(0.0, 1.0) as f32;
        x0 + (x1 - x0) * t
    };
    let mut spacing = options.clone();
    spacing.launches = 0;
    spacing.spread = airtask::AirSpread::Even;
    let grid = airtask::schedule_secs(&spacing);
    let schedules: Vec<Vec<f64>> = if check_zone {
        flights.iter().map(|_| grid.clone()).collect()
    } else {
        timer_schedules(options, missions, &flights)
    };
    let gold = Color32::from_rgba_unmultiplied(196, 148, 58, 110);
    let mut past_window = false;
    let mut intervals: Vec<(f64, f64, u32)> = Vec::new();
    for (row, flight) in flights.iter().enumerate() {
        let start = schedules
            .get(row)
            .and_then(|marks| marks.first().copied())
            .unwrap_or(0.0);
        if flight.secs <= 0.0 {
            continue;
        }
        // Bar 14 px high in the middle of its 28 px row.
        let y = rect.top() + 4.0 + row as f32 * TIMELINE_ROW + 7.0;
        let end = start + flight.secs;
        if end > window_s {
            past_window = true;
        }
        intervals.push((start, end, flight.chance));
        let bar = Rect::from_min_max(Pos2::new(at(start), y), Pos2::new(at(end), y + 14.0));
        // The whole row is the click target, so a short bar is easy to hit.
        let row_band = Rect::from_min_max(Pos2::new(x0, y - 7.0), Pos2::new(x1, y + 21.0));
        let is_selected = selected == Some(flight.index);
        if hover.is_some_and(|pos| row_band.contains(pos)) {
            hovered_row = Some(row);
            painter.rect_filled(row_band, 2.0, c::ACCENT.linear_multiply(0.08));
        }
        if is_selected {
            painter.rect_filled(row_band, 2.0, c::ACCENT.linear_multiply(0.18));
        }
        let fill = if is_selected {
            Color32::from_rgba_unmultiplied(196, 148, 58, 230)
        } else {
            gold
        };
        painter.rect_filled(bar, 2.0, fill);
        if is_selected {
            painter.rect_stroke(
                bar.expand(1.0),
                2.0,
                Stroke::new(1.5_f32, c::ACCENT),
                egui::StrokeKind::Outside,
            );
        }
        let side = if flight.eastern { c::DPRK } else { c::NATO };
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(bar.left(), y),
                Pos2::new(bar.left() + 4.0, y + 14.0),
            ),
            1.0,
            side,
        );
        let minutes = (flight.secs / 60.0).round() as u32;
        painter.text(
            Pos2::new(bar.left() + 6.0, y + 7.0),
            Align2::LEFT_CENTER,
            format!("{} {minutes} min", flight.name),
            if is_selected { bold.clone() } else { label.clone() },
            c::TEXT,
        );
        // A route that runs past the window: an amber end cap and how far.
        if end > window_s {
            let over = ((end - window_s) / 60.0).ceil() as u32;
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x1 - 4.0, y), Pos2::new(x1, y + 14.0)),
                1.0,
                c::WARN,
            );
            painter.text(
                Pos2::new(x1 - 8.0, y + 7.0),
                Align2::RIGHT_CENTER,
                format!("+{over} min past"),
                label.clone(),
                c::WARN_TEXT,
            );
        }
    }
    painter.line_segment(
        [Pos2::new(x0, baseline), Pos2::new(x1, baseline)],
        Stroke::new(2.0_f32, c::NEUTRAL_700),
    );
    if check_zone {
        let open = options.zone_open_secs();
        for mark in &grid {
            let band = Rect::from_min_max(
                Pos2::new(at(*mark), baseline + 4.0),
                Pos2::new(at(mark + open), baseline + 12.0),
            );
            painter.rect_filled(band, 2.0, c::ACCENT.linear_multiply(0.35));
        }
    }
    let mut events: Vec<(f64, usize, bool)> = Vec::new();
    for (index, marks) in schedules.iter().enumerate() {
        let eastern = flights.get(index).is_some_and(|flight| flight.eastern);
        for mark in marks {
            events.push((*mark, index, eastern));
        }
    }
    events.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut airborne: Vec<(f64, bool)> = Vec::new();
    let mut cursor = 0;
    while cursor < events.len() {
        let time = events[cursor].0;
        let mut group = Vec::new();
        while cursor < events.len() && (events[cursor].0 - time).abs() < 0.5 {
            group.push(events[cursor]);
            cursor += 1;
        }
        airborne.retain(|(done, _)| *done > time);
        if group.len() > 1 {
            // A shared dot: `draws` of these fly, picked by preference.
            let draws = airtask::dot_draws(options.dot_slots, group.len());
            let total: u32 = group
                .iter()
                .filter_map(|(_, index, _)| flights.get(*index))
                .map(|flight| flight.chance.clamp(1, 10))
                .sum();
            let mine = group.iter().find_map(|(_, index, _)| {
                flights
                    .get(*index)
                    .filter(|flight| selected == Some(flight.index))
            });
            let text = match mine {
                Some(flight) if draws == 1 => format!(
                    "1 of {} · {}%",
                    group.len(),
                    (100 * flight.chance.clamp(1, 10) + total / 2) / total.max(1)
                ),
                _ => format!("{draws} of {}", group.len()),
            };
            painter.text(
                Pos2::new(at(time), baseline - 8.0),
                Align2::CENTER_BOTTOM,
                text,
                label.clone(),
                c::TEXT,
            );
        }
        let nato_out = airborne.iter().filter(|(_, eastern)| !eastern).count() as u32;
        let dprk_out = airborne.iter().filter(|(_, eastern)| *eastern).count() as u32;
        for (offset, (_, index, eastern)) in group.iter().enumerate() {
            let pos = Pos2::new(at(time), baseline);
            let side = if *eastern { c::DPRK } else { c::NATO };
            let mine = flights
                .get(*index)
                .is_some_and(|flight| selected == Some(flight.index));
            if mine {
                // The selected mission's marks: a ring and a tick up to its row.
                painter.circle_stroke(pos, 7.5, Stroke::new(2.0_f32, c::ACCENT));
                let row_y = rect.top() + 4.0 + *index as f32 * TIMELINE_ROW + 21.0;
                painter.line_segment(
                    [Pos2::new(pos.x, row_y), Pos2::new(pos.x, pos.y - 7.5)],
                    Stroke::new(1.0_f32, c::ACCENT.linear_multiply(0.6)),
                );
            }
            let side_full = if !options.launch_while_active {
                !airborne.is_empty()
            } else if *eastern {
                dprk_out >= options.dprk_active.max(1)
            } else {
                nato_out >= options.nato_active.max(1)
            };
            let launches = !side_full && offset == 0;
            if launches {
                painter.circle_filled(pos, 4.0, side);
                let duration = flights.get(*index).map(|flight| flight.secs).unwrap_or(0.0);
                if duration > 0.0 {
                    airborne.push((time + duration, *eastern));
                }
            } else {
                painter.circle_stroke(pos, 4.0, Stroke::new(1.5_f32, side));
            }
        }
    }
    let magazine: u32 = flights.iter().map(|flight| flight.runs.max(1)).sum();
    let open_note = if !check_zone {
        if flights.is_empty() {
            "Each sortie keeps its own marks.".to_string()
        } else {
            format!("{magazine} flights in the magazine.")
        }
    } else if options.zone_open_min == 0 {
        "The area stays open until the next mark.".to_string()
    } else {
        format!("The area stays open {} min.", options.zone_open_min)
    };
    let mut caption = open_note;
    if past_window {
        caption = format!("{caption} A route runs past this window.");
    }
    painter.text(
        Pos2::new(x1, rect.bottom() - 2.0),
        Align2::RIGHT_BOTTOM,
        caption,
        label,
        c::NEUTRAL_700,
    );
    let row_flight = hovered_row.and_then(|row| flights.get(row));
    if let Some(flight) = row_flight {
        let firings = flight.runs.max(1);
        response.clone().on_hover_text(format!(
            "{} · {} min route · {firings} firing{} · click to select",
            flight.name,
            (flight.secs / 60.0).round() as u32,
            if firings == 1 { "" } else { "s" }
        ));
    }
    if response.clicked() {
        return row_flight.map(|flight| flight.index);
    }
    None
}

/// (label, what changes in the mission). No MCU names.
const AIR_CONTROLS: &[(&str, &str)] = &[
    (
        "First wait, minutes",
        "How long after the mission starts before the first mark. 0 means the first sortie can start immediately.",
    ),
    (
        "Minutes between tries",
        "How long after one mark before the next. A sortie waits for the next mark instead of starting the moment the previous flight ends.",
    ),
    (
        "Overall launch chance, percent",
        "At each mark, the chance that a sortie launches at all. 100 launches at every mark, 60 at about 3 marks in 5. This one number replaces the old Skip a turn and Launch chance, which multiplied each other.",
    ),
    (
        "Sorties per side",
        "Check zone mode. How many sorties NATO can have in the air, and how many DPRK can, before that side waits. 1 keeps one per side.",
    ),
    (
        "Extra minutes on target",
        "Check zone mode. How long a sortie keeps the mission window from ending it early. 0 leaves the flight on its own plan.",
    ),
    (
        "Preference",
        "1 to 10. Only matters when this mission's dot is shared with other missions of its side and Launches per dot is lower than how many share it: then the ones that fly are picked by preference. 10 against 5 is picked twice as often. The line under the slider shows the real odds.",
    ),
    (
        "Scheduled launches",
        "How many times this sortie fires. Generate builds that many flights on this path. The wait, the minutes between, and the mission length cap how many fit.",
    ),
    (
        "Mission length, minutes",
        "How long the package runs. 180 is 3 hours. Raise it when a route runs past the window.",
    ),
    (
        "Zone stays open, minutes",
        "How long the area stays hot after a mark. 0 means until the next mark.",
    ),
    (
        "Out at once",
        "How many different sorties can be out together. A mark is missed once this many are already out.",
    ),
    (
        "NATO",
        "How many NATO sorties can be out at the same time. 1 keeps a single NATO flight up.",
    ),
    (
        "DPRK",
        "How many DPRK sorties can be out at the same time. 1 keeps a single DPRK flight up.",
    ),
    (
        "Shift, minutes",
        "How long this CAP stays out. The gold bar on the timeline is this long. The patrol heads home when it ends.",
    ),
    (
        "Altitude, metres",
        "How high the flight goes. A CAP's aircraft and patrol points all fly this height. A strike moves up or down as a whole: escorts and bomber boxes keep their spacing, no aircraft goes above its ceiling, and aircraft starting on the ground stay there. The attack run itself is flown at the height the AI picks.",
    ),
    (
        "Bump, first slot",
        "Slides all of this sortie's launches along the timeline together, keeping their spacing. The number is the slot its first launch is in (0 = the first slot, which launches 1 minute in).",
    ),
    (
        "Launches per slot (0 = all)",
        "When several sorties of one side share a time slot, how many of them launch, 30 s apart, picked by Preference. 0 launches every one. A slot can have its own number: click it above the timeline.",
    ),
    (
        "Time slot, minutes",
        "The mission is cut into slots this long (10 min: 18 slots in 3 hours). A sortie placed in a slot launches at the slot's start; several in one slot launch 30 s apart.",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnitKind {
    Ship,
    Armor,
    Supply,
    Artillery,
    Infantry,
    Train,
    AntiAir,
}

impl UnitKind {
    const ALL: [Self; 7] = [
        Self::Ship,
        Self::Armor,
        Self::Supply,
        Self::Artillery,
        Self::Infantry,
        Self::Train,
        Self::AntiAir,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Ship => "Ship",
            Self::Armor => "Armor",
            Self::Supply => "Supply",
            Self::Artillery => "Artillery",
            Self::Infantry => "Infantry",
            Self::Train => "Train",
            Self::AntiAir => "AA",
        }
    }

    fn terrain_hint(self) -> &'static str {
        match self {
            Self::Ship => "water",
            Self::Train => "railroad",
            Self::Infantry => "dry land",
            Self::AntiAir => "clearing around a target",
            Self::Armor | Self::Supply | Self::Artillery => "open ground or road column",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Ship => 0,
            Self::Armor => 1,
            Self::Supply => 2,
            Self::Artillery => 3,
            Self::Infantry => 4,
            Self::Train => 5,
            Self::AntiAir => 6,
        }
    }

    fn hover(self) -> String {
        format!("{} ({})", self.label(), self.terrain_hint())
    }

    fn from_army(kind: ArmyUnitKind) -> Self {
        match kind {
            ArmyUnitKind::Ship => Self::Ship,
            ArmyUnitKind::Armor => Self::Armor,
            ArmyUnitKind::Supply => Self::Supply,
            ArmyUnitKind::Artillery | ArmyUnitKind::MobileArtillery => Self::Artillery,
            ArmyUnitKind::Infantry => Self::Infantry,
            ArmyUnitKind::Train => Self::Train,
            ArmyUnitKind::AntiAir => Self::AntiAir,
        }
    }

    fn ground(self) -> Option<GroundKind> {
        match self {
            Self::Ship => None,
            Self::Armor => Some(GroundKind::Armor),
            Self::Supply => Some(GroundKind::Supply),
            Self::Artillery => Some(GroundKind::Artillery),
            Self::Infantry => Some(GroundKind::Infantry),
            Self::Train => Some(GroundKind::Train),
            Self::AntiAir => Some(GroundKind::AntiAir),
        }
    }
}

#[derive(Clone)]
struct ReconSlot {
    path: PathBuf,
    info: UnitPlanInfo,
    kind: UnitKind,
    selected_triggers: Vec<i32>,
    influence: u32,
    restore_start: String,
    /// Copies already on the map (Rework only).
    detected: Option<usize>,
    /// Packs that contributed this type, with per-file counts (Rework only).
    sources: Vec<(PathBuf, usize)>,
}

struct GroupGeneratorApp {
    mode: AppMode,
    /// The mission on the Mission tab and its type.
    mission: crate::mission::MissionWork,
    custom_path: Option<PathBuf>,
    linked_groups: u32,
    flight_count: u32,
    max_in_flight: u32,
    type_enabled: Vec<bool>,
    type_skill: Vec<i32>,
    country: i32,
    cooldown: f32,
    reinforcement: f32,
    delete_orders: f32,
    altitude_min: f32,
    altitude_max: f32,
    bomber_slots: Vec<BomberSlot>,
    bomber_keep_positions: bool,
    /// What a new strike jumps to, and what Shift-drag snaps onto.
    map_strike_focus: map::StrikeFocus,
    /// Plan shown in the Exclusive Activation center.
    bomber_selected: Option<usize>,
    /// The generated Exclusive Activation pack whose plans were added (header "Editing {stem}").
    bomber_loaded_path: Option<PathBuf>,
    /// Sortie selected in `map_missions` on the Mission Tasking roster.
    air_selected: Option<usize>,
    /// Library or template package open in the center, not placed yet.
    air_draft: Option<map::AirPackageDraft>,
    /// Package files chosen together that wait their turn in the Library.
    air_queue: VecDeque<PathBuf>,
    /// How many files were chosen with the queue, for "Package k of N".
    air_queue_total: usize,
    /// The copy made by Duplicate and retarget, while its target is picked.
    /// Esc removes it.
    retarget_copy: Option<usize>,
    /// Map click that aims the package open in Mission Tasking.
    target_pick: Option<map::TargetPick>,
    /// Last target lists for the package in the center.
    package_target_cache: std::cell::RefCell<Option<map::PackageHitCache>>,
    air_options: AirOptions,
    /// Air Support Library or Activation › Timer.
    air_view: AirView,
    /// Activation's sub-mode last shown (Timer opens first).
    activation_view: ActivationView,
    /// Exclusive plans go into the base map only after Send to Forces.
    bomber_in_forces: bool,
    /// Part of Mission on screen (all, package, weather, briefing).
    mission_view: MissionView,
    tpl_view: TplView,
    airfield_view: AirfieldView,
    /// Name a Template is sent under (Send to › Army Generator / Missions / Units).
    tpl_send_name: String,
    /// How many seats "Add to Template" adds at once.
    tpl_add_count: u32,
    /// Automatic Fighters: per-flight edits from the pack preview.
    fighter_overrides: Vec<crate::flights::FlightOverride>,
    /// Settings: folders Template, Army Generator and the Air Support
    /// Library list and export to. Airfields uses `harvest_db_dir`.
    tpl_folder: String,
    army_folder: String,
    library_folder: String,
    /// `settings_text` as last written, so Settings saves only on a change.
    settings_saved: String,
    /// `view_key` as last written to `settings.ini`. The app reopens on that
    /// page; `None` until the file was read or written.
    view_saved: Option<&'static str>,
    /// `settings.ini` exists but could not be read: the page is not written
    /// over it.
    settings_unreadable: bool,
    /// This copy's version against the latest GitHub release (`release.rs`).
    /// Checked once at startup; Settings › Version can check again.
    release: crate::release::ReleaseCheck,
    /// Folder listings and when they were read.
    folder_cache: std::cell::RefCell<HashMap<PathBuf, (std::time::Instant, Vec<PathBuf>)>>,
    /// A file picked from the Templates folder list, waiting for Load.
    tpl_pending_load: Option<PathBuf>,
    recon_submode: ReconSubmode,
    recon_slots: Vec<ReconSlot>,
    recon_rework: Vec<ReconSlot>,
    recon_total: u32,
    recon_percent: u32,
    recon_keep_positions: bool,
    recon_import_kind: UnitKind,
    /// Eastern (red) vs NATO (teal) icons on the Army Generator page.
    recon_eastern: bool,
    recon_group_delay_ms: u32,
    recon_start_delay_s: u32,
    recon_strip_randomizer: bool,
    airfield_path: Option<PathBuf>,
    airfield_root: Option<crate::ast::Il2Entity>,
    airfield_info: Option<AirfieldInfo>,
    airfield_western: bool,
    /// Planes for a harvested airfield. Separate from `air_starts`.
    field_spawn_nato: bool,
    field_planes: Vec<AirStartPlane>,
    /// Aircraft copied from one airfield, ready to paste onto another.
    plane_clip: Vec<AirStartPlane>,
    /// Fake-field air starts edited on the Airfield tab and placed on the map.
    air_starts: Vec<AirStartField>,
    air_start_edit: usize,
    /// Set while the center editor is a placed air start, not a bank template.
    /// Each placement keeps its own aircraft.
    air_start_placed: Option<usize>,
    placed_air_starts: Vec<PlacedAirStart>,
    /// Bank index while the map tool is placing an air start.
    air_start_place: Option<usize>,
    air_start_drag: Option<usize>,
    air_start_heading_drag: Option<usize>,
    /// Strike groups loaded for the Forces **Missions** section.
    map_mission_bank: Vec<map::MissionTemplate>,
    /// Strikes dropped on the map. Each keeps its target, IP, and start.
    map_missions: Vec<map::PlacedMission>,
    /// Attack-flag notes for the tasking list. Rebuilt when the missions or
    /// the units they can aim at change, not on every frame.
    mission_notes: Vec<Vec<String>>,
    mission_notes_stamp: u64,
    /// Bank index while the map tool is placing a mission.
    mission_place: Option<usize>,
    mission_drag: Option<(usize, map::MissionHandle)>,
    /// Snap targets for this drag. Filled on the first frame Shift is held.
    mission_snap: Vec<map::StrikeObjective>,
    /// Last Snap target scan for this AO. The next Add or Shift-drag reuses it.
    map_target_cache: std::cell::RefCell<Option<map::TargetScan>>,
    air_start_tex_nato: Option<TextureHandle>,
    air_start_tex_east: Option<TextureHandle>,
    /// `assets/NATO_Strike.svg` / `Eastern_Strike.svg`, as drawn.
    strike_tex_nato: Option<TextureHandle>,
    strike_tex_east: Option<TextureHandle>,
    harvest_missions_dir: String,
    harvest_db_dir: String,
    harvest_cfg: HarvestConfig,
    /// `Some` while "Watch for new airfields" is on.
    harvest_watcher: Option<GenWatcher>,
    /// Newest first.
    harvest_log: Vec<String>,
    front_year: u16,
    front_season: Season,
    front_t: f32,
    front_aabb: WorldAabb,
    /// While set, dragging empty map does not redraw `front_aabb`, and Reset AO is off.
    /// Load base map can still restore a saved box.
    ao_locked: bool,
    /// The main front stays put while the date changes. Salients are not locked.
    front_locked: bool,
    /// Slider value the dated front was locked at. `None` when the lock holds a drawn line.
    locked_front_t: Option<f32>,
    /// The main front stroke is hidden. Salients still use `cleared_base`.
    front_cleared: bool,
    /// Front the salients were drawn against, kept after Clear front.
    cleared_base: Vec<(f64, f64)>,
    map_drag_uv: Option<Pos2>,
    /// The AO box at the start of an unlocked empty-map drag, so release can undo it.
    ao_drag_before: Option<WorldAabb>,
    map_lo_tex: Option<TextureHandle>,
    map_hi_tex: Option<TextureHandle>,
    map_rx: Option<std::sync::mpsc::Receiver<KoreaMapLayer>>,
    /// Sender for the JPEG fallback. Unused when the lod0 overview is present.
    map_tx: Option<std::sync::mpsc::Sender<KoreaMapLayer>>,
    /// The 15 MB map JPEG has been asked for. That happens only after a zoom,
    /// and only when the lod0 overview is missing.
    map_hi_started: bool,
    /// Lod0 index has been looked for. Tiles load as the view needs them.
    overview_map_tried: bool,
    overview_map_on: bool,
    overview_tex: HashMap<(i32, i32), TextureHandle>,
    overview_miss: std::collections::HashSet<(i32, i32)>,
    overview_inflight: std::collections::HashSet<(i32, i32)>,
    /// Lod0 extents picture for the opening scale. The PNG is decoded on a worker.
    overview_extents: Option<crate::editormap::OverviewExtents>,
    overview_extents_tex: Option<TextureHandle>,
    overview_extents_rx: Option<std::sync::mpsc::Receiver<Option<ColorImage>>>,
    /// Editor-tile index has been looked for. Textures load as the view needs them.
    editor_map_tried: bool,
    editor_map_on: bool,
    /// Settings › Map photos: where the editor map photographs are (empty =
    /// `References\MapCapture` in the working folder or next to the exe).
    map_photos_folder: String,
    /// The zoom-limit note has been shown once on the Map page.
    map_zoom_cap_noted: bool,
    editor_tex: HashMap<(i32, i32), TextureHandle>,
    editor_miss: std::collections::HashSet<(i32, i32)>,
    /// Close-up tiles decode on a worker. The UI only uploads a finished one.
    editor_tx: Option<std::sync::mpsc::SyncSender<map::EditorTileMsg>>,
    editor_rx: Option<std::sync::mpsc::Receiver<map::EditorTileMsg>>,
    editor_inflight: std::collections::HashSet<(i32, i32)>,
    map_zoom: f32,
    map_pan: Pos2,
    map_refs: Vec<MapRefGroup>,
    /// Template folder that holds the landscape groups imported into every map.
    map_template_dir: String,
    /// Landscape groups from the template folder. Airfields are not included;
    /// the Airfield tab decides which of those are placed.
    map_provisions: Vec<MapRefGroup>,
    /// Named blocks from those groups, for the zoomed-in map. Empty until
    /// the view is close enough to draw them.
    scenery_labels: Vec<map::PlaceLabel>,
    /// Bridge spans from the landscape bridge files. Drawn only at maximum zoom.
    bridge_dots: Vec<(f64, f64)>,
    scenery_label_key: Option<u64>,
    map_provision_missing: Vec<String>,
    map_provision_errors: Vec<String>,
    /// Empty until the next Map frame should read the folders again.
    provisions_loaded_for: String,
    /// The map area the Airfields selection was last checked against.
    airbase_area_seen: Option<WorldAabb>,
    /// Landscape groups and harvested airfields, parsed off the UI thread.
    /// The first map frame only starts this. It does not wait.
    map_open_rx: Option<std::sync::mpsc::Receiver<map::MapOpenMsg>>,
    /// False on the frame Map is first shown, so icon rasterizing waits.
    map_painted: bool,
    /// Harvested airfields, each with its own field-spawn list.
    airbases: Vec<airfield::AirbaseSlot>,
    /// Every harvested file, including the coalition the front left out.
    airbase_pool: Vec<airfield::PooledAirbase>,
    /// Front and hidden-list stamp of the last coalition pass.
    airbase_side_stamp: Option<u64>,
    /// Defined-airfield aircraft from the last base-map load. Applied again
    /// when the database folder is scanned.
    imported_fields: Vec<crate::airstart::ImportedField>,
    /// Harvest files the user removed from a double load. Kept out of the
    /// list and the next base map.
    airbase_hidden: Vec<PathBuf>,
    /// Catalog files hidden the same way, when that copy was not a loaded group.
    catalog_hidden: Vec<String>,
    /// Field keys where the user chose to keep both copies.
    airbase_dup_kept: Vec<String>,
    /// The center editor shows the selected air start. The list is on the right.
    air_start_focus: bool,
    /// The center was showing the other editor. Scroll it back to the top once.
    airfield_recenter: bool,
    /// Catalog rows, so a field in the map area with no group file can still be named.
    airbase_index: Vec<airfield::IndexedAirbase>,
    /// Empty until the Airfield tab should read the database folder again.
    airbase_scan_dir: String,
    /// Harvested copies left out because they belong to the other coalition.
    airfield_coalition_notes: Vec<String>,
    /// Harvested airfields that could not be moved to a hold-short.
    ramp_start_notes: Vec<String>,
    drawing_custom_front: bool,
    custom_front_xz: Vec<(f64, f64)>,
    map_drawing_mode: MapDrawingMode,
    map_dock: MapDock,
    /// World (x, z) under the pointer on the map, for the height readout.
    map_hover_xz: Option<(f64, f64)>,
    terrain_store_path: PathBuf,
    /// Production loads the baked store. UI tests set this off so they start
    /// from an empty file.
    terrain_use_builtin: bool,
    /// Loaded on first use; `terrain_error` holds why it could not be.
    terrain_store: Option<HeightStore>,
    terrain_error: Option<String>,
    terrain_tiles: Option<Vec<(usize, usize, usize)>>,
    terrain_log: Vec<String>,
    terrain_show_coverage: bool,
    terrain_show_relief: bool,
    /// Put generated units on the measured terrain when exporting. On by
    /// default; a session can turn it off and keep authored heights.
    terrain_apply: bool,
    terrain_relief: Option<TextureHandle>,
    current_salient: Vec<(f64, f64)>,
    salients: Vec<Vec<(f64, f64)>>,
    attack_arrows: Vec<((f64, f64), (f64, f64))>,
    attack_drag: Option<((f64, f64), (f64, f64))>,
    drawn_marks: Vec<DrawnMark>,
    /// `custom_front_xz.len()` when the current Draw-front drag started.
    front_stroke: Option<usize>,
    /// A tool was cancelled or switched: ignore the map's left button until
    /// it is released, so the rest of that drag draws nothing.
    map_void_drag: bool,
    map_fighters: Option<MapFighterLayout>,
    /// Layers on the map. Hidden groups stay in the file and are not drawn.
    fighters_shown: bool,
    units_shown: bool,
    /// Which loaded army is choosing a new unit icon.
    army_icon_slot: Option<usize>,
    /// Per-group hides under the master unit switch. Hidden groups stay in the file.
    ground_east_shown: bool,
    ground_nato_shown: bool,
    ships_shown: bool,
    map_imported_fighters: Vec<ImportedFighterPack>,
    fighter_waves: u32,
    fighter_fill: bool,
    fighter_drag: Option<usize>,
    fighter_tex_east: Option<TextureHandle>,
    fighter_tex_nato: Option<TextureHandle>,
    ship_tex_east: Option<TextureHandle>,
    ship_tex_nato: Option<TextureHandle>,
    dir_tex: Option<TextureHandle>,
    map_ships: Option<MapShipLayout>,
    ship_drag: Option<ShipHit>,
    ship_heading_drag: Option<ShipHit>,
    obj_tex_east: Option<TextureHandle>,
    obj_tex_nato: Option<TextureHandle>,
    armor_tex_east: Option<TextureHandle>,
    armor_tex_nato: Option<TextureHandle>,
    supply_tex_east: Option<TextureHandle>,
    supply_tex_nato: Option<TextureHandle>,
    arty_tex_east: Option<TextureHandle>,
    arty_tex_nato: Option<TextureHandle>,
    train_tex_east: Option<TextureHandle>,
    train_tex_nato: Option<TextureHandle>,
    infantry_tex_east: Option<TextureHandle>,
    infantry_tex_nato: Option<TextureHandle>,
    aa_tex_east: Option<TextureHandle>,
    aa_tex_nato: Option<TextureHandle>,
    east_objectives: Vec<(f64, f64)>,
    nato_objectives: Vec<(f64, f64)>,
    objective_drag: Option<(bool, usize)>,
    /// Warden icons the user dragged (`crate::warden`), for the AO they were
    /// dragged on.
    warden_pins: crate::warden::WardenPins,
    /// Auto layout of the Warden icons with the key it was made for.
    warden_auto: Option<(u64, crate::warden::WardenLayout)>,
    warden_drag: Option<crate::warden::Mark>,
    /// Settings › Map: draw the Warden marks on the map and write them into
    /// the base map. Off leaves them out of both.
    warden_marks: bool,
    /// Settings › Map: Export Base Map gives every generated AI flight its
    /// own random colour and flight number (`marks::shuffle_flight_marks`).
    random_marks: bool,
    /// Seed for those names. None draws a new one from the clock each time;
    /// tests pin it so two builds write the same file.
    marks_seed: Option<u64>,
    /// Layers › Show Bullseye: draw (and grab) both sides' Bullseyes on the
    /// map. View only; the export is unchanged.
    bullseye_shown: bool,
    map_ground_east: Option<MapGroundLayout>,
    map_ground_nato: Option<MapGroundLayout>,
    map_armies: Vec<MapArmySlot>,
    /// Placed units whose destruction counts toward the other side's objective.
    objective_checked: Vec<crate::objectives::ObjectiveSource>,
    /// Share of the map targets each side must destroy, 1–100. Default 33.
    objective_nato_pct: u32,
    /// New strikes put their target on their side's objective (the last choice in the Library).
    strike_as_objective: bool,
    objective_dprk_pct: u32,
    /// Share of the checked placed units each side must destroy, 1–100.
    objective_nato_unit_pct: u32,
    objective_dprk_unit_pct: u32,
    /// Automatic fighters the other side must lose. 0 leaves them out.
    objective_nato_aircraft: u32,
    objective_dprk_aircraft: u32,
    /// Mission aircraft the other side must lose. 0 leaves them out.
    objective_nato_mission: u32,
    objective_dprk_mission: u32,
    /// When every strike on a side's targets fails, the other side wins.
    objective_defender_wins: bool,
    objective_nato_picks: Vec<crate::objectives::ObjectivePick>,
    objective_dprk_picks: Vec<crate::objectives::ObjectivePick>,
    /// Map click adds a target for this side's objective. Esc leaves the map.
    objective_pick: Option<crate::objectives::ObjectiveSide>,
    ground_drag: Option<GroundHit>,
    ground_heading_drag: Option<GroundHit>,
    wp_drag: Option<(GroundHit, usize)>,
    wp_selected: Option<(GroundHit, usize)>,
    /// Ground unit whose waypoints stay highlighted until another click.
    route_focus: Option<GroundHit>,
    front_focus: Option<&'static str>,
    help_open: bool,
    help_topic: HelpTopic,
    status: Status,
    /// Each tab's status while another tab is shown, in `MODES` order (`set_mode` swaps).
    tab_status: [Status; 10],
    /// Status text last seen, and the tab's edit fingerprint when it appeared (`age_status`).
    status_seen: String,
    status_fp: u64,
    tpl_path: Option<PathBuf>,
    /// Group currently being edited (Load group…), not the catalog path.
    tpl_loaded_path: Option<PathBuf>,
    tpl_catalog: Vec<CatalogUnit>,
    tpl_kind: CatalogKind,
    tpl_class: Option<ModelClass>,
    /// Country filter for the model list (prototype `Country`, any kind).
    tpl_country: Option<i32>,
    tpl_add_pick: usize,
    /// Scroll the left panel to the model list on the next frame.
    tpl_show_models: bool,
    /// When true, the formation-view card shows the catalog pick (adding a unit).
    /// Otherwise it follows the highlighted seat.
    tpl_preview_from_catalog: bool,
    tpl_model_tex: HashMap<String, TextureHandle>,
    tpl_seats: Vec<TemplateSeat>,
    tpl_select: Option<TplSelect>,
    tpl_undo: shell::Undo<TemplateSnapshot>,
    /// `tpl_fingerprint` at the last Load / Generate / Reset.
    tpl_saved: String,
    recon_undo: shell::Undo<(ReconSubmode, Vec<ReconSlot>)>,
    /// The plans before a Remove, and which plan was selected.
    bomber_undo: shell::Undo<(Vec<BomberSlot>, Option<usize>)>,
    /// Map, Forces, Air Support Library and Automatic Fighters share this
    /// undo history (`map::MapHistory`).
    map_history: map::MapHistory,
    map_saved: String,
    /// `mission_fingerprint` at the last Save mission or Load mission.
    mission_saved: String,
    confirm: Option<Confirm>,
    /// Unit card being dragged in the Units list (index at drag start).
    tpl_card_drag: Option<usize>,
    /// Order chip being dragged across the tree (seat, order index).
    tpl_order_drag: Option<(usize, usize)>,
    tpl_bring_up: BringUp,
    tpl_spawn_reset: bool,
    tpl_spawn_cooldown_min: f32,
    tpl_place_layout: PlaceLayout,
    tpl_per_group: u32,
    tpl_zone_in: f32,
    tpl_zone_out: f32,
    /// False: Zone Out does not run MISSION END.
    tpl_zone_out_enabled: bool,
    /// Last mix that wrote Zone IN / Out defaults. User edits stick until this changes.
    tpl_zone_mix: Option<ZoneMix>,
    tpl_wp_spacing: f32,
    tpl_wp_speed: f32,
    tpl_wp_altitude: f32,
    tpl_wp_priority: i32,
    tpl_zone_coalition: ZoneCoalition,
    tpl_view_zoom: f32,
    tpl_view_pan: Vec2,
    /// Formation view: (seat being dragged, the view's centre north / east
    /// and fit scale when the drag began, held so the view does not move
    /// under the pointer).
    tpl_drag: Option<(usize, f64, f64, f32)>,
}

/// DPRK for the 500-series countries, NATO for the 600-series, none otherwise.
fn seat_side(country: i32) -> Option<shell::Side> {
    match country / 100 {
        5 => Some(shell::Side::Dprk),
        6 => Some(shell::Side::Nato),
        _ => None,
    }
}

fn paint_seat_marker(painter: &egui::Painter, center: Pos2, size: f32, country: i32) {
    match seat_side(country) {
        Some(side) => shell::paint_side_marker(painter, center, size, side),
        None => {
            painter.rect_filled(
                Rect::from_center_size(center, Vec2::splat(size * 0.7)),
                1.0,
                c::NEUTRAL_500,
            );
        }
    }
}

/// Condensed uppercase section heading (README §8 type scale).
fn section_heading(text: &str) -> RichText {
    RichText::new(text.to_uppercase()).text_style(TextStyle::Name("section".into()))
}

fn country_short(country: i32) -> String {
    COUNTRIES
        .iter()
        .find(|(id, _)| *id == country)
        .map(|(_, l)| (*l).to_string())
        .unwrap_or_else(|| country.to_string())
}

#[derive(Default)]
enum Status {
    #[default]
    Idle,
    Info(String),
    /// Soft placement / reposition notes (orange bullets). Hard failures use [`Status::Error`].
    Warn {
        lead: String,
        items: Vec<String>,
    },
    Error(String),
}

impl Default for GroupGeneratorApp {
    fn default() -> Self {
        let mut type_enabled = vec![false; AIRCRAFT_TYPES.len()];
        type_enabled[0] = true; // MiG-15bis
        type_enabled[1] = true; // La-11
        let type_skill = AIRCRAFT_TYPES
            .iter()
            .map(|ac| default_skill(ac.id))
            .collect();
        Self {
            mode: AppMode::Template,
            mission: crate::mission::MissionWork::default(),
            custom_path: None,
            linked_groups: 3,
            flight_count: 4,
            max_in_flight: 4,
            type_enabled,
            type_skill,
            country: 501,
            cooldown: 180.0,
            reinforcement: 300.0,
            delete_orders: 60.0,
            altitude_min: 1000.0,
            altitude_max: 5500.0,
            bomber_slots: Vec::new(),
            bomber_keep_positions: false,
            map_strike_focus: map::StrikeFocus::Tanks,
            bomber_selected: None,
            bomber_loaded_path: None,
            air_selected: None,
            air_draft: None,
            air_queue: VecDeque::new(),
            air_queue_total: 0,
            retarget_copy: None,
            target_pick: None,
            package_target_cache: std::cell::RefCell::new(None),
            air_options: AirOptions::default(),
            mission_view: MissionView::All,
            air_view: AirView::Library,
            activation_view: ActivationView::Timer,
            bomber_in_forces: false,
            tpl_view: TplView::Formation,
            airfield_view: AirfieldView::Fields,
            tpl_send_name: String::new(),
            tpl_add_count: 1,
            fighter_overrides: Vec::new(),
            tpl_folder: crate::provisions::DEFAULT_TEMPLATE_DIR.to_string(),
            army_folder: crate::provisions::DEFAULT_TEMPLATE_DIR.to_string(),
            library_folder: crate::provisions::DEFAULT_TEMPLATE_DIR.to_string(),
            settings_saved: String::new(),
            view_saved: None,
            settings_unreadable: false,
            release: Default::default(),
            folder_cache: Default::default(),
            tpl_pending_load: None,
            recon_submode: ReconSubmode::New,
            recon_slots: Vec::new(),
            recon_rework: Vec::new(),
            recon_total: 2,
            recon_percent: 50,
            recon_keep_positions: false,
            recon_import_kind: UnitKind::Armor,
            recon_eastern: true,
            recon_group_delay_ms: 500,
            recon_start_delay_s: 0,
            recon_strip_randomizer: false,
            airfield_path: None,
            airfield_root: None,
            airfield_info: None,
            airfield_western: true,
            field_spawn_nato: true,
            field_planes: vec![{
                let mut plane = crate::airstart::default_plane("f51d");
                plane.altitude_m = 0;
                plane
            }],
            plane_clip: Vec::new(),
            air_starts: Vec::new(),
            air_start_edit: 0,
            air_start_placed: None,
            placed_air_starts: Vec::new(),
            air_start_place: None,
            air_start_drag: None,
            air_start_heading_drag: None,
            map_mission_bank: Vec::new(),
            map_missions: Vec::new(),
            mission_notes: Vec::new(),
            mission_notes_stamp: 0,
            mission_place: None,
            mission_drag: None,
            mission_snap: Vec::new(),
            map_target_cache: std::cell::RefCell::new(None),
            air_start_tex_nato: None,
            air_start_tex_east: None,
            strike_tex_nato: None,
            strike_tex_east: None,
            harvest_missions_dir: DEFAULT_MISSIONS_DIR.to_string(),
            harvest_db_dir: crate::bundled_airfields::default_db_dir(),
            harvest_cfg: HarvestConfig::default(),
            harvest_watcher: None,
            harvest_log: Vec::new(),
            front_year: 1951,
            front_season: Season::LateSpring,
            front_t: timeline_index(1951, Season::LateSpring) as f32,
            front_aabb: WorldAabb::full_map(),
            ao_locked: false,
            front_locked: false,
            locked_front_t: None,
            front_cleared: false,
            cleared_base: Vec::new(),
            map_drag_uv: None,
            ao_drag_before: None,
            map_lo_tex: None,
            map_hi_tex: None,
            map_rx: None,
            map_tx: None,
            map_hi_started: false,
            overview_map_tried: false,
            overview_map_on: false,
            overview_tex: HashMap::new(),
            overview_miss: std::collections::HashSet::new(),
            overview_inflight: std::collections::HashSet::new(),
            overview_extents: None,
            overview_extents_tex: None,
            overview_extents_rx: None,
            editor_map_tried: false,
            editor_map_on: false,
            map_photos_folder: String::new(),
            map_zoom_cap_noted: false,
            editor_tex: HashMap::new(),
            editor_miss: std::collections::HashSet::new(),
            editor_tx: None,
            editor_rx: None,
            editor_inflight: std::collections::HashSet::new(),
            map_zoom: 1.0,
            map_pan: Pos2::new(0.5, 0.5),
            map_refs: Vec::new(),
            map_template_dir: crate::provisions::DEFAULT_TEMPLATE_DIR.to_string(),
            map_provisions: Vec::new(),
            scenery_labels: Vec::new(),
            bridge_dots: Vec::new(),
            scenery_label_key: None,
            map_provision_missing: Vec::new(),
            map_provision_errors: Vec::new(),
            provisions_loaded_for: String::new(),
            airbase_area_seen: None,
            map_open_rx: None,
            map_painted: false,
            airbases: Vec::new(),
            airbase_pool: Vec::new(),
            airbase_side_stamp: None,
            imported_fields: Vec::new(),
            airbase_hidden: Vec::new(),
            catalog_hidden: Vec::new(),
            airbase_dup_kept: Vec::new(),
            air_start_focus: false,
            airfield_recenter: false,
            airbase_index: Vec::new(),
            airbase_scan_dir: String::new(),
            airfield_coalition_notes: Vec::new(),
            ramp_start_notes: Vec::new(),
            drawing_custom_front: false,
            custom_front_xz: Vec::new(),
            map_drawing_mode: MapDrawingMode::None,
            map_dock: MapDock::Period,
            map_hover_xz: None,
            terrain_store_path: crate::terrain::default_store_path(),
            terrain_use_builtin: true,
            terrain_store: None,
            terrain_error: None,
            terrain_tiles: None,
            terrain_log: Vec::new(),
            terrain_show_coverage: false,
            terrain_show_relief: false,
            terrain_apply: true,
            terrain_relief: None,
            current_salient: Vec::new(),
            salients: Vec::new(),
            attack_arrows: Vec::new(),
            attack_drag: None,
            drawn_marks: Vec::new(),
            front_stroke: None,
            map_void_drag: false,
            map_fighters: None,
            fighters_shown: true,
            units_shown: true,
            army_icon_slot: None,
            ground_east_shown: true,
            ground_nato_shown: true,
            ships_shown: true,
            map_imported_fighters: Vec::new(),
            fighter_waves: 2,
            fighter_fill: false,
            fighter_drag: None,
            fighter_tex_east: None,
            fighter_tex_nato: None,
            ship_tex_east: None,
            ship_tex_nato: None,
            dir_tex: None,
            map_ships: None,
            ship_drag: None,
            ship_heading_drag: None,
            obj_tex_east: None,
            obj_tex_nato: None,
            armor_tex_east: None,
            armor_tex_nato: None,
            supply_tex_east: None,
            supply_tex_nato: None,
            arty_tex_east: None,
            arty_tex_nato: None,
            train_tex_east: None,
            train_tex_nato: None,
            infantry_tex_east: None,
            infantry_tex_nato: None,
            aa_tex_east: None,
            aa_tex_nato: None,
            east_objectives: Vec::new(),
            nato_objectives: Vec::new(),
            objective_drag: None,
            warden_pins: Default::default(),
            warden_auto: None,
            warden_drag: None,
            warden_marks: true,
            random_marks: true,
            marks_seed: None,
            bullseye_shown: true,
            map_ground_east: None,
            map_ground_nato: None,
            map_armies: Vec::new(),
            objective_checked: Vec::new(),
            objective_nato_pct: 33,
            strike_as_objective: true,
            objective_dprk_pct: 33,
            objective_nato_unit_pct: 33,
            objective_dprk_unit_pct: 33,
            objective_nato_aircraft: 0,
            objective_dprk_aircraft: 0,
            objective_nato_mission: 0,
            objective_dprk_mission: 0,
            objective_defender_wins: true,
            objective_nato_picks: Vec::new(),
            objective_dprk_picks: Vec::new(),
            objective_pick: None,
            ground_drag: None,
            ground_heading_drag: None,
            wp_drag: None,
            wp_selected: None,
            route_focus: None,
            front_focus: None,
            help_open: false,
            help_topic: HelpTopic::Overview,
            status: Status::Idle,
            tab_status: Default::default(),
            status_seen: String::new(),
            status_fp: 0,
            tpl_path: None,
            tpl_loaded_path: None,
            tpl_catalog: bundled_catalog(),
            tpl_kind: CatalogKind::Plane,
            tpl_class: None,
            tpl_country: None,
            tpl_add_pick: 0,
            tpl_show_models: false,
            tpl_preview_from_catalog: false,
            tpl_model_tex: HashMap::new(),
            tpl_seats: default_template_seats(),
            tpl_select: None,
            tpl_undo: shell::Undo::default(),
            tpl_saved: String::new(),
            recon_undo: shell::Undo::default(),
            bomber_undo: shell::Undo::default(),
            map_history: map::MapHistory::default(),
            map_saved: String::new(),
            mission_saved: String::new(),
            confirm: None,
            tpl_card_drag: None,
            tpl_order_drag: None,
            tpl_bring_up: BringUp::Activate,
            tpl_spawn_reset: false,
            tpl_spawn_cooldown_min: 5.0,
            tpl_place_layout: PlaceLayout::InvertedVee,
            tpl_per_group: 4,
            tpl_zone_in: AIR_ZONE_IN_M,
            tpl_zone_out: AIR_ZONE_OUT_M,
            tpl_zone_out_enabled: true,
            tpl_zone_mix: Some(ZoneMix::Air),
            tpl_wp_spacing: WAYPOINT_SPACING_M,
            tpl_wp_speed: 100.0,
            tpl_wp_altitude: 0.0,
            tpl_wp_priority: 1,
            tpl_zone_coalition: ZoneCoalition::Western,
            tpl_view_zoom: 1.0,
            tpl_view_pan: Vec2::ZERO,
            tpl_drag: None,
        }
    }
}

impl eframe::App for GroupGeneratorApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ui(ctx);
    }
}

impl GroupGeneratorApp {
    /// One frame of the whole app. `update` only forwards here, so the UI
    /// tests (`ui_tests.rs`) can drive frames on a bare `egui::Context`.
    fn ui(&mut self, ctx: &egui::Context) {
        map::ensure_side_textures(ctx);
        self.sync_mission_date();
        self.poll_map_open();
        self.poll_harvest(ctx);
        let keys = shell::read_shortcuts(ctx, self.mode == AppMode::Map);
        self.handle_shortcuts(&keys);

        // Panels added first take the outer space: rail, status, header, then the page.
        egui::SidePanel::left("rail")
            .exact_width(shell::RAIL_W)
            .resizable(false)
            .show(ctx, |ui| {
                let current = self.page();
                let mut idx = NAV.iter().position(|(p, _, _)| *p == current).unwrap_or(0);
                let items = NAV.map(|(_, label, depth)| (label, depth));
                let newer = self.release.newer().map(|r| r.tag);
                let rail = shell::nav_tree(
                    ui,
                    &items,
                    &mut idx,
                    crate::release::VERSION,
                    newer.as_deref(),
                );
                if rail.version
                    && let Some(i) = NAV.iter().position(|(p, _, _)| *p == Page::Settings)
                {
                    idx = i;
                }
                if rail.help {
                    self.open_help(self.page_help_topic());
                }
                if rail.reset {
                    self.confirm = Some(Confirm::ResetAll);
                }
                self.go_page(NAV[idx].0);
            });
        let mut undo = false;
        egui::TopBottomPanel::bottom("status")
            .exact_height(shell::STATUS_H)
            .show(ctx, |ui| undo = self.status_line(ui));
        if undo {
            self.undo_current_tab();
        }
        self.status_details(ctx);
        egui::TopBottomPanel::top("page_header")
            .exact_height(shell::HEADER_H)
            .frame(
                egui::Frame::side_top_panel(&ctx.style())
                    .inner_margin(egui::Margin::symmetric(18, 0)),
            )
            .show(ctx, |ui| self.page_header_bar(ui));
        // Each page adds its own side and center panels; only panels scroll.
        match self.work_mode() {
            AppMode::Template => self.template_page(ctx),
            AppMode::Recon => self.recon_page(ctx),
            AppMode::Fighter => self.fighter_page(ctx),
            AppMode::Exclusive => self.bomber_page(ctx),
            AppMode::Airfield => self.airfield_page(ctx),
            AppMode::Map => self.map_page(ctx),
            AppMode::AirTasking => self.air_page(ctx),
            AppMode::Forces => self.forces_page(ctx),
            AppMode::Settings => self.settings_page(ctx),
            AppMode::Mission => self.mission_page(ctx),
        }
        self.confirm_dialogs(ctx);
        // The Airfield tab asks which copy to keep. Map mode uses the side of
        // the front and does not ask.
        if self.work_mode() == AppMode::Airfield {
            self.airbase_dup_dialog(ctx);
        }
        help::show_window(ctx, &mut self.help_open, &mut self.help_topic);
        self.settle_undo();
        self.settle_map_history(ctx);
        self.save_view();
        self.age_status();
    }
}

impl GroupGeneratorApp {
    /// Mission Tasking keeps one rail slot. Its section decides which page,
    /// generate action, and undo stack run.
    fn work_mode(&self) -> AppMode {
        self.mode
    }

    /// The rail item for what is on screen.
    fn page(&self) -> Page {
        match self.mode {
            AppMode::Map => Page::Map,
            AppMode::Airfield => Page::Airfields,
            AppMode::Forces => Page::Forces,
            AppMode::Template => Page::Template,
            AppMode::Recon => Page::Army,
            AppMode::Fighter => Page::Fighters,
            AppMode::Exclusive => Page::Activation,
            AppMode::AirTasking => match self.air_view {
                AirView::Library => Page::Library,
                AirView::Timer | AirView::Scramble => Page::Activation,
            },
            AppMode::Settings => Page::Settings,
            AppMode::Mission => match self.mission_view {
                MissionView::All => Page::Mission,
                MissionView::Objectives => Page::Objectives,
                MissionView::Weather => Page::Weather,
                MissionView::Briefing => Page::Briefing,
            },
        }
    }

    /// Show a rail item: its mode, plus the part of the page it names.
    fn go_page(&mut self, page: Page) {
        match page {
            // Activation opens on the sub-mode last shown, Timer at first.
            Page::Activation => {
                self.go_activation(self.activation_view);
                return;
            }
            Page::Library => self.air_view = AirView::Library,
            _ => {}
        }
        self.set_mode(page.mode());
        match page {
            Page::Mission => self.mission_view = MissionView::All,
            Page::Objectives => self.mission_view = MissionView::Objectives,
            Page::Weather => self.mission_view = MissionView::Weather,
            Page::Briefing => self.mission_view = MissionView::Briefing,
            _ => {}
        }
    }

    fn page_help_topic(&self) -> HelpTopic {
        match self.work_mode() {
            AppMode::Template => HelpTopic::Template,
            AppMode::Fighter => HelpTopic::Fighter,
            AppMode::Exclusive => HelpTopic::Exclusive,
            AppMode::Recon => HelpTopic::Recon,
            AppMode::Airfield => HelpTopic::Airfield,
            AppMode::Map => HelpTopic::Front,
            AppMode::AirTasking => match self.air_view {
                AirView::Library => HelpTopic::AirLibrary,
                AirView::Timer | AirView::Scramble => HelpTopic::Activation,
            },
            AppMode::Forces => HelpTopic::Forces,
            AppMode::Settings => HelpTopic::Settings,
            AppMode::Mission if self.mission_view == MissionView::Objectives => {
                HelpTopic::Objectives
            }
            AppMode::Mission => HelpTopic::Mission,
        }
    }

    fn open_help(&mut self, topic: HelpTopic) {
        self.help_topic = topic;
        self.help_open = true;
    }

    /// Activation › Timer (the sorties' launch logic) or › Exclusive.
    fn go_activation(&mut self, view: ActivationView) {
        self.activation_view = view;
        self.drop_mission_edit();
        match view {
            ActivationView::Timer => {
                self.air_view = AirView::Timer;
                self.set_mode(AppMode::AirTasking);
            }
            ActivationView::Scramble => {
                self.air_view = AirView::Scramble;
                self.set_mode(AppMode::AirTasking);
            }
            ActivationView::Exclusive => self.set_mode(AppMode::Exclusive),
        }
    }

    /// A placed mission opened in the library to change its package stays as
    /// it was: leaving for Activation drops the unfinished edit, the way the
    /// Map shows it. A new package being set up is kept for the library.
    fn drop_mission_edit(&mut self) {
        if self
            .air_draft
            .as_ref()
            .is_some_and(|draft| draft.editing.is_some())
        {
            let editing = self.air_draft.take().and_then(|draft| draft.editing);
            if self.air_selected.is_none() {
                self.air_selected = editing.filter(|i| *i < self.map_missions.len());
            }
        }
    }

    /// Leaving Map drops any half-drawn mark and returns to Select.
    fn set_mode(&mut self, mode: AppMode) {
        if mode == self.mode {
            return;
        }
        if self.mode == AppMode::Map {
            // Leaving mid-pick keeps a Duplicate and retarget copy, like Duplicate.
            if self.target_pick.is_some() {
                self.retarget_copy = None;
            }
            self.drop_target_pick();
            self.objective_pick = None;
            self.cancel_map_tool();
        }
        // Each page keeps its own status line: park the outgoing one, restore the incoming one.
        let incoming = std::mem::take(&mut self.tab_status[mode_slot(mode)]);
        self.tab_status[mode_slot(self.mode)] = std::mem::replace(&mut self.status, incoming);
        self.mode = mode;
    }

    fn handle_shortcuts(&mut self, keys: &shell::Shortcuts) {
        // An open confirmation takes the keyboard: Esc cancels it (Enter is in the dialog).
        if self.confirm.is_some() {
            if keys.escape {
                self.confirm = None;
            }
            return;
        }
        if keys.undo {
            self.undo_current_tab();
        }
        if let Some((mode, _)) = keys.tab.and_then(|i| MODES.get(i)) {
            self.set_mode(*mode);
        }
        if keys.help {
            self.open_help(self.page_help_topic());
        }
        if keys.generate && self.primary_enabled() {
            self.primary_action();
        }
        if keys.load {
            self.load_action();
        }
        if keys.redo {
            self.redo_current_tab();
        }
        if self.mode == AppMode::Map {
            if let Some(i) = keys.map_tool {
                self.pick_map_tool(MAP_TOOLS[i].0);
            }
            if keys.escape {
                if self.target_pick.is_some() {
                    self.cancel_target_pick();
                } else if self.objective_pick.is_some() {
                    self.cancel_objective_pick();
                } else {
                    self.cancel_map_tool();
                }
            }
        }
    }

    fn primary_enabled(&self) -> bool {
        shell::all_ok(&self.readiness_checks())
    }

    /// The smallest output each tab allows (README §10). These mirror the
    /// errors the generate functions already return; Generate stays disabled
    /// until all pass. Map has none: any period makes a valid base map.
    fn readiness_checks(&self) -> Vec<shell::Check> {
        use shell::Check;
        match self.work_mode() {
            AppMode::Template => vec![Check::new(!self.tpl_seats.is_empty(), "At least one unit")],
            AppMode::Recon => match self.recon_submode {
                ReconSubmode::New => {
                    let mut checks = vec![Check::new(
                        !self.recon_slots.is_empty(),
                        "At least one template",
                    )];
                    if !self.recon_slots.is_empty() {
                        let weights: Vec<u32> =
                            self.recon_slots.iter().map(|s| s.influence).collect();
                        checks.push(Check::new(
                            weights.iter().any(|w| *w > 0),
                            "Influence above 0 on at least one template",
                        ));
                        let copies = allocate_copies(&weights, self.recon_total as usize);
                        for (slot, n) in self.recon_slots.iter().zip(copies) {
                            if n > 0 {
                                checks.push(Check::new(
                                    !slot.selected_triggers.is_empty(),
                                    format!("Zone In for {}", slot.info.name),
                                ));
                            }
                        }
                    }
                    checks
                }
                ReconSubmode::Rework => {
                    let mut checks = vec![Check::new(
                        !self.recon_rework.is_empty(),
                        "At least one placed pack",
                    )];
                    for slot in &self.recon_rework {
                        checks.push(if self.recon_strip_randomizer {
                            Check::new(
                                !slot.restore_start.is_empty(),
                                format!("Start timer or checkzone for {}", slot.info.name),
                            )
                        } else {
                            Check::new(
                                !slot.selected_triggers.is_empty(),
                                format!("Zone In for {}", slot.info.name),
                            )
                        });
                    }
                    checks
                }
            },
            AppMode::Fighter => vec![Check::new(
                !self.selected_types().0.is_empty(),
                "At least one aircraft type",
            )],
            AppMode::Exclusive => {
                let mut checks = vec![Check::new(
                    !self.bomber_slots.is_empty(),
                    "At least one plan",
                )];
                for (n, slot) in self.bomber_slots.iter().enumerate() {
                    checks.push(Check::new(
                        !slot.selected_triggers.is_empty(),
                        format!("Plan {}: a start checkzone", n + 1),
                    ));
                    checks.push(Check::new(
                        slot.selected_completion.is_some(),
                        format!("Plan {}: an end timer", n + 1),
                    ));
                }
                checks
            }
            AppMode::Airfield => vec![Check::new(
                self.airfield_info.is_some(),
                "An airfield file loaded",
            )],
            AppMode::Map | AppMode::Forces | AppMode::Settings => Vec::new(),
            AppMode::AirTasking => vec![Check::new(
                self.map_missions
                    .iter()
                    .any(|mission| mission.air_task && mission.air_enabled),
                "At least one sortie on the map",
            )],
            AppMode::Mission => vec![Check::new(
                !self.mission.package.title.trim().is_empty(),
                "A mission title",
            )],
        }
    }

    /// The header's primary button and Ctrl G.
    fn primary_action(&mut self) {
        let mode = self.work_mode();
        self.run_io(mode, |s| s.primary_action_inner());
    }

    fn primary_action_inner(&mut self) {
        match self.work_mode() {
            AppMode::Template => self.generate_unit_template(),
            AppMode::Recon => match self.recon_submode {
                ReconSubmode::New => self.generate_recon_file(),
                ReconSubmode::Rework => self.generate_rework_file(),
            },
            AppMode::Fighter => self.generate_fighter_file(),
            AppMode::Exclusive => self.generate_bomber_file(),
            AppMode::Airfield => self.export_airfield(),
            AppMode::Map | AppMode::Forces => self.generate_front_file(),
            AppMode::Settings => self.save_settings_now(),
            AppMode::AirTasking if self.air_view == AirView::Scramble => self.create_mission(),
            AppMode::AirTasking => self.generate_air_file(),
            AppMode::Mission => self.create_mission(),
        }
    }

    /// The header's first secondary button and Ctrl O. Fighter Pack has none.
    fn load_action(&mut self) {
        // Load… always asks for a file; a folder-list pick sets its own path.
        self.tpl_pending_load = None;
        match self.work_mode() {
            AppMode::Template if self.is_dirty(AppMode::Template) => {
                self.confirm = Some(Confirm::LoadTemplate)
            }
            AppMode::Template => self.load_template_now(),
            AppMode::Map if self.is_dirty(AppMode::Map) => {
                self.confirm = Some(Confirm::LoadBaseMap)
            }
            AppMode::Map => self.run_io(AppMode::Map, |s| s.load_base_map()),
            AppMode::Recon => match self.recon_submode {
                ReconSubmode::New => self.add_recon_template(),
                ReconSubmode::Rework => self.add_placed_packs(),
            },
            AppMode::Fighter => {}
            AppMode::Exclusive => self.add_bomber_template(),
            AppMode::Airfield => self.load_airfield(),
            AppMode::AirTasking => self.add_air_template(),
            AppMode::Forces => self.load_map_armies(),
            AppMode::Settings => {}
            AppMode::Mission if self.is_dirty(AppMode::Mission) => {
                self.confirm = Some(Confirm::LoadMission)
            }
            AppMode::Mission => self.load_mission_now(),
        }
    }

    /// Open a .mission and remember it as saved.
    fn load_mission_now(&mut self) {
        self.run_io(AppMode::Mission, |s| s.load_mission());
    }

    fn page_header_bar(&mut self, ui: &mut egui::Ui) {
        fn file_label(path: &Option<PathBuf>, stem_only: bool) -> Option<String> {
            let p = path.as_ref()?;
            let name = if stem_only {
                p.file_stem()
            } else {
                p.file_name()
            };
            name.and_then(|n| n.to_str()).map(str::to_owned)
        }
        // Map names the mission it is building: "MAP - Dawn strike".
        let map_title = match self.mission.package.title.trim() {
            "" => "Map".to_string(),
            name => format!("Map - {name}"),
        };
        let (title, file, primary) = match self.work_mode() {
            AppMode::Template => (
                "Template Builder",
                file_label(&self.tpl_loaded_path, true).map(|n| format!("Editing {n}")),
                "Export Group",
            ),
            AppMode::Recon => ("Army Generator", None, "Export Group"),
            AppMode::Fighter => (
                "Automatic Fighters",
                Some(
                    file_label(&self.custom_path, false).unwrap_or_else(|| "Built-in logic".into()),
                ),
                "Export Fighter Pack",
            ),
            AppMode::Exclusive => (
                "Activation",
                // Only while plans from that generated pack are still listed.
                self.bomber_loaded_path
                    .as_ref()
                    .filter(|p| self.bomber_slots.iter().any(|s| &s.path == *p))
                    .and_then(|p| p.file_stem())
                    .and_then(|n| n.to_str())
                    .map(|n| format!("Editing {n}")),
                "Export Exclusive Pack",
            ),
            AppMode::Airfield => (
                "Airfield to Multiplayer",
                file_label(&self.airfield_path, false),
                "Export Clean Airfield",
            ),
            AppMode::AirTasking => (
                match self.air_view {
                    AirView::Library => "Air Support Library",
                    AirView::Timer | AirView::Scramble => "Activation",
                },
                None,
                // Scrambles are written with the mission, not on their own.
                if self.air_view == AirView::Scramble {
                    "Save Mission As…"
                } else {
                    "Export Sorties"
                },
            ),
            AppMode::Forces => ("Forces", None, "Export Base Map"),
            AppMode::Settings => ("Settings", None, "Saved automatically"),
            AppMode::Map => {
                let battle = self
                    .front_focus
                    .and_then(|id| BATTLES.iter().find(|b| b.id == id))
                    .map_or("Entire front", |b| b.name);
                let period = format!(
                    "{} {} · {battle}",
                    self.front_season.label(),
                    self.front_year
                );
                (map_title.as_str(), Some(period), "Export Base Map")
            }
            AppMode::Mission => (
                match self.mission_view {
                    MissionView::All => "Mission",
                    MissionView::Objectives => "Objectives",
                    MissionView::Weather => "Weather",
                    MissionView::Briefing => "Briefing",
                },
                Some(self.mission.active.label().to_string()),
                "Save Mission As…",
            ),
        };
        let work = self.work_mode();
        let submode = self.recon_submode;
        let mut new_submode = submode;
        let mut tpl_view = self.tpl_view;
        let mut airfield_view = self.airfield_view;
        let air_timer = matches!(self.air_view, AirView::Timer | AirView::Scramble);
        let mut activation_view = if work == AppMode::Exclusive {
            ActivationView::Exclusive
        } else if self.air_view == AirView::Scramble {
            ActivationView::Scramble
        } else {
            ActivationView::Timer
        };
        let activation_before = activation_view;
        let mut exclusive_to_forces = false;
        let exclusive_ready = work == AppMode::Exclusive && shell::all_ok(&self.readiness_checks());
        let (mut load, mut reset, mut add_folder, mut create_mission) =
            (false, false, false, false);
        let mut send: Option<TplSend> = None;
        let mut army_to_units = false;
        let tpl_air = self.tpl_seats.iter().any(|seat| seat.unit.is_air());
        let tpl_ground = self.tpl_seats.iter().any(|seat| !seat.unit.is_air());
        let send_hint = self.tpl_default_send_name();
        let mut send_name = std::mem::take(&mut self.tpl_send_name);
        let army_ready = work == AppMode::Recon
            && submode == ReconSubmode::New
            && shell::all_ok(&self.readiness_checks());
        let mut fighters_to_forces = false;
        let fighters_ready = work == AppMode::Fighter && shell::all_ok(&self.readiness_checks());
        let fighter_side = if crate::aircraft::country_is_nato(self.country) == Some(false) {
            "DPRK"
        } else {
            "NATO"
        };
        // Placing a pack replaces whatever fighters are placed, of either side.
        let placed_fighters = {
            let mut sides: Vec<String> = Vec::new();
            if let Some(layout) = &self.map_fighters {
                sides.push(format!("the {} pack", if layout.eastern { "DPRK" } else { "NATO" }));
            }
            if !self.map_imported_fighters.is_empty() {
                sides.push(format!("{} loaded pack(s)", self.map_imported_fighters.len()));
            }
            (!sides.is_empty()).then(|| sides.join(" and "))
        };
        let checks = self.readiness_checks();
        let generate = shell::page_header(
            ui,
            title,
            file.as_deref(),
            primary,
            shell::all_ok(&checks),
            &checks,
            |ui| match work {
                AppMode::Template => {
                    shell::segmented(
                        ui,
                        &mut tpl_view,
                        &[
                            (TplView::Formation, "1 · Formation"),
                            (TplView::Battle, "2 · Order of battle"),
                        ],
                    );
                }
                AppMode::Recon => {
                    shell::segmented(
                        ui,
                        &mut new_submode,
                        &[
                            (ReconSubmode::New, "New from templates"),
                            (ReconSubmode::Rework, "Rework existing"),
                        ],
                    );
                }
                AppMode::Exclusive => {
                    shell::segmented(
                        ui,
                        &mut activation_view,
                        &[
                            (ActivationView::Timer, "Timer"),
                            (ActivationView::Exclusive, "Exclusive"),
                            (ActivationView::Scramble, "Scramble"),
                        ],
                    );
                }
                AppMode::AirTasking if air_timer => {
                    shell::segmented(
                        ui,
                        &mut activation_view,
                        &[
                            (ActivationView::Timer, "Timer"),
                            (ActivationView::Exclusive, "Exclusive"),
                            (ActivationView::Scramble, "Scramble"),
                        ],
                    );
                }
                AppMode::Airfield => {
                    shell::segmented(
                        ui,
                        &mut airfield_view,
                        &[
                            (AirfieldView::Fields, "Airbases"),
                            (AirfieldView::Scramble, "Scramble"),
                            (AirfieldView::Harvester, "Harvester"),
                        ],
                    );
                }
                _ => {}
            },
            // Right-to-left: the button added last sits leftmost.
            |ui| match work {
                AppMode::Template => {
                    send = tpl_send_menu(ui, &mut send_name, &send_hint, tpl_air, tpl_ground);
                    reset = ui
                        .button("Reset")
                        .on_hover_text("Clear units and options so you can author a new template from scratch. Catalog stays.")
                        .clicked();
                    load = ui
                        .button("Load…")
                        .on_hover_text("Open a .Group to edit it here. Files this mode wrote load as-is; other layouts are rebuilt from units and orders.  (Ctrl O)")
                        .clicked();
                }
                AppMode::Recon => match submode {
                    ReconSubmode::New => {
                        army_to_units = ui
                            .add_enabled(army_ready, egui::Button::new("Send to Forces › Units"))
                            .on_hover_text("Build the army and add it to Forces › Units. No file is saved.")
                            .on_disabled_hover_text("Finish the checks on the right first.")
                            .clicked();
                        add_folder = ui.button("Add folder…").clicked();
                        load = ui
                            .button("Add templates…")
                            .on_hover_text("Ctrl O")
                            .clicked();
                    }
                    ReconSubmode::Rework => {
                        load = ui.button("Add packs…").on_hover_text("Ctrl O").clicked();
                    }
                },
                AppMode::Fighter => {
                    let (label, tip) = match &placed_fighters {
                        Some(placed) => (
                            "Replace placed fighters".to_string(),
                            format!(
                                "Removes {placed} and places this pack in the {fighter_side} zone. Only one fighter layout can be placed at a time. Ctrl Z brings the old one back."
                            ),
                        ),
                        None => (
                            format!("Add {fighter_side} fighters"),
                            format!(
                                "Place this pack in the {fighter_side} zone and list it on Forces. No file is saved."
                            ),
                        ),
                    };
                    fighters_to_forces = ui
                        .add_enabled(fighters_ready, egui::Button::new(label))
                        .on_hover_text(tip)
                        .on_disabled_hover_text("Select at least one aircraft type first.")
                        .clicked();
                    reset = ui
                        .button("Reset")
                        .on_hover_text("Back to the default pack, flights, types, country, altitudes and timers.")
                        .clicked();
                }
                AppMode::Exclusive => {
                    exclusive_to_forces = ui
                        .add_enabled(exclusive_ready, egui::Button::new("Send to Forces"))
                        .on_hover_text("Put these plans in the base map, one active at a time. Forces lists them under Build forces.")
                        .on_disabled_hover_text("Finish the checks on the right first.")
                        .clicked();
                    load = ui
                        .button("Add templates…")
                        .on_hover_text(
                            "Add templates or a generated Exclusive Activation pack.  (Ctrl O)",
                        )
                        .clicked();
                }
                AppMode::Airfield => {
                    load = ui
                        .button("Load airfield…")
                        .on_hover_text("Ctrl O")
                        .clicked();
                }
                AppMode::AirTasking => {
                    load = ui
                        .button("Open package…")
                        .on_hover_text(
                            "Open strike packages built in Template in the Air Support Library. Choose several and they open one after another.  (Ctrl O)",
                        )
                        .clicked();
                }
                AppMode::Map => {
                    create_mission = ui
                        .button("Save Mission As…")
                        .on_hover_text("Write the complete .mission (Mission tab settings, with this base map inside it). Export Base Map writes the base map alone.")
                        .clicked();
                    load = ui
                        .button("Load base map…")
                        .on_hover_text("Reload a previously generated Korea base map: AO, front, attack arrows, units, fighters, air starts, and airfield aircraft. Preview objective markers are not stored. Mission objectives from the Objectives sub-mode are restored.  (Ctrl O)")
                        .clicked();
                }
                AppMode::Settings => {}
                AppMode::Forces => {
                    load = ui
                        .button("Load units…")
                        .on_hover_text("Load army .Group files onto the map. Each file's coalition comes from its vehicles.  (Ctrl O)")
                        .clicked();
                }
                AppMode::Mission => {
                    load = ui
                        .button("Load mission…")
                        .on_hover_text("Open a complete mission this utility wrote, replacing the current map, forces and mission settings.  (Ctrl O)")
                        .clicked();
                }
            },
        );
        self.recon_submode = new_submode;
        self.tpl_view = tpl_view;
        self.airfield_view = airfield_view;
        if activation_view != activation_before {
            self.go_activation(activation_view);
        }
        if exclusive_to_forces {
            self.bomber_in_forces = true;
            let n = self.bomber_slots.len();
            self.status = Status::Info(format!(
                "Sent {n} plan{} to Forces. Export Base Map writes them, one active at a time.",
                if n == 1 { "" } else { "s" }
            ));
        }
        self.tpl_send_name = send_name;
        if let Some(target) = send {
            self.run_io(AppMode::Template, |app| app.send_template(target));
        }
        if army_to_units {
            self.run_io(AppMode::Recon, |app| app.send_army_to_units());
        }
        if fighters_to_forces {
            self.add_fighters_to_forces();
        }
        if reset {
            self.confirm = match work {
                AppMode::Fighter => Some(Confirm::ResetFighter),
                _ if self.tpl_seats.is_empty() => {
                    self.reset_template_confirmed();
                    None
                }
                _ => Some(Confirm::ResetTemplate),
            };
        }
        if add_folder {
            self.add_recon_folder();
        }
        if load {
            self.load_action();
        }
        if generate {
            self.primary_action();
        }
        if create_mission {
            self.run_io(AppMode::Mission, |app| app.create_mission());
        }
    }

    // ── Undo, confirmations, unsaved edits (README §6.3) ──────────────────

    /// Info and error messages describe the last action. Once the tab is
    /// edited after one appeared, it gives way to the tab's idle hint, so the
    /// status bar never reports something stale. Warnings stay until replaced.
    fn age_status(&mut self) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.work_mode() as u8, self.tab_edit_text()).hash(&mut h);
        let fp = h.finish();
        let text = self.status_text();
        if text != self.status_seen {
            self.status_seen = text;
            self.status_fp = fp;
        } else if fp != self.status_fp && matches!(self.status, Status::Info(_) | Status::Error(_))
        {
            self.status = Status::Idle;
            self.status_seen = self.status_text();
            self.status_fp = fp;
        }
    }

    /// The status as one string (`age_status` and tests read it).
    fn status_text(&self) -> String {
        match &self.status {
            Status::Idle => String::new(),
            Status::Info(m) | Status::Error(m) => m.clone(),
            Status::Warn { lead, items } => format!("{lead}{}", items.join("|")),
        }
    }

    /// Everything a user can edit on the current tab, as text (selection excluded).
    fn tab_edit_text(&self) -> String {
        match self.work_mode() {
            AppMode::Template => self.tpl_fingerprint(),
            AppMode::Map => self.map_fingerprint(),
            AppMode::Recon => {
                let slots = match self.recon_submode {
                    ReconSubmode::New => &self.recon_slots,
                    ReconSubmode::Rework => &self.recon_rework,
                };
                format!(
                    "{}{:?}{:?}",
                    self.recon_submode == ReconSubmode::New,
                    slots
                        .iter()
                        .map(|s| (
                            &s.path,
                            s.kind,
                            &s.selected_triggers,
                            s.influence,
                            &s.restore_start
                        ))
                        .collect::<Vec<_>>(),
                    (
                        self.recon_total,
                        self.recon_percent,
                        self.recon_strip_randomizer,
                        self.recon_keep_positions,
                        self.recon_eastern
                    )
                )
            }
            AppMode::Exclusive => format!(
                "{:?}{}",
                self.bomber_slots
                    .iter()
                    .map(|s| (&s.path, &s.selected_triggers, s.selected_completion))
                    .collect::<Vec<_>>(),
                self.bomber_keep_positions
            ),
            AppMode::Fighter => format!(
                "{:?}",
                (
                    (
                        self.linked_groups,
                        self.flight_count,
                        self.max_in_flight,
                        self.country
                    ),
                    (
                        &self.type_enabled,
                        &self.type_skill,
                        &self.custom_path,
                        &self.fighter_overrides
                    ),
                    (
                        self.cooldown,
                        self.reinforcement,
                        self.delete_orders,
                        self.altitude_min,
                        self.altitude_max
                    ),
                )
            ),
            AppMode::Airfield => format!("{:?}{}", self.airfield_path, self.airfield_western),
            AppMode::Mission => {
                let pkg = &self.mission.package;
                format!(
                    "{:?}{}{}{}{}{}{}{}{}{}{}{}{}",
                    self.mission.active as u8,
                    pkg.title,
                    pkg.hour,
                    pkg.minute,
                    pkg.clouds.index(),
                    pkg.cloud_base_m,
                    pkg.prec_level,
                    pkg.wind_from_deg,
                    pkg.wind_speed_mps,
                    pkg.temperature_c,
                    pkg.pressure_mmhg,
                    pkg.climate_custom,
                    pkg.briefing.text
                )
            }
            AppMode::Forces => self.map_fingerprint(),
            AppMode::Settings => self.settings_text(),
            AppMode::AirTasking => format!(
                "{:?}",
                (
                    self.map_missions
                        .iter()
                        .filter(|mission| mission.air_task)
                        .map(|mission| {
                            (
                                mission.name.clone(),
                                mission.eastern,
                                mission.target_x as i64,
                                mission.target_z as i64,
                                mission.air_enabled,
                                mission.air_runs,
                                mission.air_weight,
                                mission.cap_minutes,
                                mission.air_start_min,
                            )
                        })
                        .collect::<Vec<_>>(),
                    self.air_options.trigger,
                    self.air_options.first_delay_min,
                    self.air_options.period_min,
                    self.air_options.quiet_pct,
                    self.air_options.zone_chance_pct,
                    self.air_options.budget,
                    self.air_options.nato_active,
                    self.air_options.dprk_active,
                    self.air_options.extension_min,
                    self.air_options.window_min,
                )
            ),
        }
    }

    /// Drop the current tab's undo snapshot once the tab is edited after it
    /// (shell::Undo::settle). Only cheap fields go into the fingerprint.
    fn settle_undo(&mut self) {
        use std::hash::{Hash, Hasher};
        fn hash(text: String) -> u64 {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            text.hash(&mut h);
            h.finish()
        }
        match self.work_mode() {
            AppMode::Template => {
                let fp = hash(self.tpl_fingerprint());
                self.tpl_undo.settle(fp);
            }
            AppMode::Recon => {
                let slots = match self.recon_submode {
                    ReconSubmode::New => &self.recon_slots,
                    ReconSubmode::Rework => &self.recon_rework,
                };
                let fp = hash(format!(
                    "{}{:?}",
                    self.recon_submode == ReconSubmode::New,
                    slots
                        .iter()
                        .map(|s| (
                            &s.path,
                            s.kind,
                            &s.selected_triggers,
                            s.influence,
                            &s.restore_start
                        ))
                        .collect::<Vec<_>>()
                ));
                self.recon_undo.settle(fp);
            }
            AppMode::Exclusive => {
                let fp = hash(format!(
                    "{:?}",
                    self.bomber_slots
                        .iter()
                        .map(|s| (&s.path, &s.selected_triggers, s.selected_completion))
                        .collect::<Vec<_>>()
                ));
                self.bomber_undo.settle(fp);
            }
            // The map history settles on its own (`settle_map_history`).
            AppMode::Map
            | AppMode::Fighter
            | AppMode::Airfield
            | AppMode::AirTasking
            | AppMode::Mission
            | AppMode::Forces
            | AppMode::Settings => {}
        }
    }

    /// The undo label shown in the status bar for the current tab.
    fn undo_label(&self) -> Option<&str> {
        match self.work_mode() {
            AppMode::Template => self.tpl_undo.label(),
            AppMode::Recon => self.recon_undo.label(),
            AppMode::Exclusive => self.bomber_undo.label(),
            // Placement edits made from Mission Tasking, including Automatic
            // fighters, live on the map stack.
            AppMode::Map | AppMode::AirTasking | AppMode::Fighter | AppMode::Forces => {
                self.map_undo_label()
            }
            AppMode::Airfield | AppMode::Mission | AppMode::Settings => None,
        }
    }

    /// Ctrl Z, the status bar's Undo and the Map palette's Undo. On Map it
    /// undoes the last action: a drawing (the drawn-mark undo) or a Clear.
    fn undo_current_tab(&mut self) {
        let label = self.undo_label().map(str::to_owned);
        match self.work_mode() {
            AppMode::Template => {
                if let Some(s) = self.tpl_undo.take() {
                    self.tpl_restore(s);
                    self.sync_template_waypoint_speed();
                }
            }
            AppMode::Recon => {
                if let Some((sub, slots)) = self.recon_undo.take() {
                    match sub {
                        ReconSubmode::New => self.recon_slots = slots,
                        ReconSubmode::Rework => self.recon_rework = slots,
                    }
                }
            }
            AppMode::Exclusive => {
                if let Some((slots, selected)) = self.bomber_undo.take() {
                    self.bomber_slots = slots;
                    // Undo selects the plan that came back, not its neighbour.
                    self.bomber_selected = selected;
                }
            }
            AppMode::Map | AppMode::AirTasking | AppMode::Fighter | AppMode::Forces => {
                if self.undo_map_step().is_none() {
                    return;
                }
            }
            AppMode::Airfield | AppMode::Mission | AppMode::Settings => return,
        }
        if let Some(label) = label {
            self.status = Status::Info(format!("Undone: {label}."));
        }
    }

    /// Ctrl Y and the Map palette's Redo. Only the map history has redo.
    fn redo_current_tab(&mut self) {
        if matches!(
            self.work_mode(),
            AppMode::Map | AppMode::AirTasking | AppMode::Fighter | AppMode::Forces
        ) {
            if let Some(label) = self.redo_map_step() {
                self.status = Status::Info(format!("Redone: {label}."));
            }
        }
    }

    /// The current state counts as saved (startup, Load, Generate, Reset).
    fn mark_saved(&mut self, mode: AppMode) {
        match mode {
            AppMode::Template => self.tpl_saved = self.tpl_fingerprint(),
            AppMode::Map => self.map_saved = self.map_fingerprint(),
            AppMode::Mission => self.mission_saved = self.mission_fingerprint(),
            _ => {}
        }
    }

    /// The whole mission: the map's state plus title, clock, weather and briefing.
    fn mission_fingerprint(&self) -> String {
        format!("{}|{:?}", self.map_fingerprint(), self.mission.package)
    }

    fn is_dirty(&self, mode: AppMode) -> bool {
        match mode {
            AppMode::Template => {
                !self.tpl_seats.is_empty() && self.tpl_fingerprint() != self.tpl_saved
            }
            AppMode::Map => self.map_fingerprint() != self.map_saved,
            // Before the first save or load, the map's own state decides.
            AppMode::Mission if self.mission_saved.is_empty() => self.is_dirty(AppMode::Map),
            AppMode::Mission => self.mission_fingerprint() != self.mission_saved,
            _ => false,
        }
    }

    /// Runs a Load / Generate and marks the tab saved if it reported success.
    /// The status is cleared first, so the signal is "`f` reported a result
    /// that is not an error" — a second identical Generate counts too. A
    /// cancelled dialog reports nothing and keeps the previous status.
    fn run_io(&mut self, mode: AppMode, f: impl FnOnce(&mut Self)) {
        let before = std::mem::take(&mut self.status);
        f(self);
        match self.status {
            Status::Idle => self.status = before,
            Status::Error(_) => {}
            Status::Info(_) | Status::Warn { .. } => self.mark_saved(mode),
        }
    }

    fn confirm_dialogs(&mut self, ctx: &egui::Context) {
        let Some(kind) = self.confirm else {
            return;
        };
        let (title, body, button) = match kind {
            Confirm::ResetTemplate => {
                let orders: usize = self.tpl_seats.iter().map(|s| s.orders.len()).sum();
                (
                    "Reset the template?",
                    format!(
                        "This clears {} units, {orders} orders and the placement settings. The catalog stays. You can undo with Ctrl Z.",
                        self.tpl_seats.len()
                    ),
                    "Reset",
                )
            }
            Confirm::ResetFighter => (
                "Reset Automatic Fighters?",
                "This sets linked groups, flights, aircraft types and skills, country, altitudes and timers back to their defaults.".to_string(),
                "Reset",
            ),
            Confirm::LoadTemplate => (
                "Replace the template?",
                "The template has edits that are not in a generated file. Loading replaces them. You can undo with Ctrl Z.".to_string(),
                "Load…",
            ),
            Confirm::LoadBaseMap => (
                "Replace the map?",
                "The map has changes that are not in a generated base map. Loading replaces the AO, front, arrows and placed forces.".to_string(),
                "Load…",
            ),
            Confirm::LoadMission => {
                let mut open = true;
                match shell::confirm_dialog3(
                    ctx,
                    &mut open,
                    "Open another mission?",
                    "This mission has changes that are not saved. Opening another replaces the map, forces, objectives, airfields and mission settings.",
                    "Save mission first",
                    "Open without saving",
                ) {
                    shell::Choice3::First => {
                        self.status = Status::Idle;
                        self.create_mission();
                        if matches!(self.status, Status::Info(_) | Status::Warn { .. }) {
                            self.mark_saved(AppMode::Mission);
                            self.load_mission_now();
                        }
                    }
                    shell::Choice3::Second => self.load_mission_now(),
                    shell::Choice3::None => {}
                }
                if !open {
                    self.confirm = None;
                }
                return;
            }
            Confirm::ResetAll => (
                "Clear everything?",
                "This wipes the units, the map, missions, airfields, and everything else set for the current mission, as if the utility were restarted. Settings (folders and harvester options) are kept. You can then load a group or mission, or start from scratch.".to_string(),
                "Clear",
            ),
        };
        let mut open = true;
        if shell::confirm_dialog(ctx, &mut open, title, &body, button) {
            match kind {
                Confirm::ResetTemplate => self.reset_template_confirmed(),
                Confirm::ResetFighter => self.reset_fighter_pack(),
                Confirm::ResetAll => self.reset_utility(),
                Confirm::LoadTemplate => self.load_template_now(),
                Confirm::LoadBaseMap => self.run_io(AppMode::Map, |s| s.load_base_map()),
                Confirm::LoadMission => {}
            }
        }
        if !open {
            self.confirm = None;
        }
    }

    // ── Army Generator (README §5.2) ───────────────────────────────────────

    fn recon_page(&mut self, ctx: &egui::Context) {
        self.ensure_map_assets(ctx);
        side_panel(ctx, "recon_left", true, 330.0, |ui| {
            self.recon_templates_panel(ui)
        });
        side_panel(ctx, "recon_right", false, 300.0, |ui| {
            self.recon_settings_panel(ui)
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("recon_center")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    self.recon_center(ui);
                });
        });
    }

    fn recon_templates_panel(&mut self, ui: &mut egui::Ui) {
        let rework = self.recon_submode == ReconSubmode::Rework;
        if !rework {
            self.recon_folder_section(ui);
        }
        let n = if rework {
            self.recon_rework.len()
        } else {
            self.recon_slots.len()
        };
        shell::section_title(
            ui,
            &format!("Templates · {n}"),
            (!rework && n > 0).then_some("click a type to change it"),
        );
        if n == 0 {
            shell::hint(
                ui,
                if rework {
                    "Add the Random Ground Units packs this utility exported with Add packs… (Ctrl O)."
                } else {
                    "Add ground-unit .Group templates, or a folder of them, with Add templates… (Ctrl O)."
                },
                false,
            );
            return;
        }
        let side = shell::Side::from_eastern(self.recon_eastern);
        let removed = if rework {
            recon_slot_list(ui, &mut self.recon_rework, None, None, side)
        } else {
            let icons = self.type_icons(self.recon_eastern);
            recon_slot_list(ui, &mut self.recon_slots, None, Some(icons), side)
        };
        if let Some(i) = removed {
            let (sub, slots) = if rework {
                (ReconSubmode::Rework, &mut self.recon_rework)
            } else {
                (ReconSubmode::New, &mut self.recon_slots)
            };
            self.recon_undo.record(
                format!("Removed {}", slots[i].info.name),
                (sub, slots.clone()),
            );
            slots.remove(i);
        }
    }

    /// The .Group files in the Army Generator folder (Settings), each with
    /// Add, and Add all.
    fn recon_folder_section(&mut self, ui: &mut egui::Ui) {
        let files = self.folder_groups(&self.army_folder);
        let fresh: Vec<PathBuf> = files
            .iter()
            .filter(|path| !self.recon_slots.iter().any(|slot| &slot.path == *path))
            .cloned()
            .collect();
        let summary = format!("{} file{}", files.len(), if files.len() == 1 { "" } else { "s" });
        let mut add: Vec<PathBuf> = Vec::new();
        let mut settings = false;
        shell::settings_section(
            ui,
            "army_folder",
            "Army Generator folder",
            &summary,
            self.recon_slots.is_empty(),
            |ui| {
                if files.is_empty() {
                    shell::hint(ui, "No .Group files at the top of this folder.", false);
                }
                for path in &files {
                    let name = path.file_stem().and_then(|n| n.to_str()).unwrap_or("group");
                    let added = !fresh.contains(path);
                    ui.horizontal(|ui| {
                        let width = (ui.available_width() - 76.0).max(40.0);
                        ui.add_sized([width, 18.0], egui::Label::new(name).truncate())
                            .on_hover_text(path.display().to_string());
                        if ui
                            .add_enabled(
                                !added,
                                egui::Button::new(if added { "Added" } else { "+ Add" })
                                    .min_size(Vec2::new(68.0, 28.0)),
                            )
                            .clicked()
                        {
                            add.push(path.clone());
                        }
                    });
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!fresh.is_empty(), egui::Button::new("Add all"))
                        .on_hover_text("Add every template in the folder that is not listed yet")
                        .clicked()
                    {
                        add.extend(fresh.iter().cloned());
                    }
                    settings = shell::link(ui, "Folder in Settings ›").clicked();
                });
            },
        );
        if settings {
            self.go_page(Page::Settings);
        }
        if !add.is_empty() {
            self.add_recon_paths(add);
        }
        ui.add_space(6.0);
    }

    fn recon_center(&mut self, ui: &mut egui::Ui) {
        let rework = self.recon_submode == ReconSubmode::Rework;
        let sentence = if rework {
            "Reworks packs this utility exported: copies stay where they are and get a new activate mix."
        } else {
            "Copies templates onto a 10 km parking grid and picks which copies activate each mission."
        };
        if shell::hint(ui, sentence, true) {
            self.open_help(HelpTopic::Recon);
        }
        ui.add_space(8.0);
        let empty = if rework {
            self.recon_rework.is_empty()
        } else {
            self.recon_slots.is_empty()
        };
        if empty {
            let label = if rework {
                "Add packs…"
            } else {
                "Add templates…"
            };
            if empty_state(ui, &format!("{label} to begin."), label) {
                self.load_action();
            }
            return;
        }
        self.recon_army_mix(ui);
        if !rework {
            ui.add_space(10.0);
            self.recon_parking_grid(ui);
        }
    }

    /// Everything that decides how many copies there are and which start, in
    /// one block: Templates to create, Activate ratio, and each template's
    /// influence (Rework: each pack's Activate %), with the result per row.
    fn recon_army_mix(&mut self, ui: &mut egui::Ui) {
        let rework = self.recon_submode == ReconSubmode::Rework;
        let strip = self.recon_strip_randomizer;
        let verb = if strip { "spawn" } else { "activate" };
        shell::section_title(ui, "Army mix", Some(if rework { "per pack" } else { "per template" }));
        ui.spacing_mut().slider_width = 180.0;
        egui::Grid::new("recon_mix_totals")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                if !rework {
                    ui.label("Total copies");
                    ui.add(
                        egui::Slider::new(&mut self.recon_total, 1..=64).trailing_fill(true),
                    )
                    .on_hover_text("Copies in the pack, shared out by influence.");
                    ui.end_row();
                }
                if !strip {
                    // In Rework the slider sets every pack at once.
                    let mixed = rework
                        && self
                            .recon_rework
                            .iter()
                            .any(|slot| slot.influence != self.recon_percent);
                    ui.label(if rework {
                        if mixed { "Set all packs to · now mixed" } else { "Set all packs to" }
                    } else {
                        "Activate ratio"
                    });
                    let changed = ui
                        .add(
                            egui::Slider::new(&mut self.recon_percent, 1..=100)
                                .suffix("%")
                                .trailing_fill(true),
                        )
                        .on_hover_text(if rework {
                            "Moving it sets every pack's Activate % and replaces the ones set per pack. Adjust one pack in its row."
                        } else {
                            "Share of each type's copies that start."
                        })
                        .changed();
                    if changed && rework {
                        for slot in &mut self.recon_rework {
                            slot.influence = self.recon_percent;
                        }
                    }
                    ui.end_row();
                }
            });
        if strip {
            shell::hint(ui, "Spawn all copies is on: every copy starts.", false);
        }
        ui.add_space(6.0);
        let icons = self.type_icons(self.recon_eastern);
        let bold = |text: &str| RichText::new(text).font(FontId::new(12.0, theme::bold_family()));
        let mut placed = 0usize;
        let mut live = 0usize;
        if rework {
            egui::Grid::new("recon_mix")
                .num_columns(4)
                .striped(true)
                .spacing([14.0, 6.0])
                .show(ui, |ui| {
                    ui.label(bold("Pack"));
                    ui.label(bold("On map"));
                    ui.label(bold("Activate %"));
                    ui.label(bold(if strip { "Spawn" } else { "Activate" }));
                    ui.end_row();
                    for slot in &mut self.recon_rework {
                        let n = slot.detected.unwrap_or(0);
                        ui.add(egui::Label::new(&slot.info.name).truncate());
                        ui.label(n.to_string());
                        ui.add_enabled(
                            !strip,
                            egui::Slider::new(&mut slot.influence, 1..=100)
                                .suffix("%")
                                .trailing_fill(true),
                        );
                        let mix = TypeMix::from_copies(n, slot.influence.clamp(1, 100));
                        let act = if strip { mix.copies } else { mix.activate };
                        placed += mix.copies;
                        live += act;
                        ui.label(act.to_string());
                        ui.end_row();
                    }
                });
        } else {
            let weights: Vec<u32> = self.recon_slots.iter().map(|s| s.influence).collect();
            let mix = allocate_mix(&weights, self.recon_total as usize, self.recon_percent);
            egui::Grid::new("recon_mix")
                .num_columns(5)
                .striped(true)
                .spacing([14.0, 6.0])
                .show(ui, |ui| {
                    ui.label("");
                    ui.label(bold("Name"));
                    ui.label(bold("Influence"));
                    ui.label(bold("Placed"));
                    ui.label(bold(if strip { "Spawn" } else { "Activate" }));
                    ui.end_row();
                    for (slot, m) in self.recon_slots.iter_mut().zip(mix.iter()) {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                        if let Some(tex) = &icons[slot.kind.index()] {
                            ui.painter().image(
                                tex.id(),
                                rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        ui.add(egui::Label::new(&slot.info.name).truncate())
                            .on_hover_text(slot.kind.label());
                        ui.add(egui::Slider::new(&mut slot.influence, 0..=100).trailing_fill(true))
                            .on_hover_text("Relative share of the copies this template gets.");
                        let act = if strip { m.copies } else { m.activate };
                        placed += m.copies;
                        live += act;
                        ui.label(m.copies.to_string());
                        ui.label(act.to_string());
                        ui.end_row();
                    }
                });
        }
        ui.add_space(6.0);
        if placed > 0 {
            ui.label(
                RichText::new(format!("{live} of {placed} copies will {verb}."))
                    .font(FontId::new(13.0, theme::bold_family()))
                    .color(c::ACCENT_800),
            );
        }
        if !strip {
            let text = if rework {
                "Copies stay where they are. Each pack's Activate % runs its own waterfall."
            } else {
                "Activate ratio applies per type, not to the pack total."
            };
            if shell::hint(ui, text, true) {
                self.open_help(HelpTopic::Recon);
            }
        }
    }

    /// Schematic of the parking grid: one square block per template, sized
    /// to its copies (2×2 for 4, 3×3 for 9). Each copy is drawn with its
    /// template's unit-type icon; copies that stay inactive are faded.
    fn recon_parking_grid(&mut self, ui: &mut egui::Ui) {
        shell::section_title(ui, "Parking grid · 10 km cells from 40000, 40000", None);
        if self.recon_keep_positions {
            shell::hint(
                ui,
                "Keep loaded positions is on: copies stay where they were authored.",
                false,
            );
            return;
        }
        let weights: Vec<u32> = self.recon_slots.iter().map(|s| s.influence).collect();
        let mix = allocate_mix(&weights, self.recon_total as usize, self.recon_percent);
        let strip = self.recon_strip_randomizer;
        let side = shell::Side::from_eastern(self.recon_eastern);
        let icons = self.type_icons(self.recon_eastern);
        const CELL: f32 = 26.0;
        const BLOCK_GAP: f32 = 16.0;
        let blocks: Vec<(String, UnitKind, usize, usize)> = self
            .recon_slots
            .iter()
            .zip(&mix)
            .filter(|(_, m)| m.copies > 0)
            .map(|(slot, m)| {
                let live = if strip { m.copies } else { m.activate };
                (slot.info.name.clone(), slot.kind, m.copies, live)
            })
            .collect();
        let max_side = blocks
            .iter()
            .map(|(_, _, n, _)| (*n as f32).sqrt().ceil() as usize)
            .max()
            .unwrap_or(1);
        let block_w = (max_side as f32 * CELL).max(132.0) + BLOCK_GAP;
        let per_row = ((ui.available_width() / block_w).floor() as usize).max(1);
        let rows = blocks.len().div_ceil(per_row).max(1);
        let row_h = max_side as f32 * CELL + 44.0;
        let (rect, _) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), rows as f32 * row_h),
            Sense::hover(),
        );
        let p = ui.painter_at(rect);
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        for (bi, (name, kind, copies, live)) in blocks.iter().enumerate() {
            let side_n = (*copies as f32).sqrt().ceil() as usize;
            let origin = rect.min
                + Vec2::new(
                    (bi % per_row) as f32 * block_w,
                    (bi / per_row) as f32 * row_h,
                );
            for k in 0..side_n * side_n {
                let cell = Rect::from_min_size(
                    origin + Vec2::new((k % side_n) as f32 * CELL, (k / side_n) as f32 * CELL),
                    Vec2::splat(CELL),
                );
                p.rect_stroke(
                    cell,
                    0.0,
                    Stroke::new(1.0_f32, c::NEUTRAL_400),
                    egui::StrokeKind::Inside,
                );
                if k >= *copies {
                    continue;
                }
                let tint = if k < *live {
                    Color32::WHITE
                } else {
                    Color32::from_white_alpha(70)
                };
                match &icons[kind.index()] {
                    Some(tex) => {
                        p.image(tex.id(), cell.shrink(2.0), uv, tint);
                    }
                    None => shell::paint_side_marker(&p, cell.center(), 10.0, side),
                }
            }
            let text_w = block_w - BLOCK_GAP;
            let label_at = origin + Vec2::new(0.0, side_n as f32 * CELL + 4.0);
            p.with_clip_rect(Rect::from_min_size(label_at, Vec2::new(text_w, 36.0)))
                .text(
                    label_at,
                    Align2::LEFT_TOP,
                    name,
                    FontId::proportional(12.0),
                    c::NEUTRAL_800,
                );
            let verb = if strip { "spawn" } else { "active" };
            p.with_clip_rect(Rect::from_min_size(label_at, Vec2::new(text_w, 36.0)))
                .text(
                    label_at + Vec2::new(0.0, 16.0),
                    Align2::LEFT_TOP,
                    format!("{} · {live} of {copies} {verb}", kind.label()),
                    FontId::proportional(12.0),
                    c::NEUTRAL_700,
                );
        }
        if !strip && !blocks.is_empty() {
            shell::hint(ui, "Faded copies are placed but stay inactive until the randomizer picks them.", false);
        }
    }

    fn recon_settings_panel(&mut self, ui: &mut egui::Ui) {
        let rework = self.recon_submode == ReconSubmode::Rework;
        shell::section_title(ui, "Preview icons", None);
        shell::segmented(
            ui,
            &mut self.recon_eastern,
            &[(true, "DPRK"), (false, "NATO")],
        );
        shell::hint(
            ui,
            "Sets the preview icons on this page only. The side sent to Forces comes from each template's vehicles.",
            false,
        );
        if !rework {
            ui.add_space(4.0);
            ui.label("Import new templates as");
            self.unit_kind_picker(ui);
        }
        ui.add_space(6.0);
        ui.separator();
        shell::section_title(ui, "Copies", None);
        if rework {
            ui.checkbox(
                &mut self.recon_strip_randomizer,
                "Spawn all copies (no randomizer)",
            );
            if self.recon_strip_randomizer {
                shell::hint(
                    ui,
                    "Every copy starts. Pick what Mission Begin fires for each pack below.",
                    false,
                );
            }
            let detected_total: usize = self.recon_rework.iter().filter_map(|s| s.detected).sum();
            ui.label(format!("{detected_total} groups detected on the map"));
        } else {
            ui.checkbox(
                &mut self.recon_strip_randomizer,
                "Spawn all copies (no randomizer)",
            );
            if self.recon_strip_randomizer {
                shell::hint(
                    ui,
                    "Every copy keeps its Mission Begin chain and starts.",
                    false,
                );
            }
            ui.checkbox(&mut self.recon_keep_positions, "Keep loaded positions");
        }
        shell::hint(
            ui,
            "Total copies, Activate ratio and influence are in Army mix, in the middle.",
            false,
        );
        recon_dserver_note(ui);
        ui.add_space(4.0);
        ui.separator();
        let summary = format!(
            "Start {} s · {} ms apart",
            self.recon_start_delay_s, self.recon_group_delay_ms
        );
        shell::settings_section(ui, "recon_timing", "Timing", &summary, false, |ui| {
            let strip = self.recon_strip_randomizer;
            if strip {
                // Disabled, not hidden: the values come back with the randomizer.
                shell::hint(ui, "Timing applies only with the randomizer.", false);
            }
            ui.add_enabled_ui(!strip, |ui| self.recon_timing_sliders(ui));
        });
        if rework && self.recon_strip_randomizer && !self.recon_rework.is_empty() {
            shell::section_title(ui, "Reconnect Mission Begin", None);
            let detected_total: usize = self.recon_rework.iter().filter_map(|s| s.detected).sum();
            for (i, slot) in self.recon_rework.iter_mut().enumerate() {
                if slot.restore_start.is_empty() {
                    if let Some(c) = slot.info.suggested_restore() {
                        slot.restore_start = c.name.clone();
                    }
                }
                let selected = slot.restore_start.clone();
                ui.label(
                    RichText::new(&slot.info.name).font(FontId::new(13.0, theme::bold_family())),
                );
                egui::ComboBox::from_id_salt(format!("restore_start_{i}"))
                    .selected_text(if selected.is_empty() {
                        "Select a timer or checkzone".to_string()
                    } else {
                        selected
                    })
                    .width(ui.available_width() - 8.0)
                    .show_ui(ui, |ui| {
                        for choice in &slot.info.restore_starts {
                            let kind = match choice.kind {
                                RestoreKind::Timer => "Timer",
                                RestoreKind::CheckZone => "CheckZone",
                            };
                            let rec = if choice.recommended {
                                "  (recommended)"
                            } else {
                                ""
                            };
                            let label = format!("{}  [{kind}]{rec}", choice.name);
                            if ui
                                .selectable_label(slot.restore_start == choice.name, label)
                                .clicked()
                            {
                                slot.restore_start = choice.name.clone();
                            }
                        }
                    });
                if let Some(c) = slot
                    .info
                    .restore_starts
                    .iter()
                    .find(|c| c.name == slot.restore_start)
                {
                    ui.label(RichText::new(&c.hint).small().color(c::WARN_TEXT));
                }
                ui.add_space(4.0);
            }
            ui.label(
                RichText::new(format!(
                    "All {detected_total} copies will start (no randomizer)."
                ))
                .font(FontId::new(13.0, theme::bold_family()))
                .color(c::ACCENT_800),
            );
        }
    }

    fn recon_timing_sliders(&mut self, ui: &mut egui::Ui) {
        labeled_slider(
            ui,
            "Start delay (s)",
            &mut self.recon_start_delay_s,
            0..=180,
        );
        shell::hint(
            ui,
            "Wait after Mission Begin, so several Army Generator packs do not all fire at t=0.",
            false,
        );
        labeled_slider(
            ui,
            "Delay between groups (ms)",
            &mut self.recon_group_delay_ms,
            0..=5000,
        );
        shell::hint(
            ui,
            "Each following type waits this long so MCU load does not spike.",
            false,
        );
    }

    // ── Fighter Pack (README §5.3) ─────────────────────────────────────────

    fn fighter_page(&mut self, ctx: &egui::Context) {
        self.ensure_map_assets(ctx);
        self.fighter_overrides.truncate(self.flight_count.clamp(1, 10) as usize);
        side_panel(ctx, "fighter_left", true, 320.0, |ui| {
            self.fighter_types_panel(ui)
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            paint_blueprint_grid(ui.painter(), ui.max_rect());
            egui::ScrollArea::vertical()
                .id_salt("fighter_center")
                .auto_shrink([false, false])
                .show(ui, |ui| self.fighter_preview(ui));
        });
    }

    fn fighter_flight_config(&self) -> FlightConfig {
        let (type_ids, type_skills) = self.selected_types();
        FlightConfig {
            flight_count: self.flight_count,
            max_in_flight: self.max_in_flight,
            type_ids,
            type_skills,
            country: self.country,
            cooldown: self.cooldown,
            reinforcement: self.reinforcement,
            delete_orders: self.delete_orders,
            altitude_min: self.altitude_min,
            altitude_max: self.altitude_max,
            overrides: self.fighter_overrides.clone(),
        }
    }

    /// The big map fighter icon for a country's side (none for other countries).
    fn fighter_icon(&self, country: i32) -> Option<TextureHandle> {
        match seat_side(country) {
            Some(shell::Side::Dprk) => self.fighter_tex_east.clone(),
            Some(shell::Side::Nato) => self.fighter_tex_nato.clone(),
            None => None,
        }
    }

    /// "MiG-15bis×6, La-11×4": the aircraft Group 1 will hold, by type.
    fn fighter_mix_label(&self) -> String {
        let mut mix: Vec<(&'static str, usize)> = Vec::new();
        for flight in crate::flights::preview_flights(&self.fighter_flight_config()) {
            match mix.iter_mut().find(|(label, _)| *label == flight.type_label) {
                Some((_, n)) => *n += flight.seats.len(),
                None => mix.push((flight.type_label, flight.seats.len())),
            }
        }
        mix.iter()
            .map(|(label, n)| format!("{label}×{n}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Left column: the pack, then types, country, altitude, timers and the
    /// custom template. Placing is Add to Forces in the header.
    fn fighter_types_panel(&mut self, ui: &mut egui::Ui) {
        self.fighter_pack_controls(ui);
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
        self.fighter_settings_panel(ui);
    }

    fn fighter_aircraft_types(&mut self, ui: &mut egui::Ui) {
        let n = self.type_enabled.iter().filter(|e| **e).count();
        shell::section_title(ui, &format!("Aircraft types · {n} selected"), None);
        shell::hint(
            ui,
            "Flights cycle through the selected types. Lead skill ≥ wingman.",
            false,
        );
        ui.add_space(4.0);
        ui.spacing_mut().slider_width = 90.0;
        for (i, ac) in AIRCRAFT_TYPES.iter().enumerate() {
            ui.scope(|ui| {
                if !self.type_enabled[i] {
                    ui.set_opacity(0.55);
                }
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.type_enabled[i], ac.label);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled(
                            self.type_enabled[i],
                            egui::Slider::new(&mut self.type_skill[i], 0..=4)
                                .integer()
                                .trailing_fill(true),
                        )
                        .on_hover_text("Skill 0–4 for this type's leads");
                    });
                });
            });
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Skill 0–4").small().color(c::NEUTRAL_700));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if shell::link(ui, "Select all").clicked() {
                    self.type_enabled.iter_mut().for_each(|e| *e = true);
                }
            });
        });
        if n == 0 {
            shell::warning(ui, "Select at least one aircraft type.");
        }
    }

    fn fighter_pack_controls(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().slider_width = 110.0;
        shell::section_title(ui, "Pack", None);
        labeled_slider(ui, "Linked groups", &mut self.linked_groups, 1..=10);
        stepped_count(ui, "Flights", &mut self.flight_count, 1..=10);
        stepped_count(ui, "Max in a flight", &mut self.max_in_flight, 1..=8);
        if shell::hint(ui, "Each flight is one randomizer slot.", true) {
            self.open_help(HelpTopic::Fighter);
        }
        labeled_slider(ui, "Groups at once", &mut self.fighter_waves, 1..=6);
        ui.checkbox(
            &mut self.fighter_fill,
            format!("Fill AO (up to {} at once)", crate::mapfighters::MAX_PACKS),
        )
        .on_hover_text(
            "Cover the whole coalition zone at Zone In spacing, including narrow parts. Groups at once split the spots evenly, up to 8 packs.",
        );
        shell::hint(
            ui,
            "Groups at once and Fill AO set how Add to Forces places the pack.",
            false,
        );
    }

    fn fighter_preview(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        shell::section_title(ui, "Pack preview", None);
        // No types: generation would refuse, so do not preview the fallback type.
        if self.selected_types().0.is_empty() {
            ui.label("Select at least one aircraft type to preview the pack.");
            return;
        }
        let flights = crate::flights::preview_flights(&self.fighter_flight_config());
        let total: usize = flights.iter().map(|f| f.seats.len()).sum();
        let groups = self.linked_groups.max(1) as usize;
        let custom = self
            .custom_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str());
        ui.label(Self::fighter_pack_sentence(custom, groups));
        ui.add_space(12.0);
        let icon = self.fighter_icon(self.country);
        Self::fighter_group_cards(ui, groups, total, self.country, icon.as_ref());
        ui.add_space(12.0);

        let sizes: Vec<String> = flights.iter().map(|f| f.seats.len().to_string()).collect();
        let base_sizes = crate::flights::flight_sizes(
            self.flight_count.clamp(1, 10) as usize,
            self.max_in_flight.clamp(1, 8) as usize,
        );
        let edited = self.fighter_overrides.iter().any(|o| !o.is_empty());
        let mut edits: Vec<(usize, crate::flights::FlightOverride)> = Vec::new();
        let mut reset_all = false;
        shell::blueprint(ui, c::DIVIDER, |ui| {
            shell::section_title(
                ui,
                "Group 1 · flights",
                Some(&format!("{total} aircraft · sizes {}", sizes.join("/"))),
            );
            ui.horizontal(|ui| {
                shell::hint(
                    ui,
                    "Change a flight's aircraft or altitude here. Every linked group copies Group 1.",
                    false,
                );
                if edited {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        reset_all = shell::link(ui, "Reset all flights")
                            .on_hover_text("Back to what the pack settings give")
                            .clicked();
                    });
                }
            });
            // Stripes are painted by hand across the full table width; the
            // grid's own stripes stop at its last column.
            let table_w = ui.available_width();
            let row_gap = 6.0;
            egui::Grid::new("fighter_flights")
                .num_columns(6)
                .spacing([18.0, row_gap])
                .show(ui, |ui| {
                    for h in ["Flight", "Type", "Aircraft", "Role", "Altitude", ""] {
                        ui.label(RichText::new(h).font(FontId::new(12.0, theme::bold_family())));
                    }
                    ui.end_row();
                    let left = ui.max_rect().left();
                    let stripe = ui.visuals().faint_bg_color;
                    for (f, fl) in flights.iter().enumerate() {
                        let (low, high) = Self::flight_element_altitudes(&fl.seats);
                        let slot = (f % 2 == 0).then(|| ui.painter().add(egui::Shape::Noop));
                        let top = ui.cursor().top();
                        let current = self.fighter_overrides.get(f).copied().unwrap_or_default();
                        if let Some(changed) = Self::fighter_flight_row(
                            ui,
                            f,
                            fl,
                            low,
                            high,
                            current,
                            base_sizes.get(f).copied().unwrap_or(1),
                        ) {
                            edits.push((f, changed));
                        }
                        if let Some(slot) = slot {
                            let bottom = ui.cursor().top() - row_gap;
                            let rect = egui::Rect::from_min_max(
                                Pos2::new(left - 2.0, top - row_gap / 2.0),
                                Pos2::new(left + table_w, bottom + row_gap / 2.0),
                            );
                            ui.painter()
                                .set(slot, egui::Shape::rect_filled(rect, 0.0, stripe));
                        }
                    }
                });
            ui.add_space(10.0);
            Self::fighter_altitude_strip(ui, &flights, self.altitude_min, self.altitude_max);
        });
        if reset_all {
            self.fighter_overrides.clear();
        }
        for (f, edit) in edits {
            if self.fighter_overrides.len() <= f {
                self.fighter_overrides
                    .resize(f + 1, crate::flights::FlightOverride::default());
            }
            self.fighter_overrides[f] = edit;
        }
        while self.fighter_overrides.last().is_some_and(|o| o.is_empty()) {
            self.fighter_overrides.pop();
        }
    }

    /// One row of the Group 1 flights table (ends the grid row). The
    /// aircraft count and the element altitudes can be changed; returns the
    /// flight's new override when one of them was.
    #[allow(clippy::too_many_arguments)]
    fn fighter_flight_row(
        ui: &mut egui::Ui,
        f: usize,
        fl: &crate::flights::FlightPreview,
        low: f64,
        high: Option<f64>,
        current: crate::flights::FlightOverride,
        base_size: usize,
    ) -> Option<crate::flights::FlightOverride> {
        let mut next = current;
        let name = crate::aircraft::plane_display_name(f, 0);
        ui.label(&name);
        ui.label(fl.type_label);
        let mut size = fl.seats.len();
        if ui
            .add(egui::DragValue::new(&mut size).range(1..=8).speed(0.05))
            .on_hover_text(format!("Aircraft in {name} (1–8)"))
            .changed()
        {
            next.size = (size != base_size).then_some(size);
        }
        ui.label(Self::flight_role_text(&fl.seats));
        ui.horizontal(|ui| {
            let mut lo = low.round();
            if ui
                .add(
                    egui::DragValue::new(&mut lo)
                        .range(0.0..=12_000.0)
                        .speed(10.0)
                        .suffix(" m"),
                )
                .on_hover_text(format!("{name}: altitude of the low element's lead"))
                .changed()
            {
                next.low_m = Some(lo);
            }
            if crate::flights::has_high_element(fl.seats.len()) {
                ui.label("/");
                let mut hi = high.unwrap_or(low).round();
                if ui
                    .add(
                        egui::DragValue::new(&mut hi)
                            .range(0.0..=12_000.0)
                            .speed(10.0)
                            .suffix(" m"),
                    )
                    .on_hover_text(format!("{name}: altitude of the high pair's lead"))
                    .changed()
                {
                    next.high_m = Some(hi);
                }
            }
        });
        if current.is_empty() {
            ui.label("");
        } else if shell::link(ui, "Reset")
            .on_hover_text(format!("{name} back to what the pack settings give"))
            .clicked()
        {
            next = crate::flights::FlightOverride::default();
        }
        ui.end_row();
        (next != current).then_some(next)
    }

    /// "Group logic is built in. 3 linked groups, chained through NodeGates,
    /// parked on a 10 km grid from 40000, 40000." — `generate_pack` parks
    /// each group with `placement::move_to_grid` (square grid from MAP_MIN).
    fn fighter_pack_sentence(custom: Option<&str>, groups: usize) -> String {
        let logic = match custom {
            Some(file) => format!("Group logic from {file}."),
            None => "Group logic is built in.".to_string(),
        };
        let (x, z) = crate::placement::grid_xz(0, groups);
        let parking = if groups <= 1 {
            format!("One group, parked at {x:.0}, {z:.0}.")
        } else {
            format!(
                "{groups} linked groups, chained through NodeGates, parked on a {:.0} km grid from {x:.0}, {z:.0}.",
                crate::placement::GRID_STEP / 1000.0
            )
        };
        format!("{logic} {parking}")
    }

    /// Group cards and NodeGate links, broken into rows so a link always
    /// travels with the card after it (a row never ends on a link).
    fn fighter_group_cards(
        ui: &mut egui::Ui,
        groups: usize,
        total: usize,
        country: i32,
        icon: Option<&TextureHandle>,
    ) {
        let width = ui.available_width();
        for (r, row) in Self::pack_card_rows(groups, width).into_iter().enumerate() {
            let n = row.len() as f32;
            let links = if r == 0 { n - 1.0 } else { n };
            let row_w = n * PACK_CARD_W + links * PACK_LINK_W;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(((width - row_w) / 2.0).max(0.0));
                for g in row {
                    if g > 0 {
                        let (rect, _) = ui.allocate_exact_size(
                            Vec2::new(PACK_LINK_W, PACK_CARD_H),
                            Sense::hover(),
                        );
                        let y = rect.center().y;
                        let p = ui.painter();
                        p.line_segment(
                            [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                            Stroke::new(1.0_f32, c::NEUTRAL_500),
                        );
                        p.text(
                            Pos2::new(rect.center().x, y + 4.0),
                            Align2::CENTER_TOP,
                            "NodeGate",
                            FontId::proportional(12.0),
                            c::NEUTRAL_700,
                        );
                    }
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(PACK_CARD_W, PACK_CARD_H), Sense::hover());
                    let title = format!("Group {}", g + 1);
                    let note = format!("{total} aircraft");
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Label,
                            true,
                            format!("{title} · {note}"),
                        )
                    });
                    let p = ui.painter();
                    let border = if g == 0 { c::ACCENT } else { c::DIVIDER };
                    p.rect_filled(rect, 0.0, c::BG);
                    p.rect_stroke(
                        rect,
                        0.0,
                        Stroke::new(1.0_f32, border),
                        egui::StrokeKind::Inside,
                    );
                    shell::corner_marks(p, rect, c::MARK);
                    let left = rect.left() + 10.0;
                    let icon_rect = Rect::from_min_size(
                        Pos2::new(left - 2.0, rect.top() + 6.0),
                        Vec2::splat(26.0),
                    );
                    match icon {
                        Some(tex) => {
                            p.image(
                                tex.id(),
                                icon_rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        None => paint_seat_marker(p, icon_rect.center(), 12.0, country),
                    }
                    p.text(
                        Pos2::new(left + 28.0, rect.top() + 18.0),
                        Align2::LEFT_CENTER,
                        title,
                        FontId::new(13.0, theme::bold_family()),
                        c::TEXT,
                    );
                    p.text(
                        Pos2::new(left, rect.top() + 36.0),
                        Align2::LEFT_CENTER,
                        note,
                        FontId::proportional(12.0),
                        c::NEUTRAL_700,
                    );
                }
            });
            ui.add_space(8.0);
        }
    }

    /// Which groups share a row of `width`. The first row starts with a card;
    /// every later row starts with the link to its first card.
    fn pack_card_rows(groups: usize, width: f32) -> Vec<std::ops::Range<usize>> {
        let unit = PACK_CARD_W + PACK_LINK_W;
        let first = 1 + ((width - PACK_CARD_W).max(0.0) / unit).floor() as usize;
        let rest = ((width / unit).floor() as usize).max(1);
        let mut rows = Vec::new();
        let (mut start, mut cap) = (0, first);
        while start < groups {
            let end = (start + cap).min(groups);
            rows.push(start..end);
            start = end;
            cap = rest;
        }
        rows
    }

    /// Low and high element altitudes of a flight: its AttackArea leads.
    /// A complete 4-ship has a high pair; wingmen stack 25–50 m on their lead
    /// and are not shown.
    fn flight_element_altitudes(seats: &[(f64, bool)]) -> (f64, Option<f64>) {
        if seats.is_empty() {
            return (0.0, None);
        }
        let leads = seats.iter().filter(|s| s.1).map(|s| s.0);
        let low = leads.clone().fold(f64::MAX, f64::min);
        let high = leads.fold(f64::MIN, f64::max);
        (low, (high - low >= 1.0).then_some(high))
    }

    /// "1 800 / 3 800 m" or "5 200 m".
    fn altitude_text(low: f64, high: Option<f64>) -> String {
        match high {
            Some(high) => format!("{} / {} m", group_digits(low), group_digits(high)),
            None => format!("{} m", group_digits(low)),
        }
    }

    /// Role column: leads fly AttackArea, wingmen Cover their lead.
    fn flight_role_text(seats: &[(f64, bool)]) -> String {
        let leads = seats.iter().filter(|s| s.1).count();
        let covers = seats.len() - leads;
        match (leads, covers) {
            (1, 0) => "AttackArea".into(),
            (1, 1) => "AttackArea + Cover".into(),
            (l, 0) => format!("{l} AttackArea"),
            (l, c) => format!("{l} AttackArea · {c} Cover"),
        }
    }

    /// The altitude band with one tick per flight (at its low element), the
    /// range at the ends and flight names below. A name that would touch the
    /// one drawn before it is skipped; its tick still names it on hover.
    fn fighter_altitude_strip(
        ui: &mut egui::Ui,
        flights: &[crate::flights::FlightPreview],
        min: f32,
        max: f32,
    ) {
        let lo = min.min(max) as f64;
        let hi = (min.max(max) as f64).max(lo + 1.0);
        let font = FontId::proportional(12.0);
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::hover());
        let p = ui.painter().clone();
        let lo_g = p.layout_no_wrap(
            format!("{} m", group_digits(lo)),
            font.clone(),
            c::NEUTRAL_700,
        );
        let hi_g = p.layout_no_wrap(
            format!("{} m", group_digits(hi)),
            font.clone(),
            c::NEUTRAL_700,
        );
        let y = rect.top() + 10.0;
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + lo_g.size().x + 10.0, y - 4.0),
            Pos2::new(rect.right() - hi_g.size().x - 10.0, y + 4.0),
        );
        p.galley(
            Pos2::new(rect.left(), y - lo_g.size().y / 2.0),
            lo_g,
            c::NEUTRAL_700,
        );
        p.galley(
            Pos2::new(rect.right() - hi_g.size().x, y - hi_g.size().y / 2.0),
            hi_g,
            c::NEUTRAL_700,
        );
        p.rect_filled(bar, 0.0, c::ACCENT_200);
        p.rect_stroke(
            bar,
            0.0,
            Stroke::new(1.0_f32, c::DIVIDER),
            egui::StrokeKind::Inside,
        );
        let x_of =
            |alt: f64| bar.left() + ((alt - lo) / (hi - lo)).clamp(0.0, 1.0) as f32 * bar.width();

        let ticks: Vec<(f32, String, String)> = flights
            .iter()
            .enumerate()
            .map(|(f, fl)| {
                let (low, high) = Self::flight_element_altitudes(&fl.seats);
                let name = crate::aircraft::plane_display_name(f, 0);
                let hover = format!(
                    "{name} · {} · {}",
                    fl.type_label,
                    Self::altitude_text(low, high)
                );
                (x_of(low), name, hover)
            })
            .collect();
        let galleys: Vec<_> = ticks
            .iter()
            .map(|(_, name, _)| p.layout_no_wrap(name.clone(), font.clone(), c::NEUTRAL_700))
            .collect();
        let lefts: Vec<f32> = ticks
            .iter()
            .zip(&galleys)
            .map(|((x, _, _), g)| {
                (x - g.size().x / 2.0)
                    .clamp(rect.left(), (rect.right() - g.size().x).max(rect.left()))
            })
            .collect();
        let widths: Vec<f32> = galleys.iter().map(|g| g.size().x).collect();
        let shown = strip_labels_shown(&lefts, &widths, 6.0);
        for (f, ((x, name, _), galley)) in ticks.iter().zip(galleys).enumerate() {
            p.line_segment(
                [
                    Pos2::new(*x, bar.top() - 3.0),
                    Pos2::new(*x, bar.bottom() + 3.0),
                ],
                Stroke::new(2.0_f32, c::ACCENT_800),
            );
            if shown[f] {
                p.galley(
                    Pos2::new(lefts[f], bar.bottom() + 6.0),
                    galley,
                    c::NEUTRAL_700,
                );
            }
            // Hover names every flight on this tick, so a skipped label is still identifiable.
            let hover: Vec<&str> = ticks
                .iter()
                .filter(|(other, _, _)| (other - x).abs() < 3.0)
                .map(|(_, _, h)| h.as_str())
                .collect();
            let hit = Rect::from_center_size(Pos2::new(*x, bar.center().y), Vec2::new(9.0, 22.0));
            let resp = ui.interact(hit, ui.id().with(("altitude_tick", f)), Sense::hover());
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Other,
                    true,
                    format!("Altitude tick {name}"),
                )
            });
            resp.on_hover_text(hover.join("\n"));
        }
    }

    fn fighter_settings_panel(&mut self, ui: &mut egui::Ui) {
        self.fighter_aircraft_types(ui);
        ui.add_space(4.0);
        ui.separator();
        ui.spacing_mut().slider_width = 110.0;

        shell::section_title(ui, "Country", None);
        let country_icon = self.fighter_icon(self.country);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
            match &country_icon {
                Some(tex) => {
                    ui.painter().image(
                        tex.id(),
                        r,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                None => paint_seat_marker(ui.painter(), r.center(), 12.0, self.country),
            }
            let selected = COUNTRIES
                .iter()
                .find(|(id, _)| *id == self.country)
                .map(|(_, label)| *label)
                .unwrap_or("501  USSR");
            egui::ComboBox::from_id_salt("country")
                .selected_text(selected)
                .width(ui.available_width() - 8.0)
                .show_ui(ui, |ui| {
                    for (id, label) in COUNTRIES {
                        ui.selectable_value(&mut self.country, *id, *label);
                    }
                });
        });
        shell::hint(
            ui,
            if self.country / 100 == 6 {
                "Zone In / Zone Out trigger on DPRK [1]."
            } else {
                "Zone In / Zone Out trigger on NATO [2]."
            },
            false,
        );
        ui.add_space(4.0);
        ui.separator();

        let summary = format!("{:.0}–{:.0} m", self.altitude_min, self.altitude_max);
        let mut help = false;
        shell::settings_section(ui, "fighter_alt", "Altitude range", &summary, true, |ui| {
            stepped_altitude(ui, "Min", &mut self.altitude_min);
            stepped_altitude(ui, "Max", &mut self.altitude_max);
            help = shell::hint(ui, "Complete 4-ships split 2 low / 2 high.", true);
        });
        if self.altitude_min > self.altitude_max {
            std::mem::swap(&mut self.altitude_min, &mut self.altitude_max);
        }
        if help {
            self.open_help(HelpTopic::Fighter);
        }
        let summary = format!(
            "Cooldown {:.0} s · Delete {:.0} s",
            self.cooldown, self.delete_orders
        );
        shell::settings_section(ui, "fighter_timers", "Timers", &summary, false, |ui| {
            egui::Grid::new("fighter_timer_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Cooldown");
                    ui.add(
                        egui::DragValue::new(&mut self.cooldown)
                            .range(0.0..=1800.0)
                            .speed(1.0)
                            .suffix(" s"),
                    );
                    ui.end_row();
                    ui.label("Delete orders");
                    ui.add(
                        egui::DragValue::new(&mut self.delete_orders)
                            .range(0.0..=600.0)
                            .speed(1.0)
                            .suffix(" s"),
                    );
                    ui.end_row();
                });
            shell::hint(
                ui,
                "Reinforcement timer is off, so a spawn cannot start another flight during cleanup.",
                false,
            );
        });
        let custom = self
            .custom_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(str::to_owned);
        let summary = custom
            .clone()
            .unwrap_or_else(|| "Built-in · experimental".into());
        shell::settings_section(
            ui,
            "fighter_custom",
            "Custom pack template",
            &summary,
            false,
            |ui| {
                shell::hint(
                    ui,
                    "Experimental. Leave unloaded to use the built-in logic.",
                    false,
                );
                ui.horizontal(|ui| {
                    if ui.button("Load…").clicked() {
                        self.pick_template();
                    }
                    if self.custom_path.is_some() && ui.button("Use built-in").clicked() {
                        self.custom_path = None;
                        self.status = Status::Info("Using built-in logic.".into());
                    }
                });
                ui.label(
                    RichText::new(custom.as_deref().unwrap_or("Built-in"))
                        .italics()
                        .color(c::NEUTRAL_700),
                );
            },
        );
    }

    /// Rail Reset all: the same state as a fresh launch. What Settings keeps
    /// (folders, harvester options) survives, as a restart reads it back from
    /// `settings.ini`; `settings_saved` is carried too, so the Settings page
    /// does not take the reset for an edit and save defaults over the file.
    fn reset_utility(&mut self) {
        let settings = self.settings_text();
        let saved = std::mem::take(&mut self.settings_saved);
        let view = self.view_key();
        let (view_saved, unreadable) = (self.view_saved, self.settings_unreadable);
        let release = self.release.clone();
        *self = Self::default();
        self.release = release;
        self.apply_settings_text(&settings);
        self.settings_saved = saved;
        // A fresh launch reopens the page that was up, so the reset stays on it.
        self.go_view_key(view);
        self.view_saved = view_saved;
        self.settings_unreadable = unreadable;
        self.mark_saved(AppMode::Template);
        self.mark_saved(AppMode::Map);
        self.status = Status::Info(
            "Cleared everything. Load a group or mission, or start from scratch.".into(),
        );
    }

    /// Header Reset on Fighter Pack: back to the startup settings.
    fn reset_fighter_pack(&mut self) {
        let d = Self::default();
        self.custom_path = d.custom_path;
        self.linked_groups = d.linked_groups;
        self.flight_count = d.flight_count;
        self.max_in_flight = d.max_in_flight;
        self.type_enabled = d.type_enabled;
        self.type_skill = d.type_skill;
        self.country = d.country;
        self.cooldown = d.cooldown;
        self.reinforcement = d.reinforcement;
        self.delete_orders = d.delete_orders;
        self.altitude_min = d.altitude_min;
        self.altitude_max = d.altitude_max;
        self.fighter_overrides.clear();
        self.status = Status::Info("Automatic Fighters reset to the default settings.".into());
    }

    // ── Air Tasking ────────────────────────────────────────────────────────

    /// Forces overview: ground units on the left, then the aircraft
    /// (automatic fighters and air support), then the pages that build forces.
    fn forces_page(&mut self, ctx: &egui::Context) {
        self.ensure_map_assets(ctx);
        side_panel(ctx, "forces_left", true, 330.0, |ui| self.task_units(ui));
        side_panel(ctx, "forces_aircraft", true, 310.0, |ui| self.forces_aircraft(ui));
        center_panel(ctx, "forces_center", |ui| self.forces_center(ui));
    }

    fn forces_center(&mut self, ui: &mut egui::Ui) {
        shell::section_title(ui, "Build forces", None);
        shell::hint(
            ui,
            "Build a unit on Template, multiply it on Army Generator or task it from the Air Support Library, then send it here. Export Base Map writes everything listed on this page.",
            false,
        );
        ui.add_space(8.0);
        let rows = [
            (
                Page::Template,
                "Template",
                format!("{} unit(s) in the builder", self.tpl_seats.len()),
            ),
            (
                Page::Army,
                "Army Generator",
                format!("{} template(s) in the mix", self.recon_slots.len()),
            ),
            (
                Page::Library,
                "Air Support Library",
                format!("{} air support mission(s)", self.map_missions.len()),
            ),
            (
                Page::Fighters,
                "Automatic Fighters",
                "Linked random CAP and intercept flights".to_string(),
            ),
            (
                Page::Activation,
                "Activation",
                format!(
                    "{} exclusive plan(s), one runs at a time{}",
                    self.bomber_slots.len(),
                    if self.bomber_slots.is_empty() {
                        ""
                    } else if self.bomber_in_forces {
                        " · in Forces"
                    } else {
                        " · not sent to Forces"
                    }
                ),
            ),
        ];
        let mut open = None;
        for (page, label, detail) in rows {
            shell::card(ui, false, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(label).font(FontId::new(14.0, theme::bold_family())),
                        );
                        ui.label(RichText::new(detail).small().color(c::NEUTRAL_700));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(format!("Open {label}")).clicked() {
                            open = Some(page);
                        }
                    });
                });
            });
            ui.add_space(4.0);
        }
        if let Some(page) = open {
            self.go_page(page);
        }
    }

    /// Air Support Library: the packages, the folder and the missions on the
    /// left, the package being set up in the middle. Clicking a mission opens
    /// it here again to change its sweep or strike. Activation › Timer is the
    /// same work mode: the missions, the selected one's options and the
    /// timeline in the middle, and when sorties may launch on the right.
    fn air_page(&mut self, ctx: &egui::Context) {
        if self.map_missions.is_empty() {
            self.air_selected = None;
        } else if self
            .air_selected
            .is_none_or(|i| i >= self.map_missions.len())
        {
            self.air_selected = Some(0);
        }
        match self.air_view {
            AirView::Library => {
                side_panel(ctx, "library_left", true, 290.0, |ui| {
                    self.air_library_panel(ui);
                    ui.add_space(8.0);
                    ui.separator();
                    self.air_plans_panel(ui);
                });
                center_panel(ctx, "library_center", |ui| {
                    if self.air_draft.is_some() {
                        self.air_package_builder(ui);
                    } else if empty_state(
                        ui,
                        "Choose a package from the folder on the left, or click a mission to change its sweep or strike. Picking its target on the map adds it to Forces and opens Activation.",
                        "Open package…",
                    ) {
                        self.add_air_template();
                    }
                });
            }
            AirView::Timer => {
                side_panel(ctx, "timer_left", true, 290.0, |ui| self.air_plans_panel(ui));
                side_panel(ctx, "air_right", false, 290.0, |ui| {
                    self.air_settings_panel(ui)
                });
                center_panel(ctx, "timer_center", |ui| self.air_center(ui));
            }
            AirView::Scramble => {
                side_panel(ctx, "scramble_act_left", true, 290.0, |ui| {
                    self.scramble_activation_list(ui)
                });
                side_panel(ctx, "scramble_act_right", false, 290.0, |ui| {
                    self.scramble_activation_cap(ui)
                });
                center_panel(ctx, "scramble_act_center", |ui| {
                    self.scramble_activation_center(ui)
                });
            }
        }
    }

    /// Air Support Library, left: the strike packages in the library folder
    /// and Open package…. The built-in packages are no longer listed here:
    /// they did not fly as wanted in game.
    fn air_library_panel(&mut self, ui: &mut egui::Ui) {
        let files = self.folder_groups(&self.library_folder);
        shell::section_title(ui, "From the folder", Some(&files.len().to_string()));
        if files.is_empty() {
            shell::hint(ui, "No .Group files at the top of the Air Support Library folder.", false);
        }
        let mut open = None;
        let mut update = None;
        // The mission Update applies to: the one open for editing, else the
        // one selected in Missions.
        let current = self
            .air_draft
            .as_ref()
            .and_then(|draft| draft.editing)
            .or(self.air_selected)
            .filter(|i| *i < self.map_missions.len());
        for path in &files {
            let name = path.file_stem().and_then(|n| n.to_str()).unwrap_or("package");
            let selected = self
                .air_draft
                .as_ref()
                .is_some_and(|draft| draft.path.as_ref() == Some(path));
            ui.horizontal(|ui| {
                let update_w = 64.0;
                let width = (ui.available_width() - update_w - ui.spacing().item_spacing.x).max(60.0);
                if ui
                    .add_sized(
                        [width, 28.0],
                        egui::Button::selectable(selected, name).truncate(),
                    )
                    .on_hover_text(format!("Open {} in the middle", path.display()))
                    .clicked()
                {
                    open = Some(path.clone());
                }
                let hint = match current {
                    Some(i) => format!(
                        "Fly {} with {name}: new aircraft, loadout and orders. Its target, home, time slots and launch settings stay.",
                        self.map_missions[i].name
                    ),
                    None => "Select a mission under Missions first, then Update it with this package.".to_string(),
                };
                if ui
                    .add_enabled(current.is_some(), egui::Button::new("Update").min_size(Vec2::new(update_w, 28.0)))
                    .on_hover_text(hint.clone())
                    .on_disabled_hover_text(hint)
                    .clicked()
                {
                    update = Some(path.clone());
                }
            });
        }
        if let Some(path) = open {
            self.add_air_paths(vec![path]);
        }
        if let (Some(path), Some(index)) = (update, current) {
            match load_group(&path) {
                Ok(root) => {
                    self.update_mission_from_package(index, &path, root);
                }
                Err(err) => self.status = Status::Error(err),
            }
        }
        ui.add_space(4.0);
        if ui
            .add_sized(
                [ui.available_width(), 28.0],
                egui::Button::new("Open package…"),
            )
            .on_hover_text("Open strike packages built in Template. Choose several and they open one after another.  (Ctrl O)")
            .clicked()
        {
            self.add_air_template();
        }
        ui.add_space(6.0);
        shell::hint(
            ui,
            "Template › Send to › Air Support Library opens a package here without saving a file.",
            false,
        );
    }

    /// Air Support Library, left: the missions set up from packages.
    fn air_plans_panel(&mut self, ui: &mut egui::Ui) {
        shell::section_title(
            ui,
            "Missions",
            Some(&format!("{}", self.map_missions.len())),
        );
        if self.map_missions.is_empty() {
            shell::hint(
                ui,
                "A package becomes a mission once Sweep or Strike is set and its target or CAP point is picked on the map.",
                false,
            );
        }
        let mut clicked = None;
        for i in 0..self.map_missions.len() {
            let mission = &self.map_missions[i];
            let side = if mission.eastern { "DPRK" } else { "NATO" };
            let title = format!("{} · {}", i + 1, mission.name);
            let meta = format!(
                "{side} · {}{}",
                mission.target_label,
                if mission.hidden {
                    " · hidden"
                } else if mission.air_task && !mission.air_enabled {
                    " · left out"
                } else {
                    ""
                }
            );
            // In the library the mission open in the middle is the selected one.
            let editing = self.air_draft.as_ref().and_then(|draft| draft.editing);
            let selected = match self.air_view {
                AirView::Library => {
                    editing == Some(i) || (self.air_draft.is_none() && self.air_selected == Some(i))
                }
                AirView::Timer | AirView::Scramble => self.air_selected == Some(i),
            };
            let card = ui.scope(|ui| {
                plan_card(ui, selected, false, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(title).font(FontId::new(13.0, theme::bold_family())),
                        )
                        .truncate()
                        .sense(Sense::hover()),
                    );
                    ui.add(
                        egui::Label::new(RichText::new(meta).small().color(c::NEUTRAL_700))
                            .sense(Sense::hover()),
                    );
                });
            });
            let hit = ui.interact(
                card.response.rect,
                ui.id().with(("mission_hit", i)),
                Sense::click(),
            );
            if hit.hovered() {
                ui.painter().rect_stroke(
                    card.response.rect,
                    0.0,
                    Stroke::new(1.0_f32, c::ACCENT),
                    egui::StrokeKind::Inside,
                );
            }
            if hit.clicked() {
                clicked = Some(i);
            }
            ui.add_space(4.0);
        }
        match (clicked, self.air_view) {
            // In the library a mission opens again to change its package.
            (Some(i), AirView::Library) => self.edit_placed_mission(i),
            (Some(i), AirView::Timer | AirView::Scramble) => {
                self.drop_mission_edit();
                self.air_selected = Some(i);
            }
            (None, _) => {}
        }
    }

    fn air_settings_panel(&mut self, ui: &mut egui::Ui) {
        shell::section_title(ui, "When a sortie may launch", None);
        shell::hint(
            ui,
            "The note in the middle is what happens if you leave these as they are.",
            false,
        );
        ui.add_space(4.0);
        let start_hint = "On a timer only spawns the sortie at the mark, with no check zone. A mark while a sortie is still out is missed. On a timer with a check zone, the mark opens the area and a player there starts the sortie.";
        let response = egui::ComboBox::from_id_salt("air_trigger")
            .selected_text(self.air_options.trigger.label())
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for mode in airtask::AirTrigger::ALL {
                    ui.selectable_value(&mut self.air_options.trigger, mode, mode.label())
                        .on_hover_text(start_hint);
                }
            })
            .response;
        response.on_hover_text(start_hint);
        ui.add_space(6.0);
        air_control(ui, 7, &mut self.air_options.window_min, 5..=360);
        let timer = self.air_options.trigger == airtask::AirTrigger::Clock;
        if timer {
            air_control(ui, 16, &mut self.air_options.slot_min, 5..=30);
            ui.label(
                RichText::new(format!(
                    "{} time slots. A sortie in a slot launches at its start.",
                    airtask::slot_count(&self.air_options)
                ))
                .small()
                .color(c::NEUTRAL_700),
            );
            air_control(ui, 15, &mut self.air_options.dot_slots, 0..=6);
        } else {
            air_control(ui, 0, &mut self.air_options.first_delay_min, 0..=120);
            air_control(ui, 1, &mut self.air_options.period_min, 1..=60);
        }
        // Skip a turn and Launch chance multiply in the mission; one number here.
        let before = overall_launch_pct(&self.air_options);
        let mut overall = before;
        air_control(ui, 2, &mut overall, 0..=100);
        if overall != before {
            self.air_options.quiet_pct = 0;
            self.air_options.zone_chance_pct = overall;
        }
        ui.label(
            RichText::new(launch_chance_note(overall))
                .small()
                .color(c::NEUTRAL_700),
        );
        if timer {
            // On the slot timeline each side has its own capacity; several
            // sorties may launch in one slot, 30 s apart.
            self.air_options.dots_shared = false;
            ui.add_space(4.0);
            ui.checkbox(&mut self.air_options.one_at_a_time, "Only one package at a time")
                .on_hover_text("On: one package of either side in the air at a time (scrambles included). A launch that comes up while one is out misses its slot. Off: each side has its own Active at Once.");
            if self.air_options.one_at_a_time {
                ui.label(
                    RichText::new("One package in the air at a time, NATO and DPRK together.")
                        .small()
                        .color(c::NEUTRAL_700),
                );
                return;
            }
            ui.label(RichText::new("Active at Once"));
            let side_runs = |eastern: bool| {
                self.map_missions
                    .iter()
                    .filter(|mission| {
                        mission.air_task && mission.air_enabled && mission.eastern == eastern
                    })
                    .map(|mission| mission.air_runs.max(1))
                    .sum::<u32>()
                    .max(1)
            };
            // Scrambles take credits from the same pool.
            let nato_max = side_runs(false) + self.scramble_requests(false);
            let dprk_max = side_runs(true) + self.scramble_requests(true);
            self.air_options.nato_active = self.air_options.nato_active.clamp(1, nato_max);
            self.air_options.dprk_active = self.air_options.dprk_active.clamp(1, dprk_max);
            // One scale for both sides, so the same number sits at the same
            // place (a 1..=1 slider draws its knob in the middle).
            let scale = nato_max.max(dprk_max).max(2);
            air_control(ui, 10, &mut self.air_options.nato_active, 1..=scale);
            air_control(ui, 11, &mut self.air_options.dprk_active, 1..=scale);
            self.air_options.nato_active = self.air_options.nato_active.min(nato_max);
            self.air_options.dprk_active = self.air_options.dprk_active.min(dprk_max);
        } else {
            air_control(ui, 3, &mut self.air_options.budget, 1..=6);
            air_control(ui, 4, &mut self.air_options.extension_min, 0..=30);
            let period = self.air_options.period_min.max(1);
            air_control(ui, 8, &mut self.air_options.zone_open_min, 0..=period);
        }
    }

    /// Every launch in slot `from` moves to slot `to`, and the slot's own
    /// launch count goes with it.
    fn move_slot_column(&mut self, from: u32, to: u32) {
        for mission in self.map_missions.iter_mut() {
            if !mission.air_task {
                continue;
            }
            let slots = map::sortie_slots(&self.air_options, mission);
            if slots.contains(&from) {
                mission.air_slots = slots
                    .into_iter()
                    .map(|s| if s == from { to } else { s })
                    .collect();
            }
        }
        let launches = self.air_options.launches_in_slot(from);
        let had_own = self.air_options.slot_caps.iter().any(|(s, _)| *s == from);
        if had_own {
            self.air_options.set_launches_in_slot(from, self.air_options.dot_slots);
            self.air_options.set_launches_in_slot(to, launches);
        }
        self.status = Status::Info(format!(
            "Moved the launches at {} to {}.",
            mission_time(airtask::slot_secs(&self.air_options, from)),
            mission_time(airtask::slot_secs(&self.air_options, to))
        ));
    }

    /// Timer mode, the selected sortie: how many launches, where they drop on
    /// the timeline (Even, Front, Middle, Rear) and a bump that slides them
    /// all along. Dragging a block on the timeline fine-tunes one launch.
    fn slot_controls(&mut self, ui: &mut egui::Ui, i: usize) {
        let count = airtask::slot_count(&self.air_options);
        let mut runs = self.map_missions[i].air_runs.clamp(1, count);
        air_control(ui, 6, &mut runs, 1..=count);
        if runs != self.map_missions[i].air_runs {
            self.map_missions[i].air_runs = runs;
            let spread = self.map_missions[i].air_spread;
            let fit = map::last_slot(&self.air_options, &self.map_missions[i]) + 1;
            self.map_missions[i].air_slots = airtask::lay_slots(fit, runs, spread, 0);
        }
        ui.add_space(6.0);
        ui.label("Drop on the timeline");
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            for spread in airtask::AirSpread::ALL {
                let label = if spread == airtask::AirSpread::End {
                    "Rear"
                } else {
                    spread.label()
                };
                let selected = self.map_missions[i].air_spread == spread;
                if ui
                    .add_sized([68.0, 28.0], egui::Button::selectable(selected, label))
                    .on_hover_text(
                        "Lays this sortie's launches onto the time slots again: spread evenly over the mission, packed at the front, in the middle or at the rear. Drag a block afterwards to fine-tune.",
                    )
                    .clicked()
                {
                    self.map_missions[i].air_spread = spread;
                    let fit = map::last_slot(&self.air_options, &self.map_missions[i]) + 1;
                    self.map_missions[i].air_slots = airtask::lay_slots(fit, runs, spread, 0);
                }
            }
        });
        // Bump: slide every launch of this sortie along the timeline.
        let slots = map::sortie_slots(&self.air_options, &self.map_missions[i]);
        let first = slots.iter().copied().min().unwrap_or(0);
        let last = slots.iter().copied().max().unwrap_or(0);
        let room = (count - 1).saturating_sub(last - first);
        let mut bump = first;
        air_control(ui, 14, &mut bump, 0..=room);
        if bump != first {
            self.map_missions[i].air_slots = slots.iter().map(|s| s - first + bump).collect();
        }
        let times: Vec<String> = map::sortie_slots(&self.air_options, &self.map_missions[i])
            .iter()
            .map(|s| mission_time(airtask::slot_secs(&self.air_options, *s)))
            .collect();
        ui.label(
            RichText::new(format!(
                "Launches at {}. Generate builds {runs} flight{} on this path.",
                times.join(", "),
                if runs == 1 { "" } else { "s" }
            ))
            .color(c::NEUTRAL_700),
        );
    }

    fn air_center(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("How this plays").font(FontId::new(16.0, theme::heading_family())));
        ui.add_space(4.0);
        ui.label(air_how_it_plays());
        ui.add_space(8.0);
        let zone_plans = self
            .map_missions
            .iter()
            .filter(|mission| !mission.air_task)
            .count()
            + self.bomber_slots.len();
        if self.air_options.trigger == airtask::AirTrigger::Clock {
            let (rows, hold) = self.scramble_timeline_rows();
            let done = slot_timeline(
                ui,
                &self.air_options,
                &mut self.map_missions,
                self.air_selected,
                &rows,
                hold,
            );
            if let Some(i) = done.clicked {
                if self.air_selected != Some(i) {
                    self.drop_mission_edit();
                }
                self.air_selected = Some(i);
            }
            if done.moved {
                self.status = Status::Info("Moved a launch to another time slot.".into());
            }
            if let Some((slot, n)) = done.launches {
                self.air_options.set_launches_in_slot(slot, n);
            }
            if let Some((from, to)) = done.column {
                self.move_slot_column(from, to);
            }
        } else if let Some(i) = task_timeline(
            ui,
            &self.air_options,
            zone_plans,
            &self.map_missions,
            self.air_selected,
        ) {
            self.drop_mission_edit();
            self.air_selected = Some(i);
        }
        ui.add_space(12.0);
        if self.map_missions.is_empty() {
            if empty_state(
                ui,
                "No missions yet. Set one up in the Air Support Library and pick its target on the map.",
                "Open Air Support Library",
            ) {
                self.go_page(Page::Library);
            }
            return;
        }
        let i = self
            .air_selected
            .filter(|i| *i < self.map_missions.len())
            .unwrap_or(0);
        let mut remove = false;
        let mut duplicate = false;
        let mut retarget = false;
        let mut edit = false;
        let side = if self.map_missions[i].eastern {
            "DPRK"
        } else {
            "NATO"
        };
        let air = self.map_missions[i].air_task;
        let name = self.map_missions[i].name.clone();
        let target = self.map_missions[i].target_label.clone();
        let kind = if air { "sortie" } else { "mission" };
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!("{side} {kind}"))
                        .small()
                        .color(c::NEUTRAL_700),
                );
                ui.label(RichText::new(&name).font(FontId::new(24.0, theme::heading_family())));
                ui.label(
                    RichText::new(format!("Aimed at {target}. Placed on the map."))
                        .small()
                        .color(c::NEUTRAL_700),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                remove = ui.button("Remove").clicked();
                retarget = ui
                    .button("Duplicate and retarget…")
                    .on_hover_text("Copy this sortie and pick the copy's target on the map. The original's target stays on the map as a reference. Esc drops the copy.")
                    .clicked();
                duplicate = ui
                    .button("Duplicate")
                    .on_hover_text("Copy this sortie now, aimed 2 km from the original")
                    .clicked();
                edit = ui
                    .button("Edit route and target")
                    .on_hover_text("Open it in the Air Support Library to change the target or the home base. Its launch settings and objective stay as they are.")
                    .clicked();
            });
        });
        if duplicate {
            self.duplicate_mission(i);
            return;
        }
        if retarget {
            self.duplicate_and_retarget(i);
            return;
        }
        if edit {
            self.edit_placed_mission(i);
            self.air_view = AirView::Library;
            return;
        }
        ui.add_space(8.0);
        let is_strike = self.map_missions[i].cap_minutes == 0
            && self.map_missions[i].target_label != "Patrol";
        if is_strike {
            let side = if self.map_missions[i].eastern { "DPRK" } else { "NATO" };
            let mut counts = self.strike_is_objective(i);
            if ui
                .checkbox(&mut counts, format!("Target counts toward the {side} objective"))
                .on_hover_text("Untick for a diversion: its target comes off Objectives. Tick to list the map objects within 500 m of the target.")
                .changed()
            {
                let note = self.set_strike_objective(i, counts);
                self.status = Status::Info(note);
            }
        }
        let mut show = !self.map_missions[i].hidden;
        if ui
            .checkbox(&mut show, "Show on the map")
            .on_hover_text("Hide this layer while you place the others. Generate still writes it.")
            .changed()
        {
            self.map_missions[i].hidden = !show;
        }
        if air {
            ui.checkbox(&mut self.map_missions[i].air_enabled, "Include in the mission")
                .on_hover_text("Turn this off to keep the sortie on the map but leave it out of the file Generate writes.");
            let mut weight = self.map_missions[i].air_weight.clamp(1, 10) as u32;
            air_control(ui, 5, &mut weight, 1..=10);
            self.map_missions[i].air_weight = weight as i32;
            let note = if self.air_options.trigger == airtask::AirTrigger::Zone {
                preference_note(&self.air_options, &self.map_missions, i)
            } else {
                slot_preference_note(&self.air_options, &self.map_missions, i)
            };
            ui.label(RichText::new(note).color(c::NEUTRAL_700));
            let cap = crate::template::is_cap_group(&self.map_missions[i].root);
            if cap {
                let mut shift = self.map_missions[i].cap_minutes.clamp(1, 180);
                air_control(ui, 12, &mut shift, 1..=180);
                self.map_missions[i].cap_minutes = shift;
                let current = map::plane_altitude(&self.map_missions[i].root);
                let mut altitude = current;
                air_control(ui, 13, &mut altitude, 500..=8000);
                if altitude != current {
                    map::stamp_sweep_altitude(&mut self.map_missions[i].root, altitude);
                }
                ui.label(
                    RichText::new("The gold bar on the timeline is this shift.")
                        .color(c::NEUTRAL_700),
                );
            } else {
                let current = map::strike_altitude(&self.map_missions[i].root);
                let mut altitude = current;
                air_control(ui, 13, &mut altitude, map::STRIKE_ALTITUDE_RANGE);
                if altitude != current {
                    crate::template::set_strike_altitude(
                        &mut self.map_missions[i].root,
                        f64::from(altitude),
                    );
                }
                let minutes = (mission_flight_secs(&self.map_missions[i]) / 60.0).round() as u32;
                ui.label(
                    RichText::new(format!("The route on the map is about {minutes} min."))
                        .color(c::NEUTRAL_700),
                );
            }
            if self.air_options.trigger == airtask::AirTrigger::Clock {
                ui.add_space(8.0);
                self.slot_controls(ui, i);
            }
        }
        if let Some(path) = &self.map_missions[i].air_path {
            let path = path.clone();
            show_missing_locale_hint(ui, &path);
        }
        if remove {
            let removed = self.map_missions[i].name.clone();
            self.map_missions.remove(i);
            self.air_selected = if self.map_missions.is_empty() {
                None
            } else {
                Some(i.min(self.map_missions.len() - 1))
            };
            self.status = Status::Info(format!("{removed} was removed from the map."));
        }
    }

    fn add_air_template(&mut self) {
        let Some(paths) = settings::in_folder(dialog::FileDialog::new(), &self.library_folder)
            .add_filter("IL-2 Group", &["Group", "group"])
            .pick_files()
        else {
            return;
        };
        self.add_air_paths(paths);
    }

    /// Open strike packages from files in the middle, as Open package… does.
    /// Several files open one at a time: the first in the middle, the rest
    /// wait and open as each one is placed or closed.
    fn add_air_paths(&mut self, paths: Vec<PathBuf>) {
        self.air_queue = paths.into_iter().collect();
        self.air_queue_total = self.air_queue.len();
        self.air_view = AirView::Library;
        if !self.open_next_air_package() && !matches!(self.status, Status::Error(_)) {
            self.status = Status::Error("No package was opened.".into());
        }
    }

    /// Open the next waiting package file in the middle. Files that are not
    /// strike packages are skipped with a note. False when none opened.
    fn open_next_air_package(&mut self) -> bool {
        let mut last_err = None;
        while let Some(path) = self.air_queue.pop_front() {
            match load_group(&path) {
                Ok(root) => {
                    let named = airtask::inspect_air_plan(&root).ok();
                    let strike = crate::template::strike_side(&root).is_some();
                    if named.is_none() && !strike {
                        last_err = Some(format!(
                            "{} is not a strike package. Apply Strike on the lead in Template first.",
                            path.file_name().and_then(|n| n.to_str()).unwrap_or("That group")
                        ));
                        continue;
                    }
                    let stem = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Package");
                    let name = map::package_title(&root, stem);
                    self.stage_air_group(name, root, path);
                    if let Some(err) = last_err {
                        self.status = Status::Warn {
                            lead: "Skipped a file.".into(),
                            items: vec![err],
                        };
                    }
                    return true;
                }
                Err(err) => last_err = Some(err),
            }
        }
        self.air_queue_total = 0;
        if let Some(err) = last_err {
            self.status = Status::Error(err);
        }
        false
    }

    /// "Package 2 of 4" while files chosen together are still waiting.
    fn air_queue_position(&self) -> Option<(usize, usize)> {
        (self.air_queue_total > 1).then(|| {
            (
                self.air_queue_total - self.air_queue.len(),
                self.air_queue_total,
            )
        })
    }

    /// Mission parameters for the package open in the center.
    fn air_package_builder(&mut self, ui: &mut egui::Ui) {
        let Some((side, name)) = self.air_draft.as_ref().map(|draft| {
            let side = if draft.eastern { "DPRK" } else { "NATO" };
            (side, draft.name.clone())
        }) else {
            return;
        };
        ui.label(RichText::new(side).small().color(c::NEUTRAL_700));
        ui.label(RichText::new(&name).font(FontId::new(24.0, theme::heading_family())));
        let editing_placed = self.air_draft.as_ref().is_some_and(|d| d.editing.is_some());
        if let Some((k, n)) = self.air_queue_position().filter(|_| !editing_placed) {
            let mut skip = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Package {k} of {n}")).color(c::NEUTRAL_700));
                if !self.air_queue.is_empty() {
                    skip = ui
                        .button("Next package")
                        .on_hover_text("Leave this one unplaced and open the next file you chose")
                        .clicked();
                }
            });
            if skip {
                self.air_draft = None;
                self.open_next_air_package();
                return;
            }
        }
        ui.add_space(8.0);
        ui.label("Mission");
        let (sweep, strike) = self
            .air_draft
            .as_ref()
            .map(|draft| {
                (
                    draft.kind == Some(map::PackageKind::Sweep),
                    draft.kind == Some(map::PackageKind::Strike),
                )
            })
            .unwrap_or((false, false));
        // Heavy bombers (B-29 raid) fly the strike only.
        let strike_only = self.air_draft.as_ref().is_some_and(|draft| {
            draft
                .library
                .and_then(|i| airtask::builtin_library().get(i))
                .is_some_and(|def| def.strike_only())
                || draft.roots.iter().any(map::package_is_heavy)
        });
        let ready = self
            .air_draft
            .as_ref()
            .is_some_and(|draft| match draft.kind {
                Some(map::PackageKind::Strike) => {
                    draft.target.is_some() || !draft.targets.is_empty()
                }
                Some(map::PackageKind::Sweep) => {
                    draft.editing.is_some() || !draft.targets.is_empty()
                }
                None => false,
            });
        let placed = self
            .air_draft
            .as_ref()
            .is_some_and(|draft| draft.editing.is_some());
        let mut commit = false;
        let mut remove = false;
        ui.horizontal(|ui| {
            if !strike_only
                && ui
                    .add_sized(
                        [140.0, 28.0],
                        egui::Button::selectable(sweep, "Fighter Sweep"),
                    )
                    .clicked()
                && let Some(draft) = self.air_draft.as_mut()
            {
                draft.kind = Some(map::PackageKind::Sweep);
                draft.target = None;
            }
            if ui
                .add_sized([120.0, 28.0], egui::Button::selectable(strike, "Strike"))
                .clicked()
            {
                if let Some(draft) = self.air_draft.as_mut() {
                    draft.kind = Some(map::PackageKind::Strike);
                }
            }
            ui.add_space(24.0);
            let (commit_label, commit_w, commit_tip) = if placed {
                (
                    "Apply changes",
                    140.0,
                    "Apply the target and route to the sortie. Its launch settings and objective stay as they are.",
                )
            } else {
                (
                    "Add to mission and set timing",
                    230.0,
                    "Add this package to Forces and set when it may launch on Activation › Timer. Picking the target on the map does this for you.",
                )
            };
            commit = ui
                .add_enabled_ui(ready, |ui| {
                    ui.add_sized([commit_w, 28.0], egui::Button::new(commit_label))
                        .on_hover_text(commit_tip)
                        .on_disabled_hover_text("Choose Fighter Sweep or Strike and pick a target first.")
                })
                .inner
                .clicked();
            remove = ui
                .add_sized(
                    [150.0, 28.0],
                    egui::Button::new(if placed { "Remove from mission" } else { "Close draft" }),
                )
                .on_hover_text(if placed {
                    "Remove this mission from the map and Forces (Ctrl Z brings it back)"
                } else {
                    "Close this package without placing it"
                })
                .clicked();
        });
        if remove {
            self.remove_air_package();
            if !placed && !self.air_queue.is_empty() {
                self.open_next_air_package();
            }
            return;
        }
        if commit {
            if self.commit_air_package() && !placed && !self.air_queue.is_empty() {
                let done = std::mem::take(&mut self.status);
                self.open_next_air_package();
                self.status = match done {
                    Status::Info(line) => Status::Info(format!("{line} The next package is open.")),
                    other => other,
                };
                return;
            }
            if self.air_draft.is_none() {
                self.go_activation(ActivationView::Timer);
            }
            return;
        }
        let Some(kind) = self.air_draft.as_ref().and_then(|d| d.kind) else {
            shell::hint(ui, "Choose Fighter Sweep or Strike.", false);
            return;
        };
        ui.add_space(8.0);
        ui.horizontal_top(|ui| {
            let home_w = 220.0;
            let gap = 24.0;
            let left_w = (ui.available_width() - home_w - gap).max(180.0);
            ui.vertical(|ui| {
                ui.set_width(left_w);
                match kind {
                    map::PackageKind::Strike => self.air_strike_parameters(ui),
                    map::PackageKind::Sweep => self.air_sweep_parameters(ui),
                }
            });
            ui.add_space(gap);
            ui.vertical(|ui| {
                ui.set_width(home_w);
                self.air_home_base(ui);
            });
        });
    }

    /// No area drawn yet: say so before a target is picked, with the way there.
    fn air_needs_area(&mut self, ui: &mut egui::Ui) -> bool {
        if !self.ao_covers_the_whole_map() {
            return false;
        }
        shell::warning(
            ui,
            "Draw the mission area on the Map first. The package is placed inside it.",
        );
        if ui
            .add_sized([180.0, 28.0], egui::Button::new("Set mission area ›"))
            .on_hover_text("Open the Map. Drag a box with Select AO, then come back here.")
            .clicked()
        {
            self.go_page(Page::Map);
        }
        true
    }

    fn air_strike_parameters(&mut self, ui: &mut egui::Ui) {
        if let Some(draft) = self.air_draft.as_mut() {
            let mut altitude = if draft.strike_altitude_m > 0 {
                draft.strike_altitude_m
            } else {
                draft
                    .roots
                    .first()
                    .map(map::strike_altitude)
                    .unwrap_or(crate::template::AIR_START_ALTITUDE_M as u32)
            };
            let before = altitude;
            labeled_slider(ui, "Altitude", &mut altitude, map::STRIKE_ALTITUDE_RANGE);
            if altitude != before {
                draft.strike_altitude_m = altitude;
            }
            ui.add_space(6.0);
        }
        if self.air_needs_area(ui) {
            return;
        }
        if ui
            .add_sized([180.0, 28.0], egui::Button::new("Pick on the map"))
            .clicked()
        {
            self.begin_target_pick(false);
        }
        shell::hint(
            ui,
            "The map shows the area, the front, blocks, cities, airfields, and the ground forces. Click enemy ground to attack ground. Hold Shift to snap to a target, the same as on the map. The click places the sortie and opens Activation › Timer. To cover several units, select them below and Add to mission.",
            false,
        );
        self.air_objective_checkbox(ui);
        self.air_picked_targets(ui, "Target");
        self.air_unit_list(ui);
    }

    /// Strike only: whether the target goes on this side's objective. Off
    /// for a diversion. New packages start on the last choice.
    fn air_objective_checkbox(&mut self, ui: &mut egui::Ui) {
        let Some(draft) = self.air_draft.as_mut() else {
            return;
        };
        let side = if draft.eastern { "DPRK" } else { "NATO" };
        ui.add_space(4.0);
        ui.checkbox(
            &mut draft.as_objective,
            format!("Make the target a {side} objective"),
        )
        .on_hover_text(format!(
            "Lists the map objects within 500 m of the target on Objectives › {side} targets, so destroying them counts toward {side}'s win. Untick it for a diversion."
        ));
    }

    /// The target(s) picked for the open package, each with ×, and a small
    /// map of where they are.
    fn air_picked_targets(&mut self, ui: &mut egui::Ui, title: &str) {
        let points = self.package_target_points();
        if points.is_empty() {
            return;
        }
        ui.add_space(6.0);
        ui.label(title);
        let mut drop = None;
        let can_drop = self
            .air_draft
            .as_ref()
            .is_some_and(|draft| !draft.targets.is_empty() || draft.target.is_some());
        for (i, target) in points.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} · {:.1}, {:.1} km",
                        target.label,
                        target.x / 1000.0,
                        target.z / 1000.0
                    ))
                    .color(c::NEUTRAL_800),
                );
                if can_drop
                    && ui
                        .add_sized([28.0, 28.0], egui::Button::new("×"))
                        .on_hover_text("Take this target off the package")
                        .clicked()
                {
                    drop = Some(i);
                }
            });
        }
        if let Some(i) = drop {
            if let Some(draft) = self.air_draft.as_mut() {
                if draft.targets.is_empty() {
                    draft.target = None;
                } else if i < draft.targets.len() {
                    draft.targets.remove(i);
                }
            }
        }
        ui.add_space(4.0);
        let w = ui.available_width().clamp(200.0, 360.0);
        self.paint_package_inset(ui, Vec2::new(w, w * 0.62));
    }

    fn air_unit_list(&mut self, ui: &mut egui::Ui) {
        if self.provisions_loaded_for.is_empty() {
            self.reload_map_provisions();
        }
        let (eastern, picked_many) = {
            let Some(draft) = self.air_draft.as_ref() else {
                return;
            };
            (draft.eastern, draft.targets.clone())
        };
        let (_, units) = self.package_targets(eastern, map::StaticTargetKind::Airfields);
        ui.add_space(6.0);
        ui.label("Imported units");
        if units.is_empty() {
            shell::hint(
                ui,
                "Place Army Generator units on the map, then pick one here.",
                false,
            );
        }
        self.pick_package_targets(ui, &units, &picked_many);
        if picked_many.iter().any(|hit| hit.may_not_spawn) {
            shell::warning(
                ui,
                "This unit may not spawn. Army Generator activates only some of the copies.",
            );
        }
    }

    fn pick_package_targets(
        &mut self,
        ui: &mut egui::Ui,
        hits: &[map::StrikeObjective],
        current: &[map::StrikeObjective],
    ) {
        for hit in hits {
            let on = current.iter().any(|picked| picked == hit);
            let label = hit.label.clone();
            if ui
                .add_sized(
                    [ui.available_width().min(420.0), 28.0],
                    egui::Button::selectable(on, label),
                )
                .clicked()
            {
                if let Some(draft) = self.air_draft.as_mut() {
                    draft.target = None;
                    if let Some(index) = draft.targets.iter().position(|picked| picked == hit) {
                        draft.targets.remove(index);
                    } else {
                        draft.targets.push(hit.clone());
                    }
                }
            }
        }
    }

    fn air_sweep_parameters(&mut self, ui: &mut egui::Ui) {
        let mut altitude = self
            .air_draft
            .as_ref()
            .map(|d| d.altitude_m)
            .unwrap_or(3000);
        labeled_slider(ui, "Altitude", &mut altitude, 500..=8000);
        if let Some(draft) = self.air_draft.as_mut() {
            draft.altitude_m = altitude;
        }
        ui.add_space(6.0);
        if self.air_needs_area(ui) {
            return;
        }
        if ui
            .add_sized([180.0, 28.0], egui::Button::new("Pick on the map"))
            .clicked()
        {
            self.begin_target_pick(true);
        }
        shell::hint(
            ui,
            "A CAP can patrol anywhere, over friendly or enemy ground. The map shows the front and the ground forces. Clicking the patrol point places the sortie and opens Activation › Timer. Shift and altitude can both be changed on the sortie after it is added. The shift is the gold bar on the timeline.",
            false,
        );
        self.air_picked_targets(ui, "CAP point");
    }

    fn air_home_base(&mut self, ui: &mut egui::Ui) {
        let (eastern, home) = {
            let Some(draft) = self.air_draft.as_ref() else {
                return;
            };
            (draft.eastern, draft.home.clone())
        };
        let mut choices = vec![map::PackageHome::Rear];
        if matches!(home, map::PackageHome::Point { .. }) {
            choices.push(home.clone());
        }
        choices.extend(self.friendly_homes(eastern));
        let mut next = home.clone();
        let mut pick = false;
        ui.vertical(|ui| {
            ui.set_width(220.0);
            ui.label(RichText::new("Home base").small().color(c::NEUTRAL_700));
            pick = ui
                .add_sized([ui.available_width(), 28.0], egui::Button::new("Pick on the map"))
                .on_hover_text("Click anywhere on the map for where the flight starts and returns")
                .clicked();
            shell::hint(
                ui,
                if eastern {
                    "Rear of the area is the north-west corner of the area."
                } else {
                    "Rear of the area is the south-east corner of the area."
                },
                false,
            );
            egui::ScrollArea::vertical()
                .id_salt("package_home")
                .max_height(220.0)
                .show(ui, |ui| {
                    for choice in &choices {
                        let label = choice.label();
                        if ui
                            .add_sized(
                                [ui.available_width(), 28.0],
                                egui::Button::selectable(&home == choice, label),
                            )
                            .clicked()
                        {
                            next = choice.clone();
                        }
                    }
                });
        });
        if next != home {
            self.set_package_home(next);
        }
        if pick {
            self.begin_home_pick();
        }
    }

    fn generate_air_file(&mut self) {
        let (inputs, locale_paths) = self.air_task_inputs();
        if inputs.is_empty() {
            self.status = Status::Error(
                "Add a sortie. It is placed on the map, and Generate writes those placements."
                    .into(),
            );
            return;
        }
        let mut generated = match airtask::link_air_task(&inputs, &self.air_options.for_generate())
        {
            Ok(g) => g,
            Err(err) => {
                self.status = Status::Error(err);
                return;
            }
        };
        let terrain_note = self.apply_terrain(&mut generated);
        crate::template::repair_home_prox(&mut generated);
        crate::template::end_strikes_once(&mut generated);
        crate::template::ground_ai_rtb(&mut generated);
        let text = serialize_group(&generated);
        let suggested = format!("Mission_Tasking_{}sortie.Group", inputs.len());
        let Some(save_path) = settings::in_folder(dialog::FileDialog::new(), &self.library_folder)
            .add_filter("IL-2 Group", &["Group"])
            .set_file_name(&suggested)
            .save_file()
        else {
            return;
        };
        let n = inputs.len();
        let summary = format!(
            "Wrote {n} sortie{} from the map. The order is chosen once when the mission starts",
            if n == 1 { "" } else { "s" }
        );
        self.status = save_with_sidecars(&save_path, &text, &locale_paths, &summary);
        self.add_terrain_note(terrain_note);
    }

    // ── Exclusive Activation (README §5.4) ─────────────────────────────────

    fn bomber_page(&mut self, ctx: &egui::Context) {
        if let Some(i) = self.bomber_selected {
            if i >= self.bomber_slots.len() {
                self.bomber_selected = self.bomber_slots.len().checked_sub(1);
            }
        } else if !self.bomber_slots.is_empty() {
            self.bomber_selected = Some(0);
        }
        side_panel(ctx, "bomber_left", true, 290.0, |ui| {
            self.bomber_plans_panel(ui)
        });
        side_panel(ctx, "bomber_right", false, 290.0, |ui| {
            self.bomber_settings_panel(ui)
        });
        center_panel(ctx, "bomber_center", |ui| self.bomber_center(ui));
    }

    fn bomber_plans_panel(&mut self, ui: &mut egui::Ui) {
        let n = self.bomber_slots.len();
        shell::section_title(ui, &format!("Plans · {n}"), Some("one active at a time"));
        if n == 0 {
            shell::hint(ui, "Add templates… (Ctrl O) to list plans here.", false);
            return;
        }
        let mut clicked = None;
        for i in 0..n {
            let slot = &self.bomber_slots[i];
            let file = slot
                .path
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or("file")
                .to_string();
            let title = format!("{} · {}", i + 1, slot.info.name);
            let meta = format!("{file} · {} units", slot.info.unit_count);
            let tags = plan_tags(slot);
            let selected = self.bomber_selected == Some(i);
            let resp = ui
                .scope_builder(
                    egui::UiBuilder::new()
                        .id_salt(("bomber_card", i))
                        .sense(Sense::click()),
                    |ui| {
                        let hovered = ui.response().hovered();
                        plan_card(ui, selected, hovered, |ui| {
                            ui.horizontal(|ui| {
                                // Tags first (right to left), so a long name truncates instead of pushing them out.
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    for (text, accent) in tags.iter().rev() {
                                        shell::tag(ui, text, *accent);
                                    }
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(title)
                                                    .font(FontId::new(13.0, theme::bold_family())),
                                            )
                                            .truncate(),
                                        );
                                    });
                                });
                            });
                            ui.label(RichText::new(meta).small().color(c::NEUTRAL_700));
                        });
                    },
                )
                .response;
            resp.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Button,
                    true,
                    self.bomber_selected == Some(i),
                    format!("Plan card {}", i + 1),
                )
            });
            if resp.clicked() {
                clicked = Some(i);
            }
            ui.add_space(4.0);
        }
        if clicked.is_some() {
            self.bomber_selected = clicked;
        }
    }

    fn bomber_center(&mut self, ui: &mut egui::Ui) {
        if self.bomber_slots.is_empty() {
            if empty_state(ui, "Add templates… to begin.", "Add templates…") {
                self.add_bomber_template();
            }
            return;
        }
        let i = self
            .bomber_selected
            .unwrap_or(0)
            .min(self.bomber_slots.len() - 1);
        let mut remove = false;
        let mut duplicate = false;
        {
            let slot = &self.bomber_slots[i];
            let file = slot
                .path
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or("file")
                .to_string();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!("Plan {}", i + 1))
                            .small()
                            .color(c::NEUTRAL_700),
                    );
                    ui.label(
                        RichText::new(&slot.info.name)
                            .font(FontId::new(24.0, theme::heading_family())),
                    );
                    ui.label(
                        RichText::new(format!("{file} · {} units", slot.info.unit_count))
                            .small()
                            .color(c::NEUTRAL_700),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    remove = ui.button("Remove").clicked();
                    duplicate = ui
                        .button("Add again")
                        .on_hover_text("Add this template again as another plan")
                        .clicked();
                });
            });
            show_missing_locale_hint(ui, &slot.path);
        }
        ui.add_space(8.0);

        let slot = &mut self.bomber_slots[i];
        let zones = slot.info.checkzones.clone();
        let suggested_triggers = slot.info.suggested_triggers.clone();
        let timers = slot.info.timers.clone();
        let suggested_end = slot.info.suggested_completion;
        shell::blueprint(ui, c::DIVIDER, |ui| {
            shell::section_title(
                ui,
                "Start checkzones",
                Some("opens this plan, closes the others"),
            );
            if zones.len() > 1 {
                shell::warning(
                    ui,
                    "Several checkzones found. Pick the ones this plan enables and disables.",
                );
            }
            for zone in &zones {
                let mut on = slot.selected_triggers.contains(&zone.index);
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut on, &zone.name).changed() {
                        if on {
                            if !slot.selected_triggers.contains(&zone.index) {
                                slot.selected_triggers.push(zone.index);
                            }
                        } else {
                            slot.selected_triggers.retain(|id| *id != zone.index);
                        }
                    }
                    if suggested_triggers.contains(&zone.index) {
                        ui.label(RichText::new("(suggested)").small().color(c::NEUTRAL_700))
                            .on_hover_text(format!(
                                "Picked because it is named {SUGGESTED_TRIGGER_NAMES}."
                            ));
                    }
                });
            }
            if slot.selected_triggers.is_empty() {
                shell::warning(ui, "Select at least one checkzone.");
            }
            for id in &slot.selected_triggers {
                if let Some(msg) = slot.info.trigger_warnings.get(id) {
                    shell::warning(ui, msg);
                }
            }
        });
        ui.add_space(10.0);
        let end_missing = slot.selected_completion.is_none();
        shell::blueprint(ui, if end_missing { c::WARN } else { c::DIVIDER }, |ui| {
            shell::section_title(ui, "End timer", Some("finishes the plan"));
            if end_missing {
                shell::warning(
                    ui,
                    "No end timer was detected. Select the MCU_Timer that finishes the plan. It should target a Deactivate and/or Delete MCU that lists the units.",
                );
            }
            let selected_label = slot
                .selected_completion
                .and_then(|id| {
                    timers
                        .iter()
                        .find(|t| t.index == id)
                        .map(|t| t.name.clone())
                })
                .unwrap_or_else(|| "Select end timer…".into());
            egui::ComboBox::from_id_salt(format!("bomber-end-{i}"))
                .selected_text(selected_label)
                .width(280.0)
                .show_ui(ui, |ui| {
                    for timer in &timers {
                        let text = if suggested_end == Some(timer.index) {
                            format!("{}  (suggested)", timer.name)
                        } else {
                            timer.name.clone()
                        };
                        ui.selectable_value(&mut slot.selected_completion, Some(timer.index), text);
                    }
                })
                .response
                .on_hover_text(format!(
                    "A timer named {SUGGESTED_END_NAMES} is picked automatically. Triggering the plan also starts a {:.0} hour window in NodeGates. If the plan never finishes, that window pulses this timer.",
                    MISSION_WINDOW_S / 3600.0
                ));
            if let Some(id) = slot.selected_completion {
                if let Some(msg) = slot.info.cleanup_warnings.get(&id) {
                    shell::warning(ui, msg);
                }
            }
        });
        ui.add_space(12.0);

        // Whether these plans are in the mission yet, right where they are listed.
        let n = self.bomber_slots.len();
        let plans = format!("{n} plan{}", if n == 1 { "" } else { "s" });
        if self.bomber_in_forces {
            ui.label(
                RichText::new(format!("✔ Included in mission · {plans}"))
                    .font(FontId::new(13.0, theme::bold_family())),
            );
        } else {
            shell::warning(
                ui,
                &format!("Ready to send · {plans}. Send to Forces (in the header) puts them in the mission; Export Exclusive Pack alone does not."),
            );
        }
        ui.add_space(6.0);
        shell::section_title(ui, "Mutually exclusive plans", Some("one runs, set off by its zones"));
        let mut pick = None;
        for (j, s) in self.bomber_slots.iter().enumerate() {
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
            let sel = j == i;
            resp.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Button,
                    true,
                    sel,
                    format!("Sequence {}", j + 1),
                )
            });
            let (fill, stroke) = if sel {
                (c::ACCENT_100, Stroke::new(1.5_f32, c::ACCENT))
            } else {
                (c::NEUTRAL_100, Stroke::new(1.0_f32, c::DIVIDER))
            };
            let p = ui.painter();
            p.rect_filled(rect, 0.0, fill);
            p.rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Inside);
            p.text(
                rect.left_center() + Vec2::new(10.0, 0.0),
                Align2::LEFT_CENTER,
                format!("Plan {}", j + 1),
                FontId::new(
                    13.0,
                    if sel {
                        theme::bold_family()
                    } else {
                        FontFamily::Proportional
                    },
                ),
                c::TEXT,
            );
            if resp
                .on_hover_text(format!("{} · {}", j + 1, s.info.name))
                .clicked()
            {
                pick = Some(j);
            }
            ui.add_space(4.0);
        }
        shell::hint(
            ui,
            "A start zone opens one plan and closes the rest until its end timer fires.",
            false,
        );
        if let Some(j) = pick {
            self.bomber_selected = Some(j);
        }
        if remove {
            self.bomber_undo.record(
                format!("Removed plan {}", self.bomber_slots[i].info.name),
                (self.bomber_slots.clone(), self.bomber_selected),
            );
            self.bomber_slots.remove(i);
            self.bomber_selected = if self.bomber_slots.is_empty() {
                None
            } else {
                Some(i.min(self.bomber_slots.len() - 1))
            };
        } else if duplicate {
            let s = &self.bomber_slots[i];
            let copy = BomberSlot {
                path: s.path.clone(),
                root: s.root.clone(),
                info: s.info.clone(),
                selected_triggers: s.selected_triggers.clone(),
                selected_completion: s.selected_completion,
            };
            self.bomber_slots.push(copy);
        }
    }

    fn bomber_settings_panel(&mut self, ui: &mut egui::Ui) {
        shell::section_title(ui, "Output", None);
        ui.checkbox(&mut self.bomber_keep_positions, "Export in place");
        shell::hint(
            ui,
            "Off: new templates park on a 10 km grid from 40000, 40000. On: groups stay where they are.",
            false,
        );
        ui.add_space(8.0);
        shell::hint(
            ui,
            "For complex mission profiles designed outside this utility. A strike built in Template Builder is already exclusive when you place it on the map, and its target is chosen there.",
            false,
        );
        ui.add_space(4.0);
        ui.separator();
        shell::section_title(ui, "Naming", None);
        if shell::hint(
            ui,
            "Name start zones and the end timer as listed in Help so they are found automatically.",
            true,
        ) {
            self.open_help(HelpTopic::Exclusive);
        }
        ui.add_space(4.0);
        ui.separator();
        shell::section_title(ui, "Use it for", None);
        shell::hint(
            ui,
            "Groups with heavy logic where only one should run at a time, such as preplanned bomber flights.",
            false,
        );
    }

    fn type_icons(&self, eastern: bool) -> [Option<TextureHandle>; 7] {
        if eastern {
            [
                self.ship_tex_east.clone(),
                self.armor_tex_east.clone(),
                self.supply_tex_east.clone(),
                self.arty_tex_east.clone(),
                self.infantry_tex_east.clone(),
                self.train_tex_east.clone(),
                self.aa_tex_east.clone(),
            ]
        } else {
            [
                self.ship_tex_nato.clone(),
                self.armor_tex_nato.clone(),
                self.supply_tex_nato.clone(),
                self.arty_tex_nato.clone(),
                self.infantry_tex_nato.clone(),
                self.train_tex_nato.clone(),
                self.aa_tex_nato.clone(),
            ]
        }
    }

    /// "Import new templates as": one row of 36 × 28 type buttons.
    fn unit_kind_picker(&mut self, ui: &mut egui::Ui) {
        let icons = self.type_icons(self.recon_eastern);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for kind in UnitKind::ALL {
                if unit_kind_icon_button(
                    ui,
                    icons[kind.index()].as_ref(),
                    kind.label(),
                    &kind.hover(),
                    self.recon_import_kind == kind,
                ) {
                    self.recon_import_kind = kind;
                }
            }
        });
    }

    /// Returns true when the status bar's Undo is clicked.
    fn status_line(&self, ui: &mut egui::Ui) -> bool {
        // An active map tool owns the status line until it is put down (README §6.2).
        if self.mode == AppMode::Map {
            if let Some(msg) = self.map_tool_status() {
                return shell::status_bar(ui, Severity::Info, &msg, self.undo_label());
            }
        }
        let (severity, msg) = match &self.status {
            Status::Idle => match self.idle_problem() {
                Some(problem) => (Severity::Warn, problem),
                None => (Severity::Info, self.idle_hint().to_owned()),
            },
            Status::Info(msg) => (Severity::Info, msg.clone()),
            Status::Warn { lead, items } => {
                let msg = if lead.is_empty() {
                    items.first().cloned().unwrap_or_default()
                } else {
                    lead.clone()
                };
                (Severity::Warn, msg)
            }
            Status::Error(msg) => (Severity::Error, msg.clone()),
        };
        shell::status_bar(ui, severity, &msg, self.undo_label())
    }

    /// What the one-line status bar cannot hold: warning bullets and the rest
    /// of a multi-line message. Shown above the status bar while it lasts.
    fn status_details(&self, ctx: &egui::Context) {
        let lines: Vec<&str> = match &self.status {
            Status::Idle => return,
            Status::Warn { lead, items } => items
                .iter()
                .skip(usize::from(lead.is_empty()))
                .map(String::as_str)
                .collect(),
            Status::Info(msg) | Status::Error(msg) => msg.lines().skip(1).collect(),
        };
        if lines.is_empty() {
            return;
        }
        let warn = matches!(self.status, Status::Warn { .. });
        egui::TopBottomPanel::bottom("status_details")
            .resizable(false)
            .max_height(150.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for line in lines {
                        if warn {
                            ui.label(RichText::new(format!("• {line}")).color(c::WARN_TEXT));
                        } else {
                            ui.label(line);
                        }
                    }
                });
            });
    }

    fn idle_hint(&self) -> &'static str {
        match self.work_mode() {
            AppMode::Template => {
                "Add units, choose Activate or Spawn, then generate a proximity-triggered group."
            }
            AppMode::Fighter => "Ready — no template file required.",
            AppMode::Exclusive => {
                "Add templates or a generated Exclusive Activation pack, then generate."
            }
            AppMode::Recon => match self.recon_submode {
                ReconSubmode::New => {
                    "Add ground-unit templates, set the total and ratio, then generate."
                }
                ReconSubmode::Rework => {
                    "Add exported Random Ground Units packs, then generate a new file."
                }
            },
            AppMode::Airfield => {
                "Load a Freeflight airfield from _gen.mission, then generate the cleaned group."
            }
            AppMode::Map => "Draw a box on the Korea map, then generate icons for that area.",
            AppMode::Mission => "Set the title, weather, and briefing, then create the mission.",
            AppMode::AirTasking => {
                "Add a sortie or a mission. It is listed here and placed on the map."
            }
            AppMode::Forces => {
                "Units placed on the map. Load army groups, or send them from Template and Army Generator."
            }
            AppMode::Settings => {
                "Folders the utility reads and exports to. They are saved for next time."
            }
        }
    }

    /// With nothing else to report, the idle status names the first thing
    /// that blocks Generate on this tab (Exclusive Activation plans).
    fn idle_problem(&self) -> Option<String> {
        match self.work_mode() {
            AppMode::Exclusive => exclusive_first_problem(&self.bomber_slots),
            _ => None,
        }
    }

    fn selected_types(&self) -> (Vec<String>, Vec<i32>) {
        AIRCRAFT_TYPES
            .iter()
            .enumerate()
            .filter(|(i, _)| self.type_enabled[*i])
            .map(|(i, ac)| (ac.id.to_string(), self.type_skill[i]))
            .unzip()
    }

    fn pick_template(&mut self) {
        let picked = dialog::FileDialog::new()
            .add_filter("IL-2 Group", &["Group", "group"])
            .pick_file();
        let Some(path) = picked else {
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => match parse_group_file(&text) {
                Ok(entity) => {
                    if entity.find_by_name("Group 1").is_none()
                        || entity.find_by_name("NodeGates").is_none()
                    {
                        self.status = Status::Error(
                            "File is not an Automatic Fighters group (needs Group 1 and NodeGates)."
                                .into(),
                        );
                        return;
                    }
                    self.status = Status::Info(format!(
                        "Using custom template {}.",
                        path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
                    ));
                    self.custom_path = Some(path);
                    let _ = entity;
                }
                Err(err) => {
                    self.status = Status::Error(format!("Parse failed: {err}"));
                }
            },
            Err(err) => {
                self.status = Status::Error(format!("Could not read file: {err}"));
            }
        }
    }

    fn add_bomber_template(&mut self) {
        let Some(paths) = dialog::FileDialog::new()
            .add_filter("IL-2 Group", &["Group", "group"])
            .pick_files()
        else {
            return;
        };
        let before = self.bomber_slots.len();
        let mut last_err = None;
        let mut loaded_pack = false;
        for path in paths {
            match self.add_bomber_from_path(path.clone()) {
                Ok(from_pack) => {
                    if from_pack {
                        loaded_pack = true;
                        self.bomber_loaded_path = Some(path);
                    }
                }
                Err(err) => last_err = Some(err),
            }
        }
        let added = self.bomber_slots.len().saturating_sub(before);
        if loaded_pack {
            self.bomber_keep_positions = true;
        }
        if added == 0 {
            self.status = Status::Error(
                last_err.unwrap_or_else(|| "No Exclusive Activation templates were added.".into()),
            );
        } else if loaded_pack {
            self.status = Status::Info(format!(
                "Loaded {added} plan(s) from Exclusive Activation. Positions are kept for in-place export. Add another template if you need a new plan."
            ));
        } else if let Some(err) = last_err {
            self.status = Status::Info(format!(
                "Added {added} plan(s). Some files were skipped: {err}"
            ));
        } else {
            self.status = Status::Info(format!("Added {added} plan(s)."));
        }
    }

    fn add_bomber_from_path(&mut self, path: PathBuf) -> Result<bool, String> {
        let text =
            std::fs::read_to_string(&path).map_err(|err| format!("Could not read file: {err}"))?;
        let entity = parse_group_file(&text)
            .or_else(|_| parse_il2_document(&text))
            .map_err(|err| format!("Parse failed: {err}"))?;
        if looks_like_exclusive_pack(&entity) {
            let plans = extract_exclusive_plans(&entity)?;
            for plan in plans {
                self.push_bomber_slot(path.clone(), plan)?;
            }
            return Ok(true);
        }
        self.push_bomber_slot(path, entity)?;
        Ok(false)
    }

    fn push_bomber_slot(
        &mut self,
        path: PathBuf,
        root: crate::ast::Il2Entity,
    ) -> Result<(), String> {
        let info = inspect_plan(&root)?;
        self.bomber_slots.push(BomberSlot {
            selected_triggers: info.suggested_triggers.clone(),
            selected_completion: info.suggested_completion,
            info,
            path,
            root,
        });
        Ok(())
    }

    fn generate_bomber_file(&mut self) {
        if self.bomber_slots.is_empty() {
            self.status = Status::Error("Add at least one template.".into());
            return;
        }

        let mut inputs = Vec::new();
        let mut locale_paths = Vec::new();
        for (n, slot) in self.bomber_slots.iter().enumerate() {
            if slot.selected_triggers.is_empty() {
                self.status = Status::Error(format!(
                    "Plan {} needs at least one checkzone selected.",
                    n + 1
                ));
                return;
            }
            let Some(end_id) = slot.selected_completion else {
                self.status = Status::Error(format!("Plan {} needs an end timer selected.", n + 1));
                return;
            };
            locale_paths.push(slot.path.clone());
            inputs.push(BomberInput {
                label: slot.info.name.clone(),
                source_key: slot.path.to_string_lossy().to_string(),
                trigger_zone_ids: slot.selected_triggers.clone(),
                completion_timer_id: end_id,
                root: slot.root.clone(),
            });
        }

        let mut generated = match link_bomber_plans_with(&inputs, self.bomber_keep_positions) {
            Ok(g) => g,
            Err(err) => {
                self.status = Status::Error(err);
                return;
            }
        };
        let terrain_note = self.apply_terrain(&mut generated);
        crate::template::repair_home_prox(&mut generated);
        crate::template::end_strikes_once(&mut generated);
        crate::template::ground_ai_rtb(&mut generated);
        let text = serialize_group(&generated);
        let suggested = format!("Exclusive_Activation_{}plan.Group", self.bomber_slots.len());
        let Some(save_path) = dialog::FileDialog::new()
            .add_filter("IL-2 Group", &["Group"])
            .set_file_name(&suggested)
            .save_file()
        else {
            return;
        };

        let n = self.bomber_slots.len();
        let place = if self.bomber_keep_positions {
            "in place"
        } else {
            "on the parking grid"
        };
        let summary = format!(
            "Wrote {n} exclusive plan{} {place}",
            if n == 1 { "" } else { "s" }
        );
        self.status = save_with_sidecars(&save_path, &text, &locale_paths, &summary);
        if !matches!(self.status, Status::Error(_)) {
            self.bomber_loaded_path = None;
        }
        self.add_terrain_note(terrain_note);
    }

    fn add_recon_from_path(&mut self, path: PathBuf) -> Result<(), String> {
        if self.recon_slots.iter().any(|s| s.path == path) {
            return Ok(());
        }
        let text =
            std::fs::read_to_string(&path).map_err(|err| format!("Could not read file: {err}"))?;
        let entity = parse_group_file(&text).map_err(|err| format!("Parse failed: {err}"))?;
        if looks_like_placed_pack(&entity) {
            return Err(
                "that file is a placed pack — open Rework Existing and use Add pack…".into(),
            );
        }
        let info = inspect_unit(&entity)?;
        let kind = if entity.count_block_type("Train") > 0
            || info.route.as_ref().is_some_and(|r| r.rail)
        {
            UnitKind::Train
        } else if crate::weapon_range::group_is_infantry(&entity) {
            UnitKind::Infantry
        } else if crate::weapon_range::group_is_antiair(&entity) {
            UnitKind::AntiAir
        } else {
            self.recon_import_kind
        };
        self.recon_slots.push(ReconSlot {
            selected_triggers: info.suggested_triggers.clone(),
            restore_start: info
                .suggested_restore()
                .map(|c| c.name.clone())
                .unwrap_or_default(),
            info,
            kind,
            influence: 10,
            detected: None,
            sources: Vec::new(),
            path,
        });
        Ok(())
    }

    fn add_recon_paths(&mut self, paths: Vec<PathBuf>) {
        let before = self.recon_slots.len();
        let mut last_err = None;
        for path in paths {
            if let Err(err) = self.add_recon_from_path(path) {
                last_err = Some(err);
            }
        }
        let added = self.recon_slots.len().saturating_sub(before);
        if added == 0 {
            self.status = Status::Error(
                last_err.unwrap_or_else(|| "No ground-unit .Group files were added.".into()),
            );
        } else if let Some(err) = last_err {
            self.status = Status::Info(format!(
                "Added {added} template(s). Some files were skipped: {err}"
            ));
        } else {
            self.status = Status::Info(format!("Added {added} ground-unit template(s)."));
        }
    }

    fn add_recon_template(&mut self) {
        let Some(paths) = settings::in_folder(dialog::FileDialog::new(), &self.army_folder)
            .add_filter("IL-2 Group", &["Group", "group"])
            .pick_files()
        else {
            return;
        };
        self.add_recon_paths(paths);
    }

    fn add_recon_folder(&mut self) {
        let Some(dir) = dialog::FileDialog::new().pick_folder() else {
            return;
        };
        let paths = group_files_in_dir(&dir);
        if paths.is_empty() {
            self.status = Status::Error(format!(
                "No .Group files in {}.",
                dir.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("that folder")
            ));
            return;
        }
        self.add_recon_paths(paths);
    }

    /// The Army Generator group for the current templates and mix, with the
    /// template paths whose translation sidecars go next to it, a default
    /// file name, a summary for the status line and the terrain note.
    #[allow(clippy::type_complexity)]
    fn build_recon_group(
        &mut self,
    ) -> Result<(String, Vec<PathBuf>, String, String, Option<(String, bool)>), String> {
        if self.recon_slots.is_empty() {
            return Err("Add at least one unit template.".into());
        }
        let weights: Vec<u32> = self.recon_slots.iter().map(|s| s.influence).collect();
        if weights.iter().all(|w| *w == 0) {
            return Err("Set influence above 0 on at least one template.".into());
        }
        let copies = allocate_copies(&weights, self.recon_total as usize);

        let mut inputs = Vec::new();
        let mut locale_paths = Vec::new();
        for (slot, n) in self.recon_slots.iter().zip(copies.iter()) {
            if *n == 0 {
                continue;
            }
            if slot.selected_triggers.is_empty() {
                return Err(format!("Select a Zone In for {}.", slot.info.name));
            }
            let text = std::fs::read_to_string(&slot.path)
                .map_err(|err| format!("Could not read template: {err}"))?;
            let root = parse_group_file(&text).map_err(|err| format!("Parse failed: {err}"))?;
            locale_paths.push(slot.path.clone());
            inputs.push(ReconInput {
                label: slot.info.name.clone(),
                trigger_zone_ids: slot.selected_triggers.clone(),
                copies: *n,
                root,
            });
        }

        let mut generated = generate_recon_ex(
            &inputs,
            ReconBuild {
                activate_percent: self.recon_percent,
                keep_positions: self.recon_keep_positions,
                start_delay_s: self.recon_start_delay_s as f64,
                group_delay_s: self.recon_group_delay_ms as f64 / 1000.0,
                spawn_all: self.recon_strip_randomizer,
            },
        )?;
        let terrain_note = self.apply_terrain(&mut generated);
        crate::template::ground_ai_rtb(&mut generated);
        let text = serialize_group(&generated);
        let mix = allocate_mix(&weights, self.recon_total as usize, self.recon_percent);
        let live: usize = mix.iter().map(|m| m.activate).sum();
        let suggested = if self.recon_strip_randomizer {
            format!("Army_{}.Group", self.recon_total)
        } else {
            format!("Random_Ground_Units_{}of{}.Group", live, self.recon_total)
        };
        let delay_note = recon_delay_note(self.recon_start_delay_s, self.recon_group_delay_ms);
        let summary = if self.recon_strip_randomizer {
            format!(
                "Wrote {} placements (all spawn{delay_note})",
                self.recon_total
            )
        } else {
            format!(
                "Wrote {} placements (exactly {} live{delay_note})",
                self.recon_total, live
            )
        };
        Ok((text, locale_paths, suggested, summary, terrain_note))
    }

    fn generate_recon_file(&mut self) {
        let (text, locale_paths, suggested, summary, terrain_note) =
            match self.build_recon_group() {
                Ok(built) => built,
                Err(err) => {
                    self.status = Status::Error(err);
                    return;
                }
            };
        let Some(save_path) = settings::in_folder(dialog::FileDialog::new(), &self.army_folder)
            .add_filter("IL-2 Group", &["Group"])
            .set_file_name(&suggested)
            .save_file()
        else {
            return;
        };
        self.status = save_with_sidecars(&save_path, &text, &locale_paths, &summary);
        self.add_terrain_note(terrain_note);
    }

    /// Army Generator › Send to Forces › Units: the same group Export writes, kept in
    /// the session library and placed on Forces › Units.
    fn send_army_to_units(&mut self) {
        let (text, locale_paths, suggested, _summary, terrain_note) =
            match self.build_recon_group() {
                Ok(built) => built,
                Err(err) => {
                    self.status = Status::Error(err);
                    return;
                }
            };
        let name = suggested.trim_end_matches(".Group").to_string();
        let result = write_library_group(&name, &text, &locale_paths)
            .and_then(|path| self.add_map_army_file(path));
        self.status = match result {
            Ok(side) => Status::Info(format!(
                "Sent {name} to Forces › Units ({side}). It is placed along the front."
            )),
            Err(err) => Status::Error(err),
        };
        self.add_terrain_note(terrain_note);
    }

    fn add_placed_from_path(&mut self, path: PathBuf) -> Result<(), String> {
        let root = load_group(&path)?;
        let info = inspect_placed_pack(&root)?;
        drop_rework_path(&mut self.recon_rework, &path);
        for ty in info.types {
            let mut unit = ty.unit;
            unit.name = ty.name.clone();
            if let Some(existing) = self
                .recon_rework
                .iter_mut()
                .find(|s| s.info.name == ty.name)
            {
                existing.sources.push((path.clone(), ty.copy_count));
                existing.detected = Some(existing.sources.iter().map(|(_, n)| *n).sum());
            } else {
                self.recon_rework.push(ReconSlot {
                    selected_triggers: unit.suggested_triggers.clone(),
                    restore_start: unit
                        .suggested_restore()
                        .map(|c| c.name.clone())
                        .unwrap_or_default(),
                    info: unit,
                    kind: UnitKind::Armor,
                    influence: self.recon_percent,
                    detected: Some(ty.copy_count),
                    sources: vec![(path.clone(), ty.copy_count)],
                    path: path.clone(),
                });
            }
        }
        Ok(())
    }

    fn add_placed_packs(&mut self) {
        let Some(paths) = settings::in_folder(dialog::FileDialog::new(), &self.army_folder)
            .add_filter("IL-2 Group", &["Group", "group"])
            .pick_files()
        else {
            return;
        };
        let mut errors = Vec::new();
        let mut added = 0usize;
        for path in paths {
            match self.add_placed_from_path(path.clone()) {
                Ok(()) => added += 1,
                Err(err) => {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                    errors.push(format!("{name}: {err}"));
                }
            }
        }
        if added == 0 {
            self.status = Status::Error(
                errors
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| "No placed pack was added.".into()),
            );
            return;
        }
        let types = self.recon_rework.len();
        let copies: usize = self.recon_rework.iter().filter_map(|s| s.detected).sum();
        let extra = if errors.is_empty() {
            String::new()
        } else {
            format!(" Some files were skipped: {}", errors.join("; "))
        };
        self.status = Status::Info(format!(
            "Now {types} unit type(s), {copies} groups on the map.{extra}"
        ));
    }

    fn generate_rework_file(&mut self) {
        if self.recon_rework.is_empty() {
            self.status = Status::Error("Add a placed pack first.".into());
            return;
        }
        for slot in &self.recon_rework {
            if self.recon_strip_randomizer {
                if slot.restore_start.is_empty() {
                    self.status = Status::Error(format!(
                        "Select a start timer or checkzone for {}.",
                        slot.info.name
                    ));
                    return;
                }
            } else if slot.selected_triggers.is_empty() {
                self.status = Status::Error(format!("Select a Zone In for {}.", slot.info.name));
                return;
            }
        }
        let mut paths = Vec::new();
        for slot in &self.recon_rework {
            for (path, _) in &slot.sources {
                if !paths.iter().any(|p| p == path) {
                    paths.push(path.clone());
                }
            }
            if slot.sources.is_empty() && !paths.iter().any(|p| p == &slot.path) {
                paths.push(slot.path.clone());
            }
        }
        let mut roots = Vec::new();
        for path in &paths {
            match load_group(path) {
                Ok(root) => roots.push(root),
                Err(err) => {
                    self.status = Status::Error(err);
                    return;
                }
            }
        }
        let keep_types: Vec<String> = self
            .recon_rework
            .iter()
            .map(|s| s.info.name.clone())
            .collect();
        let mut combined = match combine_placed_packs(&roots, &keep_types) {
            Ok(g) => g,
            Err(err) => {
                self.status = Status::Error(err);
                return;
            }
        };
        if self.recon_strip_randomizer {
            let type_starts: Vec<(String, String)> = self
                .recon_rework
                .iter()
                .map(|s| (s.info.name.clone(), s.restore_start.clone()))
                .collect();
            let n = match restore_always_on(&mut combined, &type_starts) {
                Ok(n) => n,
                Err(err) => {
                    self.status = Status::Error(err);
                    return;
                }
            };
            let terrain_note = self.apply_terrain(&mut combined);
            let text = serialize_group(&combined);
            let suggested = format!("Ground_Units_{n}_always_on.Group");
            let Some(save_path) = settings::in_folder(dialog::FileDialog::new(), &self.army_folder)
                .add_filter("IL-2 Group", &["Group"])
                .set_file_name(&suggested)
                .save_file()
            else {
                return;
            };
            self.status = save_with_sidecars(
                &save_path,
                &text,
                &paths,
                &format!(
                    "Removed randomizer from {n} groups. Mission Begin fires the selected start MCU on each copy."
                ),
            );
            self.add_terrain_note(terrain_note);
            return;
        }
        let type_percents: Vec<(String, u32)> = self
            .recon_rework
            .iter()
            .map(|s| (s.info.name.clone(), s.influence.clamp(1, 100)))
            .collect();
        let start_s = self.recon_start_delay_s as f64;
        let delay_s = self.recon_group_delay_ms as f64 / 1000.0;
        let n = match apply_randomizer_typed(&mut combined, &type_percents, start_s, delay_s) {
            Ok(n) => n,
            Err(err) => {
                self.status = Status::Error(err);
                return;
            }
        };
        let live: usize = self
            .recon_rework
            .iter()
            .map(|s| wanted_winners(s.detected.unwrap_or(0), s.influence.clamp(1, 100)))
            .sum();
        let terrain_note = self.apply_terrain(&mut combined);
        let text = serialize_group(&combined);
        let suggested = format!("Random_Ground_Units_{live}of{n}.Group");
        let Some(save_path) = settings::in_folder(dialog::FileDialog::new(), &self.army_folder)
            .add_filter("IL-2 Group", &["Group"])
            .set_file_name(&suggested)
            .save_file()
        else {
            return;
        };
        let delay_note = recon_delay_note(self.recon_start_delay_s, self.recon_group_delay_ms);
        self.status = save_with_sidecars(
            &save_path,
            &text,
            &paths,
            &format!("Reworked {n} groups (exactly {live} live{delay_note})"),
        );
        self.add_terrain_note(terrain_note);
    }

    /// Automatic Fighters › Add to Forces: place the configured pack in the
    /// zone of its country's side, as Place DPRK / Place NATO do, so it is
    /// listed on Forces and written into the base map.
    fn add_fighters_to_forces(&mut self) {
        let eastern = crate::aircraft::country_is_nato(self.country) == Some(false);
        let side = if eastern { "DPRK" } else { "NATO" };
        let replaced = self.map_fighters.is_some() || !self.map_imported_fighters.is_empty();
        self.place_map_fighters(eastern);
        if let Status::Info(msg) = &self.status {
            let note = if replaced {
                " It replaced the fighters placed before (Ctrl Z brings them back)."
            } else {
                ""
            };
            self.status = Status::Info(format!("Added to Forces ({side}). {msg}{note}"));
        }
    }

    fn generate_fighter_file(&mut self) {
        let root = match self.configured_fighter_root(self.country) {
            Ok(e) => e,
            Err(err) => {
                self.status = Status::Error(err);
                return;
            }
        };

        let mut generated = match generate_pack(&root, self.linked_groups as usize) {
            Ok(g) => g,
            Err(err) => {
                self.status = Status::Error(err);
                return;
            }
        };
        apply_overrides(&mut generated, "", self.country);
        generated.set_name(&linked_fighter_pack_name(
            self.country,
            self.linked_groups as usize,
        ));
        let terrain_note = self.apply_terrain(&mut generated);
        crate::template::ground_ai_rtb(&mut generated);
        let text = serialize_group(&generated);

        let suggested = fighter_pack_filename(self.country, self.linked_groups as usize);
        let Some(save_path) = dialog::FileDialog::new()
            .add_filter("IL-2 Group", &["Group"])
            .set_file_name(&suggested)
            .save_file()
        else {
            return;
        };

        match std::fs::write(&save_path, text) {
            Ok(()) => {
                self.status = Status::Info(format!(
                    "Wrote a {}-pack, {} flights of {} ({}) to {}.",
                    self.linked_groups,
                    self.flight_count,
                    self.max_in_flight,
                    COUNTRIES
                        .iter()
                        .find(|(id, _)| *id == self.country)
                        .map(|(_, l)| *l)
                        .unwrap_or("?"),
                    save_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file")
                ));
            }
            Err(err) => {
                self.status = Status::Error(format!("Could not write file: {err}"));
            }
        }
        self.add_terrain_note(terrain_note);
    }
}

/// Army Generator type button (README §5.2): 36 × 28, the type texture in
/// the middle, the type name on hover and in the accessibility label.
fn unit_kind_icon_button(
    ui: &mut egui::Ui,
    tex: Option<&TextureHandle>,
    fallback: &str,
    hover: &str,
    selected: bool,
) -> bool {
    const SIZE: Vec2 = Vec2::new(36.0, 28.0);
    let Some(tex) = tex else {
        return ui
            .add(egui::Button::selectable(selected, fallback).min_size(SIZE))
            .on_hover_text(hover)
            .clicked();
    };
    let (rect, resp) = ui.allocate_exact_size(SIZE, Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, fallback)
    });
    if ui.is_rect_visible(rect) {
        let (fill, border) = if selected {
            (c::ACCENT_200, c::ACCENT)
        } else if resp.hovered() {
            (c::ACCENT_100, c::ACCENT)
        } else {
            (Color32::TRANSPARENT, c::DIVIDER)
        };
        let p = ui.painter();
        p.rect_filled(rect, 2.0, fill);
        p.rect_stroke(
            rect,
            2.0,
            Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );
        egui::Image::new((tex.id(), Vec2::splat(20.0)))
            .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(20.0)));
    }
    resp.on_hover_text(hover).clicked()
}

fn load_model_png(bytes: &[u8]) -> ColorImage {
    decode_png(bytes)
        .or_else(|| decode_png(model_spec::PLACEHOLDER_PNG))
        .unwrap_or_else(|| ColorImage::from_rgba_unmultiplied([1, 1], &[160, 160, 160, 255]))
}

fn decode_png(bytes: &[u8]) -> Option<ColorImage> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        img.as_raw(),
    ))
}

fn group_files_in_dir(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|path| {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("group"))
        })
        .collect();
    paths.sort();
    paths
}

fn load_group(path: &Path) -> Result<crate::ast::Il2Entity, String> {
    let text =
        std::fs::read_to_string(path).map_err(|err| format!("Could not read file: {err}"))?;
    parse_group_file(&text).map_err(|err| {
        // A flat "Save Selection to File" export has many root blocks and no Group.
        match parse_il2_document(&text) {
            Ok(root) if root.children.len() > 1 && root.name() == Some("Airfield") => format!(
                "{} holds {} separate blocks, not one Group. Group them in the mission editor, then save the group and add that file.",
                path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
                root.children.len()
            ),
            _ => format!("Parse failed: {err}"),
        }
    })
}

fn drop_rework_path(slots: &mut Vec<ReconSlot>, path: &Path) {
    for slot in slots.iter_mut() {
        slot.sources.retain(|(p, _)| p != path);
        slot.detected = Some(slot.sources.iter().map(|(_, n)| *n).sum());
        if let Some((first, _)) = slot.sources.first() {
            slot.path = first.clone();
        }
    }
    slots.retain(|s| !s.sources.is_empty());
}

/// A fixed-width side panel whose contents scroll on their own (README §6.1).
/// Fighter Pack preview: group card and NodeGate link sizes.
const PACK_CARD_W: f32 = 120.0;
const PACK_CARD_H: f32 = 52.0;
const PACK_LINK_W: f32 = 70.0;

/// Whole numbers with a space every three digits: 227880 → "227 880".
fn group_digits(value: f64) -> String {
    let n = value.round() as i64;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(ch);
    }
    if n < 0 {
        out.insert(0, '-');
    }
    out
}

/// Which labels to draw along a strip: taken left to right, a label is
/// skipped when it would come within `gap` of the last drawn one.
fn strip_labels_shown(lefts: &[f32], widths: &[f32], gap: f32) -> Vec<bool> {
    let mut order: Vec<usize> = (0..lefts.len()).collect();
    order.sort_by(|a, b| lefts[*a].total_cmp(&lefts[*b]));
    let mut shown = vec![false; lefts.len()];
    let mut last_right = f32::NEG_INFINITY;
    for i in order {
        if lefts[i] >= last_right + gap {
            shown[i] = true;
            last_right = lefts[i] + widths[i];
        }
    }
    shown
}

/// Exclusive Activation card tags: what a plan lacks, else "⚠ Check" when a
/// selected zone or the end timer has a wiring warning, else "Ready".
fn plan_tags(slot: &BomberSlot) -> Vec<(&'static str, bool)> {
    let mut tags = Vec::new();
    if slot.selected_triggers.is_empty() {
        tags.push(("⚠ Checkzone", false));
    }
    if slot.selected_completion.is_none() {
        tags.push(("⚠ End timer", false));
    }
    if tags.is_empty() {
        let warned = slot
            .selected_triggers
            .iter()
            .any(|id| slot.info.trigger_warnings.contains_key(id))
            || slot
                .selected_completion
                .is_some_and(|id| slot.info.cleanup_warnings.contains_key(&id));
        tags.push(if warned {
            ("⚠ Check", false)
        } else {
            ("Ready", true)
        });
    }
    tags
}

/// The first plan that cannot generate, as the idle status names it.
fn exclusive_first_problem(slots: &[BomberSlot]) -> Option<String> {
    slots.iter().enumerate().find_map(|(n, slot)| {
        if slot.selected_triggers.is_empty() {
            Some(format!("Plan {} has no start checkzone", n + 1))
        } else if slot.selected_completion.is_none() {
            Some(format!("Plan {} has no end timer", n + 1))
        } else {
            None
        }
    })
}

/// A plan card: `shell::card` plus the hover state (ACCENT_100 fill, ACCENT border).
fn plan_card<R>(
    ui: &mut egui::Ui,
    selected: bool,
    hovered: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let (stroke, fill) = if selected || hovered {
        (Stroke::new(1.0_f32, c::ACCENT), c::ACCENT_100)
    } else {
        (Stroke::new(1.0_f32, c::DIVIDER), Color32::TRANSPARENT)
    };
    let inner = egui::Frame::new()
        .stroke(stroke)
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    if selected {
        shell::corner_marks(ui.painter(), inner.response.rect, c::MARK);
    }
    inner.inner
}

fn side_panel(
    ctx: &egui::Context,
    id: &str,
    left: bool,
    width: f32,
    add: impl FnOnce(&mut egui::Ui),
) {
    let panel = if left {
        egui::SidePanel::left(id.to_owned())
    } else {
        egui::SidePanel::right(id.to_owned())
    };
    panel.exact_width(width).resizable(false).show(ctx, |ui| {
        egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(6.0);
                add(ui);
            });
    });
}

/// The center panel of a tab, scrolling on its own.
fn center_panel(ctx: &egui::Context, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::CentralPanel::default().show(ctx, |ui| {
        egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(6.0);
                add(ui);
            });
    });
}

/// Empty center: names the first step and offers its button (README §4).
/// Returns true when the button is clicked.
fn empty_state(ui: &mut egui::Ui, text: &str, button: &str) -> bool {
    let mut clicked = false;
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(text).color(c::NEUTRAL_800));
        ui.add_space(8.0);
        clicked = ui.button(button).on_hover_text("Ctrl O").clicked();
    });
    clicked
}

/// 32 px blueprint grid behind a canvas-like center.
fn paint_blueprint_grid(painter: &egui::Painter, rect: Rect) {
    let grid = Stroke::new(1.0_f32, c::NEUTRAL_200);
    let mut x = rect.left() + 32.0;
    while x < rect.right() {
        painter.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            grid,
        );
        x += 32.0;
    }
    let mut y = rect.top() + 32.0;
    while y < rect.bottom() {
        painter.line_segment(
            [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
            grid,
        );
        y += 32.0;
    }
}

/// One card per Army Generator template (README §5.2). Returns the index
/// whose Remove was clicked; the caller records undo and removes it.
fn recon_slot_list(
    ui: &mut egui::Ui,
    slots: &mut [ReconSlot],
    influence_label: Option<&str>,
    kind_icons: Option<[Option<TextureHandle>; 7]>,
    side: shell::Side,
) -> Option<usize> {
    let mut remove = None;
    for i in 0..slots.len() {
        shell::card(ui, false, |ui| {
            ui.horizontal(|ui| {
                shell::side_marker(ui, side, 12.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{} · {}", i + 1, slots[i].info.name))
                            .font(FontId::new(13.0, theme::bold_family())),
                    )
                    .truncate(),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if shell::link(ui, "Remove").clicked() {
                        remove = Some(i);
                    }
                });
            });
            let file = slots[i]
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_string();
            let file = if slots[i].sources.len() > 1 {
                format!("{} + {} more", file, slots[i].sources.len() - 1)
            } else {
                file
            };
            let mut meta = format!("{file} · {}", recon_counts_line(&slots[i].info));
            if let Some(n) = slots[i].detected {
                meta.push_str(&format!(" · {n} on the map"));
            }
            ui.label(RichText::new(meta).small().color(c::NEUTRAL_700));
            if let Some(icons) = &kind_icons {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for k in UnitKind::ALL {
                        if unit_kind_icon_button(
                            ui,
                            icons[k.index()].as_ref(),
                            k.label(),
                            &k.hover(),
                            slots[i].kind == k,
                        ) {
                            slots[i].kind = k;
                        }
                    }
                });
            }
            show_missing_locale_hint(ui, &slots[i].path);
            if let Some(label) = influence_label {
                ui.horizontal(|ui| {
                    ui.label(label);
                    ui.add(egui::Slider::new(&mut slots[i].influence, 0..=100).trailing_fill(true));
                });
            }
            let zones = slots[i].info.checkzones.clone();
            let suggested = slots[i].info.suggested_triggers.clone();
            if !zones.is_empty() {
                // The checkzone *name* the scan matches is literal; Help lists it.
                ui.label(RichText::new("Zone In checkzones").small().color(c::NEUTRAL_700)).on_hover_text(format!(
                    "Checkzones named {SUGGESTED_ZONE_NAMES} are marked (suggested). Help › Army Generator lists the MCUs a template needs."
                ));
            }
            for zone in &zones {
                let mut on = slots[i].selected_triggers.contains(&zone.index);
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut on, &zone.name).changed() {
                        if on {
                            if !slots[i].selected_triggers.contains(&zone.index) {
                                slots[i].selected_triggers.push(zone.index);
                            }
                        } else {
                            slots[i].selected_triggers.retain(|id| *id != zone.index);
                        }
                    }
                    if suggested.contains(&zone.index) {
                        ui.label(RichText::new("(suggested)").small().color(c::NEUTRAL_700));
                    }
                });
            }
            if slots[i].selected_triggers.is_empty() {
                shell::warning(ui, "Select at least one Zone In.");
            }
        });
        ui.add_space(4.0);
    }
    remove
}

/// "6 vehicles", "1 train, 2 blocks": what a template holds, zero counts left out.
fn recon_counts_line(info: &UnitPlanInfo) -> String {
    let vehicles = info
        .vehicle_count
        .saturating_sub(info.ship_count + info.train_count);
    let parts: Vec<String> = [
        (vehicles, "vehicle", "vehicles"),
        (info.ship_count, "ship", "ships"),
        (info.train_count, "train", "trains"),
        (info.block_count, "block", "blocks"),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .map(|(n, one, many)| format!("{n} {}", if n == 1 { one } else { many }))
    .collect();
    if parts.is_empty() {
        "no units".to_string()
    } else {
        parts.join(", ")
    }
}

fn recon_dserver_note(ui: &mut egui::Ui) {
    shell::warning(
        ui,
        "DServer: keep under 30 random units per mission. Packs cap at 64 copies.",
    );
}

fn recon_delay_note(start_s: u32, group_ms: u32) -> String {
    let mut parts = Vec::new();
    if start_s > 0 {
        parts.push(format!("{start_s} s start delay"));
    }
    if group_ms > 0 {
        parts.push(format!("{group_ms} ms between groups"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(", {}", parts.join(", "))
    }
}

fn air_control(
    ui: &mut egui::Ui,
    index: usize,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
) {
    let (label, hint) = AIR_CONTROLS[index];
    ui.label(label).on_hover_text(hint);
    ui.horizontal(|ui| {
        ui.add(
            egui::Slider::new(value, range.clone())
                .show_value(false)
                .trailing_fill(true),
        );
        ui.add(egui::DragValue::new(value).range(range).speed(0.2));
    });
}

/// One wheel notch while the pointer is on the number. Scroll up increases it.
/// The panel does not scroll at the same time.
fn scroll_notches(ui: &mut egui::Ui, hovered: bool) -> i32 {
    if !hovered {
        return 0;
    }
    let (raw, smooth) = ui.input(|i| (i.raw_scroll_delta.y, i.smooth_scroll_delta.y));
    if raw.abs() < 1.0 && smooth.abs() < 1.0 {
        return 0;
    }
    ui.input_mut(|i| {
        i.raw_scroll_delta.y = 0.0;
        i.smooth_scroll_delta.y = 0.0;
    });
    if raw.abs() < 1.0 {
        return 0;
    }
    if raw > 0.0 { 1 } else { -1 }
}

fn step_buttons(ui: &mut egui::Ui, up: &str, down: &str) -> i32 {
    let mut delta = 0;
    if ui
        .add_sized([28.0, 28.0], egui::Button::new("+"))
        .on_hover_text(up)
        .clicked()
    {
        delta += 1;
    }
    if ui
        .add_sized([28.0, 28.0], egui::Button::new("-"))
        .on_hover_text(down)
        .clicked()
    {
        delta -= 1;
    }
    delta
}

/// Slider plus the number, with `+` / `-` and the scroll wheel beside the number.
fn stepped_count(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
) {
    ui.label(label);
    let width = ui.available_width();
    ui.horizontal(|ui| {
        let slider_w = (width - 52.0 - 28.0 * 2.0 - 8.0 * 4.0).clamp(48.0, 110.0);
        ui.spacing_mut().slider_width = slider_w;
        ui.add(
            egui::Slider::new(value, range.clone())
                .show_value(false)
                .trailing_fill(true),
        );
        let number = ui.add(egui::DragValue::new(value).range(range.clone()).speed(0.2));
        let buttons = step_buttons(ui, "Up", "Down");
        let notches = scroll_notches(ui, number.hovered());
        let delta = buttons + notches;
        if delta != 0 {
            let next = *value as i32 + delta;
            *value = next.clamp(*range.start() as i32, *range.end() as i32) as u32;
        }
    });
}

/// Altitude number with `+` / `-` (100 m) and the scroll wheel.
fn stepped_altitude(ui: &mut egui::Ui, label: &str, value: &mut f32) {
    let range = 100.0..=9000.0;
    ui.horizontal(|ui| {
        ui.add_sized([36.0, 28.0], egui::Label::new(label));
        let number = ui.add(
            egui::DragValue::new(value)
                .range(range.clone())
                .speed(25.0)
                .suffix(" m"),
        );
        let buttons = step_buttons(ui, "Up 100 m", "Down 100 m");
        let notches = scroll_notches(ui, number.hovered());
        let delta = buttons + notches;
        if delta != 0 {
            *value = (*value + delta as f32 * 100.0).clamp(*range.start(), *range.end());
        }
    });
}

fn labeled_slider(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
) {
    labeled_slider_suffix(ui, label, value, range, "");
}

/// `labeled_slider` whose value box carries a unit, e.g. "60%".
pub(super) fn labeled_slider_suffix(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
    suffix: &str,
) {
    ui.label(label);
    ui.horizontal(|ui| {
        ui.add(
            egui::Slider::new(value, range.clone())
                .show_value(false)
                .trailing_fill(true),
        );
        ui.add(
            egui::DragValue::new(value)
                .range(range)
                .speed(0.2)
                .suffix(suffix),
        );
    });
}

fn show_missing_locale_hint(ui: &mut egui::Ui, group_path: &Path) {
    if has_sidecars(group_path) {
        return;
    }
    ui.add_space(4.0);
    ui.label(
        RichText::new(
            "No translation files (.eng, …) next to this group. Re-export from the editor to create them.",
        )
        .color(c::WARN_TEXT),
    );
}

fn save_with_sidecars(
    save_path: &Path,
    text: &str,
    locale_paths: &[PathBuf],
    summary: &str,
) -> Status {
    if let Err(err) = std::fs::write(save_path, text) {
        return Status::Error(format!("Could not write file: {err}"));
    }
    let file = save_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let missing = locale_paths.iter().filter(|p| !has_sidecars(p)).count();
    let sidecars = merge_template_sidecars(locale_paths);
    match write_sidecars(save_path, &sidecars) {
        Ok(exts) if !exts.is_empty() => {
            let extra = if missing > 0 {
                format!(
                    "; {} template(s) had no translation files — re-export from the editor if icons need labels",
                    missing
                )
            } else {
                String::new()
            };
            Status::Info(format!(
                "{summary} plus {} to {file}{extra}.",
                exts.join("/")
            ))
        }
        Ok(_) => {
            let extra = if missing > 0 {
                " No translation files were next to the templates — re-export from the editor if icons need labels."
            } else {
                ""
            };
            Status::Info(format!("{summary} to {file}.{extra}"))
        }
        Err(err) => Status::Error(format!("Wrote the group, but language files failed: {err}")),
    }
}
