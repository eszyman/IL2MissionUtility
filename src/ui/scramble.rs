//! # scramble.rs — Airfields › Scramble and Activation › Scramble
//!
//! **Airfields › Scramble** (sub-mode between Airbases and Harvester). Left:
//! the airbases in the map area with a switch each. Middle: the selected
//! field's diagram (runway, player spawn, where each element appears, the
//! climb-out direction) and the timing. Right: the aircraft pool (types, each
//! with a skill) and the size range of each element. Settings live on
//! `AirbaseSlot::scramble`; `crate::scramble` writes them.
//!
//! **Activation › Scramble.** Every scramble in play, what it costs the
//! server, and the shared "Active at once" cap (the same `air_options`
//! numbers Air Tasking uses; scrambles take credits like sorties).
//!
//! Hooks: `airfield_scramble_page`, `scramble_requests`,
//! `scramble_activation_list`, `scramble_activation_cap`,
//! `scramble_activation_center`.

use eframe::egui::{self, Color32, FontId, Pos2, RichText, Sense, Stroke, Vec2};

use crate::airstart;
use crate::scramble::{MAX_SCRAMBLE, ScrambleConfig, ScramblePreview, ScrambleType};
use crate::shell;
use crate::theme::{self, c};

use super::airfield::field_is_nato;
use super::{
    ActivationView, AirfieldView, builder, center_panel, labeled_slider_suffix, side_panel,
};

const RUNWAY_COLOR: Color32 = Color32::from_rgb(0xc0, 0x39, 0x2b);
const RAMP_COLOR: Color32 = Color32::from_rgb(0xd6, 0x8a, 0x1c);
const PARKED_COLOR: Color32 = Color32::from_rgb(0x2e, 0x6d, 0xb4);

impl super::GroupGeneratorApp {
    // ── Airfields › Scramble ──────────────────────────────────────────────

    pub(super) fn airfield_scramble_page(&mut self, ctx: &egui::Context) {
        side_panel(ctx, "scramble_left", true, 300.0, |ui| {
            self.scramble_fields_list(ui)
        });
        side_panel(ctx, "scramble_right", false, 330.0, |ui| {
            self.scramble_pool_panel(ui)
        });
        center_panel(ctx, "scramble_center", |ui| self.scramble_center(ui));
    }

    fn selected_scramble_slot(&self) -> Option<usize> {
        let path = self.airfield_path.as_ref()?;
        self.airbases.iter().position(|s| &s.path == path)
    }

    fn scramble_fields_list(&mut self, ui: &mut egui::Ui) {
        shell::section_title(ui, "Scramble airfields", None);
        shell::hint(
            ui,
            "Airbases in the map area. Tick a field to scramble from it, click its name to set it up.",
            false,
        );
        let selected = self.selected_scramble_slot();
        let mut pick = None;
        let mut any = false;
        for nato in [true, false] {
            let rows: Vec<usize> = (0..self.airbases.len())
                .filter(|&i| self.airbase_in_play(&self.airbases[i]))
                .filter(|&i| field_is_nato(&self.airbases[i].root) == nato)
                .collect();
            if rows.is_empty() {
                continue;
            }
            any = true;
            ui.add_space(6.0);
            ui.label(RichText::new(if nato { "NATO" } else { "DPRK" }).strong());
            for i in rows {
                let label = scramble_field_label(&self.airbases[i]);
                let summary = scramble_summary(&self.airbases[i].scramble);
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.airbases[i].scramble.enabled, "")
                        .on_hover_text("Scramble from this airfield");
                    let button = egui::Button::new(&label)
                        .selected(selected == Some(i))
                        .min_size(Vec2::new(ui.available_width(), 28.0));
                    if ui.add(button).clicked() {
                        pick = Some(i);
                    }
                });
                ui.label(RichText::new(summary).color(c::NEUTRAL_700));
            }
        }
        if !any {
            shell::hint(
                ui,
                "No airbase is in the map area. Draw the area on the Map, or add fields on Airbases.",
                false,
            );
        }
        if let Some(i) = pick {
            self.show_airbase(i);
        }
    }

    fn scramble_center(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.selected_scramble_slot() else {
            shell::hint(ui, "Pick an airbase on the left.", false);
            return;
        };
        let takeoff = self.mission_takeoff_heading();
        let name = scramble_field_label(&self.airbases[i]);
        ui.label(RichText::new(&name).font(FontId::new(20.0, theme::heading_family())));
        self.field_conversion_hint(ui, i);
        let enabled = self.airbases[i].scramble.enabled;
        ui.checkbox(
            &mut self.airbases[i].scramble.enabled,
            "Scramble from this airfield",
        );
        let preview =
            crate::scramble::preview(&self.airbases[i].root, &self.airbases[i].scramble, takeoff);
        match &preview {
            Ok(p) => field_diagram(ui, p, enabled),
            Err(err) => shell::warning(ui, &format!("This field cannot scramble: {err}")),
        }
        ui.add_space(8.0);
        let cfg = &mut self.airbases[i].scramble;
        ui.add_enabled_ui(cfg.enabled, |ui| {
            shell::section_title(ui, "Alert and repeats", None);
            let mut km = cfg.alert_km.round() as u32;
            labeled_slider_suffix(
                ui,
                "Alert when an enemy plane is within",
                &mut km,
                5..=30,
                " km",
            );
            cfg.alert_km = f64::from(km);
            ui.checkbox(
                &mut cfg.over_field,
                "An enemy over the field (3 km) also sends the parked aircraft",
            );
            let mut cool = cfg.cooldown_min;
            labeled_slider_suffix(
                ui,
                "Cooldown before the next scramble",
                &mut cool,
                5..=240,
                " min",
            );
            cfg.cooldown_min = cool;
            if cfg.cooldown_min < 30 {
                shell::warning(ui, "Under 30 minutes is meant for testing.");
            }
            let mut waves = cfg.waves as u32;
            labeled_slider_suffix(ui, "Scrambles per mission", &mut waves, 1..=8, "");
            cfg.waves = waves as usize;
            ui.add_space(6.0);
            shell::section_title(ui, "After take-off", None);
            let mut climb = cfg.climb_km.round() as u32;
            labeled_slider_suffix(
                ui,
                "Climb out past the runway end",
                &mut climb,
                2..=20,
                " km",
            );
            cfg.climb_km = f64::from(climb);
            let mut alt = cfg.climb_alt_m;
            labeled_slider_suffix(ui, "Climb-out altitude", &mut alt, 500..=6000, " m");
            cfg.climb_alt_m = alt;
            let mut patrol = cfg.patrol_min;
            labeled_slider_suffix(ui, "Then defend the field for", &mut patrol, 2..=60, " min");
            cfg.patrol_min = patrol;
        });
    }

    fn scramble_pool_panel(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.selected_scramble_slot() else {
            return;
        };
        let nato = field_is_nato(&self.airbases[i].root);
        let mut open_activation = false;
        let cfg = &mut self.airbases[i].scramble;
        ui.add_enabled_ui(cfg.enabled, |ui| {
            shell::section_title(ui, "Aircraft pool", Some(&cfg.types.len().to_string()));
            shell::hint(
                ui,
                "Each scramble rolls one of the ticked types, with equal odds, for each element.",
                false,
            );
            for id in ScrambleConfig::fighter_ids(nato) {
                let pos = cfg.types.iter().position(|t| t.id == *id);
                let mut on = pos.is_some();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut on, airstart::aircraft_label(id)).changed() {
                        if on {
                            cfg.types.push(ScrambleType {
                                id: id.to_string(),
                                skill: crate::aircraft::default_skill(id),
                            });
                        } else if cfg.types.len() > 1
                            && let Some(p) = pos
                        {
                            cfg.types.remove(p);
                        }
                    }
                    if let Some(p) = cfg.types.iter().position(|t| t.id == *id) {
                        egui::ComboBox::from_id_salt(("scramble_skill", *id))
                            .selected_text(builder::skill_name(cfg.types[p].skill))
                            .width(110.0)
                            .show_ui(ui, |ui| {
                                for skill in 0..=4 {
                                    if ui
                                        .selectable_label(
                                            cfg.types[p].skill == skill,
                                            builder::skill_name(skill),
                                        )
                                        .clicked()
                                    {
                                        cfg.types[p].skill = skill;
                                    }
                                }
                            });
                    }
                });
            }
            ui.add_space(8.0);
            shell::section_title(ui, "How many", None);
            shell::hint(
                ui,
                "Each scramble rolls a number in each range. Runway and ramp are the alert; parked go when the field is hit.",
                false,
            );
            let before = cfg.clone();
            range_row(ui, "On the runway (no taxi take-off)", &mut cfg.runway, 2);
            range_row(ui, "On the ramp (taxi out)", &mut cfg.ramp, 4);
            range_row(ui, "Parked (go when the field is hit)", &mut cfg.parked, 4);
            keep_within_max(cfg, &before);
            let (lo, hi) = cfg.normal();
            ui.label(
                RichText::new(format!(
                    "Alert {lo}–{hi} · with parked up to {} of {MAX_SCRAMBLE}",
                    cfg.total_max()
                ))
                .color(c::NEUTRAL_700),
            );
            ui.label(
                RichText::new(format!(
                    "{} aircraft in the file, hidden until rolled",
                    cfg.hidden_aircraft()
                ))
                .color(c::NEUTRAL_700),
            );
            ui.add_space(8.0);
            shell::section_title(ui, "Activation", None);
            shell::hint(
                ui,
                "A scramble takes one of its side's Active at once slots, the same slots Air Tasking sorties use, and hands it back when it is done.",
                false,
            );
            if shell::link(ui, "Activation › Scramble ›").clicked() {
                open_activation = true;
            }
        });
        if open_activation {
            self.go_activation(ActivationView::Scramble);
        }
    }

    // ── Activation › Scramble ─────────────────────────────────────────────

    /// Scramble requests on a side in play (each enabled field asks once for
    /// its alert and once for its parked set).
    pub(super) fn scramble_requests(&self, eastern: bool) -> u32 {
        self.airbases
            .iter()
            .filter(|s| s.scramble.enabled && self.airbase_in_play(s))
            .filter(|s| field_is_nato(&s.root) != eastern)
            .map(|s| {
                let alert = u32::from(s.scramble.normal().1 > 0);
                let parked = u32::from(s.scramble.parked.1 > 0);
                alert + parked
            })
            .sum()
    }

    /// Rows for the slot timeline: one per side with scrambles in play,
    /// naming its fields, and the longest time a scramble holds its slot.
    pub(super) fn scramble_timeline_rows(&self) -> (Vec<super::ScrambleRow>, f64) {
        let mut rows = Vec::new();
        let mut hold: f64 = 0.0;
        for eastern in [false, true] {
            let fields: Vec<&crate::ui::airfield::AirbaseSlot> = self
                .airbases
                .iter()
                .filter(|s| s.scramble.enabled && self.airbase_in_play(s))
                .filter(|s| field_is_nato(&s.root) != eastern)
                .collect();
            if fields.is_empty() {
                continue;
            }
            for f in &fields {
                hold = hold.max(f.scramble.hold_secs());
            }
            let names: Vec<String> = fields
                .iter()
                .map(|f| {
                    f.path
                        .file_stem()
                        .map(|s| s.to_string_lossy().replace("_AF", "").replace('_', " "))
                        .unwrap_or_default()
                })
                .collect();
            let side = if eastern { "DPRK" } else { "NATO" };
            rows.push(super::ScrambleRow {
                label: format!("{side} scramble · {}", names.join(", ")),
                eastern,
            });
        }
        if hold <= 0.0 {
            hold = crate::airtask::SCRAMBLE_HOLD_S;
        }
        (rows, hold)
    }

    fn scramble_slots_in_play(&self) -> Vec<usize> {
        (0..self.airbases.len())
            .filter(|&i| {
                self.airbases[i].scramble.enabled && self.airbase_in_play(&self.airbases[i])
            })
            .collect()
    }

    pub(super) fn scramble_activation_list(&mut self, ui: &mut egui::Ui) {
        let rows = self.scramble_slots_in_play();
        shell::section_title(ui, "Scrambles", Some(&rows.len().to_string()));
        if rows.is_empty() {
            shell::hint(
                ui,
                "No airbase scrambles yet. Turn them on in Airfields › Scramble.",
                false,
            );
        }
        let mut open = None;
        for i in rows {
            let slot = &self.airbases[i];
            let side = if field_is_nato(&slot.root) {
                "NATO"
            } else {
                "DPRK"
            };
            let label = format!("{side} · {}", scramble_field_label(slot));
            if ui
                .add(egui::Button::new(label).min_size(Vec2::new(ui.available_width(), 28.0)))
                .clicked()
            {
                open = Some(i);
            }
            ui.label(RichText::new(scramble_summary(&slot.scramble)).color(c::NEUTRAL_700));
            ui.add_space(4.0);
        }
        ui.add_space(6.0);
        if shell::link(ui, "Airfields › Scramble ›").clicked() {
            open = open.or(self.selected_scramble_slot()).or(Some(usize::MAX));
        }
        if let Some(i) = open {
            if i != usize::MAX {
                self.show_airbase(i);
            }
            self.airfield_view = AirfieldView::Scramble;
            self.set_mode(super::AppMode::Airfield);
        }
    }

    /// The cap the base map will use, in words.
    fn scramble_cap_mode(&self) -> String {
        let sorties = self
            .map_missions
            .iter()
            .any(|m| m.air_task && m.air_enabled);
        let timer = self.air_options.trigger == crate::airtask::AirTrigger::Clock;
        let (n, d) = (
            self.air_options.nato_active.max(1),
            self.air_options.dprk_active.max(1),
        );
        if sorties && timer && self.air_options.launch_while_active {
            format!(
                "Scrambles and Air Tasking sorties share Active at once: {n} NATO and {d} DPRK in the air together. A scramble that finds no slot waits for the next check."
            )
        } else if sorties && timer {
            "Air Tasking launches one at a time (Launch while a sortie is still out is off). A scramble waits while a sortie is out, and holds every launch until it is done.".to_string()
        } else if sorties {
            format!(
                "Air Tasking uses a check zone, so it keeps its own budget. Scrambles share a pool of their own: {n} NATO and {d} DPRK at once."
            )
        } else {
            format!(
                "No Air Tasking sorties. Scrambles share a pool of their own: {n} NATO and {d} DPRK at once."
            )
        }
    }

    pub(super) fn scramble_activation_cap(&mut self, ui: &mut egui::Ui) {
        shell::section_title(ui, "Active at once", None);
        shell::hint(ui, &self.scramble_cap_mode(), false);
        let sorties = |s: &Self, eastern: bool| -> u32 {
            s.map_missions
                .iter()
                .filter(|m| m.air_task && m.air_enabled && m.eastern == eastern)
                .map(|m| m.air_runs.max(1))
                .sum()
        };
        let nato_max = (sorties(self, false) + self.scramble_requests(false)).max(1);
        let dprk_max = (sorties(self, true) + self.scramble_requests(true)).max(1);
        let timer = self.air_options.trigger == crate::airtask::AirTrigger::Clock;
        let any_sorties = self
            .map_missions
            .iter()
            .any(|m| m.air_task && m.air_enabled);
        if timer && any_sorties {
            ui.checkbox(
                &mut self.air_options.launch_while_active,
                "Launch while a sortie is still out",
            )
            .on_hover_text("Shared with Activation › Timer. Off: one launch at a time, sorties and scrambles alike.");
        }
        let counts_apply = !(timer && any_sorties) || self.air_options.launch_while_active;
        ui.add_enabled_ui(counts_apply, |ui| {
            let mut n = self.air_options.nato_active.clamp(1, nato_max);
            labeled_slider_suffix(ui, "NATO in the air together", &mut n, 1..=nato_max, "");
            self.air_options.nato_active = n;
            let mut d = self.air_options.dprk_active.clamp(1, dprk_max);
            labeled_slider_suffix(ui, "DPRK in the air together", &mut d, 1..=dprk_max, "");
            self.air_options.dprk_active = d;
        });
        ui.add_space(6.0);
        shell::hint(
            ui,
            "The same numbers as Activation › Timer. Each field's checks start half a second after the last, so no two share a tick.",
            false,
        );
    }

    pub(super) fn scramble_activation_center(&mut self, ui: &mut egui::Ui) {
        let rows = self.scramble_slots_in_play();
        ui.label(RichText::new("Server load").font(FontId::new(20.0, theme::heading_family())));
        if rows.is_empty() {
            shell::hint(ui, "Nothing scrambles yet.", false);
            return;
        }
        let mut hidden = 0;
        let mut checks = 0.0;
        let mut most = [0usize; 2];
        egui::Grid::new("scramble_load")
            .num_columns(5)
            .spacing([18.0, 6.0])
            .striped(true)
            .show(ui, |ui| {
                for head in ["Airfield", "Alert", "Parked", "In file", "Checks / min"] {
                    ui.label(RichText::new(head).strong());
                }
                ui.end_row();
                for &i in &rows {
                    let slot = &self.airbases[i];
                    let cfg = &slot.scramble;
                    let per_min = 60.0 / 5.0
                        * (f64::from(u8::from(cfg.normal().1 > 0))
                            + f64::from(u8::from(cfg.parked.1 > 0 && cfg.over_field)));
                    hidden += cfg.hidden_aircraft();
                    checks += per_min;
                    let side = usize::from(!field_is_nato(&slot.root));
                    most[side] = most[side].max(cfg.total_max());
                    let (lo, hi) = cfg.normal();
                    ui.label(scramble_field_label(slot));
                    ui.label(format!("{lo}–{hi} at {:.0} km", cfg.alert_km));
                    ui.label(format!("{}–{}", cfg.parked.0, cfg.parked.1));
                    ui.label(cfg.hidden_aircraft().to_string());
                    ui.label(format!("{per_min:.0}"));
                    ui.end_row();
                }
            });
        ui.add_space(10.0);
        ui.label(format!(
            "{hidden} scramble aircraft in the file (hidden until rolled) · {checks:.0} zone checks a minute"
        ));
        let (n, d) = (
            self.air_options.nato_active.max(1) as usize,
            self.air_options.dprk_active.max(1) as usize,
        );
        ui.label(format!(
            "At most {} NATO and {} DPRK scramble aircraft up at once with these slots.",
            n * most[0],
            d * most[1]
        ));
        ui.add_space(6.0);
        shell::hint(
            ui,
            "Hidden aircraft cost the server little until they appear. What loads it is aircraft in the air: keep Active at once low and the cooldown long on a busy server.",
            false,
        );
    }
}

fn scramble_field_label(slot: &super::airfield::AirbaseSlot) -> String {
    let name = slot.info.name.trim();
    if name.is_empty() || name == "Group" || name == "Airfield" {
        slot.path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Airfield")
            .to_string()
    } else {
        name.replace('_', " ")
    }
}

fn scramble_summary(cfg: &ScrambleConfig) -> String {
    if !cfg.enabled {
        return "off".to_string();
    }
    let (lo, hi) = cfg.normal();
    format!(
        "alert {lo}–{hi} · parked {}–{} · {} × {} min",
        cfg.parked.0, cfg.parked.1, cfg.waves, cfg.cooldown_min
    )
}

/// "From N to M" on one row.
fn range_row(ui: &mut egui::Ui, label: &str, range: &mut (usize, usize), cap: usize) {
    ui.label(label);
    ui.horizontal(|ui| {
        let mut lo = range.0 as u32;
        let mut hi = range.1 as u32;
        ui.label("from");
        ui.add(
            egui::DragValue::new(&mut lo)
                .range(0..=cap as u32)
                .speed(0.1),
        );
        ui.label("to");
        ui.add(
            egui::DragValue::new(&mut hi)
                .range(0..=cap as u32)
                .speed(0.1),
        );
        if lo as usize != range.0 {
            range.0 = lo as usize;
            range.1 = range.1.max(range.0);
        } else if hi as usize != range.1 {
            range.1 = hi as usize;
            range.0 = range.0.min(range.1);
        }
    });
}

/// The maximum just raised stays; the others give way to keep the total at
/// most [`MAX_SCRAMBLE`].
fn keep_within_max(cfg: &mut ScrambleConfig, before: &ScrambleConfig) {
    while cfg.total_max() > MAX_SCRAMBLE {
        if cfg.parked.1 > 0 && cfg.parked.1 == before.parked.1 {
            cfg.parked.1 -= 1;
        } else if cfg.ramp.1 > 0 && cfg.ramp.1 == before.ramp.1 {
            cfg.ramp.1 -= 1;
        } else if cfg.runway.1 > 0 && cfg.runway.1 == before.runway.1 {
            cfg.runway.1 -= 1;
        } else {
            cfg.clamp();
            break;
        }
        for r in [&mut cfg.runway, &mut cfg.ramp, &mut cfg.parked] {
            r.0 = r.0.min(r.1);
        }
    }
}

/// Runway, taxiways, player spawn, the scramble spots (set 1 strong, later
/// parked sets faded) and the climb-out direction, north up, with the legend
/// in a row underneath.
fn field_diagram(ui: &mut egui::Ui, p: &ScramblePreview, enabled: bool) {
    let width = ui.available_width().max(200.0);
    let height = (width * 0.5).clamp(220.0, 420.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, c::NEUTRAL_100);
    // Frame the runway end the aircraft use: spawn, spots and 150 m around.
    let mut pts: Vec<(f64, f64)> = vec![p.spawn, (p.runway.0, p.runway.1)];
    pts.extend(p.spots.iter().map(|s| (s.2, s.3)));
    let (mut minx, mut maxx, mut minz, mut maxz) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for (x, z) in &pts {
        minx = minx.min(*x);
        maxx = maxx.max(*x);
        minz = minz.min(*z);
        maxz = maxz.max(*z);
    }
    let pad = 150.0;
    let (minx, maxx, minz, maxz) = (minx - pad, maxx + pad, minz - pad, maxz + pad);
    let scale = ((rect.width() as f64) / (maxz - minz)).min((rect.height() as f64) / (maxx - minx));
    let cx = (minx + maxx) / 2.0;
    let cz = (minz + maxz) / 2.0;
    let to = |x: f64, z: f64| -> Pos2 {
        Pos2::new(
            rect.center().x + ((z - cz) * scale) as f32,
            rect.center().y - ((x - cx) * scale) as f32,
        )
    };
    let taxi = Stroke::new(1.5_f32, c::NEUTRAL_400);
    for (x1, z1, x2, z2) in &p.taxi {
        painter.line_segment([to(*x1, *z1), to(*x2, *z2)], taxi);
    }
    for (x, z) in &p.parking {
        painter.rect_filled(
            egui::Rect::from_center_size(to(*x, *z), Vec2::splat(4.0)),
            0.0,
            c::NEUTRAL_500,
        );
    }
    let (dx, dz, fx, fz) = p.runway;
    painter.line_segment(
        [to(dx, dz), to(fx, fz)],
        Stroke::new(8.0_f32, c::NEUTRAL_400),
    );
    // Climb-out: an arrow beside the runway, pointing the way they go.
    let along = Vec2::new((fz - dz) as f32, -((fx - dx) as f32)).normalized();
    let climb = (to(p.climb.0, p.climb.1) - to(fx, fz)).normalized();
    let inner = rect.shrink(30.0);
    let start = (to(dx, dz) + along * 140.0).clamp(inner.min, inner.max) + Vec2::new(0.0, -26.0);
    painter.arrow(start, climb * 56.0, Stroke::new(2.5_f32, c::ACCENT_700));
    let alpha = if enabled { 255 } else { 110 };
    for (element, set, x, z, heading) in &p.spots {
        let base = match *element {
            "runway" => RUNWAY_COLOR,
            "ramp" => RAMP_COLOR,
            _ => PARKED_COLOR,
        };
        let a = if *set > 1 { alpha / 3 } else { alpha };
        let color = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), a);
        let at = to(*x, *z);
        let rad = heading.to_radians();
        let nose = Vec2::new(rad.sin() as f32, -(rad.cos() as f32)) * 12.0;
        painter.line_segment([at, at + nose], Stroke::new(2.5_f32, color));
        painter.circle_filled(at, 5.0, color);
    }
    let spawn = to(p.spawn.0, p.spawn.1);
    painter.circle_filled(spawn, 7.0, Color32::WHITE);
    painter.circle_stroke(spawn, 7.0, Stroke::new(2.5_f32, c::NEUTRAL_900));
    ui.horizontal_wrapped(|ui| {
        for (kind, text) in [
            (0, "Runway"),
            (1, "Ramp"),
            (2, "Parked (later sets faded)"),
            (3, "Player spawn"),
            (4, "Climb out"),
        ] {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
            let paint = ui.painter();
            match kind {
                0 => {
                    paint.circle_filled(r.center(), 5.0, RUNWAY_COLOR);
                }
                1 => {
                    paint.circle_filled(r.center(), 5.0, RAMP_COLOR);
                }
                2 => {
                    paint.circle_filled(r.center(), 5.0, PARKED_COLOR);
                }
                3 => {
                    paint.circle_filled(r.center(), 5.0, Color32::WHITE);
                    paint.circle_stroke(r.center(), 5.0, Stroke::new(2.0_f32, c::NEUTRAL_900));
                }
                _ => paint.arrow(
                    r.left_center(),
                    Vec2::new(r.width(), 0.0),
                    Stroke::new(2.0_f32, c::ACCENT_700),
                ),
            }
            ui.label(RichText::new(text).color(c::NEUTRAL_800));
            ui.add_space(8.0);
        }
    });
}
