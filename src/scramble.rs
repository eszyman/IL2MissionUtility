//! scramble.rs — airbase scramble flights for multiplayer
//!
//! Writes a `Scramble` group into one airfield group. Three elements, each
//! its own flight with its own Take Off command:
//!
//! * **Runway** (0–2): hidden until the alert, then appear lined up just past
//!   the departure threshold with the engine running and take off without
//!   taxiing (`NoTaxiTakeoff = 1`).
//! * **Ramp** (0–4): hidden until the alert, then appear on the taxiway behind
//!   the hold-short with the engine running, nose toward the runway, and taxi
//!   out. To a player arriving at 10–15 km they look like they were readied.
//! * **Parked** (0–4): appear in parking at mission start (and again after a
//!   cooldown), engine running (the developers never start AI with the engine
//!   off; engine-off AI ignored Take Off), and take off when the field is hit
//!   (any field object with an entity, or a parked scramble aircraft, reports
//!   damage or is killed) or, optionally, when an enemy is over the field.
//!   Each ramp and parked aircraft is its own plane (no formation), gets
//!   the Take Off itself and has its own climb-out chain from its own
//!   OnPlaneTookOff: AI wingmen on the ground keep formation by driving
//!   straight at their slot, out of hangars and across the field. Parked
//!   noses point along the parking node's own taxi link; hangar spots last.
//!   Plain chain, no shared cap: `Scramble field hit` fires every set's
//!   "go"; only the set in parking has its rolled type's "go" armed; it gives
//!   Take Off, switches its set off and starts the cooldown that rolls the
//!   next set into its own spots.
//!
//! **Randomized like Automatic Fighters.** The aircraft pool is a list of
//! types (each with its own skill) and each element has a size range. Every
//! wave (and every parked set) rolls one type and one size per element with
//! the fighter pack's equal-odds timer waterfall. One max-size flight per type
//! is written for each wave; the roll activates the first N of that flight.
//!
//! **Alert:** a check zone polled every 5 s for any enemy-coalition plane
//! within `alert_km`. Zone → `Scramble alert request` → `Scramble alert
//! launch` (stops the poll, fires the open wave gate). A gate closes itself,
//! starts its release timer (defend time + 5 min) and its cooldown, which
//! opens the next gate and restarts the poll. [`link_activation`] puts the
//! alert requests behind Air Tasking's per-side "Active at once" credits (or
//! a scramble-only pool with the same numbers) and the release timers return
//! the credit.
//!
//! **After take-off:** Goto a climb-out waypoint (`climb_km` past the far end
//! of the runway, `climb_alt_m` up), then Attack Air over the field (alert +
//! 3 km) for `patrol_min`, Force Complete, Land; deleted after landing/death.
//!
//! Activate / Deactivate reach MCUs through `Targets` and entities through
//! `Objects`, as the developers' missions do.
//!
//! ## Public API
//! * `MAX_SCRAMBLE`, `struct ScrambleType`, `struct ScrambleConfig`
//!   (+ `new`, `fighter_ids`, `normal`, `total_max`, `hidden_aircraft`, `clamp`)
//! * `fn add_scramble` — strip any old scramble and write a new one
//! * `fn strip_scramble`, `fn read_scramble`, `fn request_counts`
//! * `fn link_activation` — base map: requests through the shared cap
//! * `struct ScramblePreview` / `fn preview` — field diagram for the UI
//!
//! ## Used by
//! * ui/map.rs — base map airfields (`airfields_for_export`), cap link
//! * ui/airfield.rs — Airfields › Scramble page, airfield export, load
//! * ui.rs — Activation › Scramble

use std::collections::HashSet;

use crate::aircraft::{
    aircraft_by_id, callsign_for, country_is_nato, default_skill, encode_tcode, encode_tcode_color,
    flight_color, flight_number, plane_coalitions_for_country,
};
use crate::ast::Il2Entity;
use crate::harvest::{TaxiLayout, taxi_layout};

/// Most aircraft one scramble puts up (alert wave + parked set).
pub const MAX_SCRAMBLE: usize = 6;
pub const GROUP_NAME: &str = "Scramble";
pub const ALERT_REQUEST: &str = "Scramble alert request";
pub const ALERT_LAUNCH: &str = "Scramble alert launch";
pub const FIELD_HIT: &str = "Scramble field hit";
pub const ALERT_RELEASE: &str = "Scramble alert release";

const POLL_S: f64 = 5.0;
/// Gap between the roll's timers. The fighter pack uses 0.5 s; a scramble
/// has fewer choices and should not wait long.
const ROLL_STEP_S: f64 = 0.25;
const OVER_FIELD_M: f64 = 3000.0;
/// Attack Air area = alert radius + this.
const DEFEND_MARGIN_M: f64 = 3000.0;
/// A release returns the shared credit this long after the defend time.
const RELEASE_SLACK_S: f64 = 300.0;
const RUNWAY_IN_M: f64 = 80.0;
const RUNWAY_PAIR_BACK_M: f64 = 25.0;
const RUNWAY_PAIR_SIDE_M: f64 = 12.0;
const RAMP_GAP_M: f64 = 35.0;
const RAMP_CLEAR_OF_SPAWN_M: f64 = 50.0;
const RAMP_REACH_M: f64 = 700.0;
/// A ramp spot may sit this much nearer the centerline than the spawn.
const RAMP_LINE_SLACK_M: f64 = 5.0;
/// A parking node with a non-revetment object this close is skipped.
const PARKING_CLEAR_M: f64 = 6.0;
/// Two parked aircraft never closer than this.
const PARKING_GAP_M: f64 = 15.0;
/// A parking node this close to a hangar's centre counts as a hangar spot.
const HANGAR_REACH_M: f64 = 30.0;

const ALERT_ZONE: &str = "Scramble alert zone";
const STATIC_HOOKS: &str = "Scramble damage hooks";
/// Static objects that report a hit when they get an entity.
const STATIC_HOOK_KINDS: &[&str] = &[
    "static_car",
    "static_plane",
    "hangar",
    "fuel",
    "munition",
    "bombrack",
    "ammo",
    "apu",
    "generator",
    "cistern",
    "crane",
    "warehouse",
    "radar",
];
const STATIC_HOOK_REACH_M: f64 = 2500.0;
const MAX_STATIC_HOOKS: usize = 60;
const OVER_FIELD_ZONE: &str = "Scramble over field";
const SETTINGS_TAG: &str = "Scramble v2";

/// One aircraft type in the scramble pool.
#[derive(Clone, Debug, PartialEq)]
pub struct ScrambleType {
    /// `aircraft::AIRCRAFT_TYPES` id.
    pub id: String,
    /// AILevel 0–4.
    pub skill: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScrambleConfig {
    pub enabled: bool,
    /// Rolled with equal odds each wave.
    pub types: Vec<ScrambleType>,
    /// (min, max) aircraft on the runway; rolled each wave.
    pub runway: (usize, usize),
    pub ramp: (usize, usize),
    pub parked: (usize, usize),
    pub alert_km: f64,
    /// An enemy within 3 km of the field also sends the parked set.
    pub over_field: bool,
    pub cooldown_min: u32,
    /// Copies of each element: scrambles per mission.
    pub waves: usize,
    pub patrol_min: u32,
    /// Climb-out waypoint past the far end of the runway.
    pub climb_km: f64,
    pub climb_alt_m: u32,
}

impl ScrambleConfig {
    /// How long a scramble keeps its launch slot before it hands it back.
    pub fn hold_secs(&self) -> f64 {
        f64::from(self.patrol_min.clamp(2, 60)) * 60.0 + RELEASE_SLACK_S
    }

    pub fn new(nato: bool) -> Self {
        let types = if nato {
            [("f86a5", 3), ("f80c10", 2)]
        } else {
            [("mig15bis", 3), ("la11", 2)]
        };
        Self {
            enabled: false,
            types: types
                .iter()
                .map(|(id, skill)| ScrambleType {
                    id: id.to_string(),
                    skill: *skill,
                })
                .collect(),
            runway: (0, 1),
            ramp: (1, 2),
            parked: (2, 3),
            alert_km: 12.0,
            over_field: true,
            cooldown_min: 30,
            waves: 3,
            patrol_min: 10,
            climb_km: 6.0,
            climb_alt_m: 2000,
        }
    }

    /// Fighters a field of that side can scramble.
    pub fn fighter_ids(nato: bool) -> &'static [&'static str] {
        if nato {
            &["f86a5", "f84e", "f80c10", "f51d"]
        } else {
            &["mig15bis", "la11", "yak9p"]
        }
    }

    /// The alert wave (runway + ramp) as (fewest, most).
    pub fn normal(&self) -> (usize, usize) {
        (self.runway.0 + self.ramp.0, self.runway.1 + self.ramp.1)
    }

    /// The most one scramble can put up with the parked set.
    pub fn total_max(&self) -> usize {
        self.runway.1 + self.ramp.1 + self.parked.1
    }

    /// Aircraft written into the file (hidden until rolled).
    pub fn hidden_aircraft(&self) -> usize {
        self.waves * self.types.len() * self.total_max()
    }

    /// Keep everything in range: maxima within the element caps and the
    /// total within [`MAX_SCRAMBLE`] (parked, then ramp, then runway give
    /// way), each minimum at most its maximum, and an alert wave of at least
    /// one aircraft when it has any.
    pub fn clamp(&mut self) {
        let mut seen = HashSet::new();
        self.types
            .retain(|t| aircraft_by_id(&t.id).is_some() && seen.insert(t.id.clone()));
        for t in &mut self.types {
            t.skill = t.skill.clamp(0, 4);
        }
        self.runway.1 = self.runway.1.min(2);
        self.ramp.1 = self.ramp.1.min(4);
        self.parked.1 = self.parked.1.min(4);
        while self.total_max() > MAX_SCRAMBLE {
            if self.parked.1 > 0 {
                self.parked.1 -= 1;
            } else if self.ramp.1 > 0 {
                self.ramp.1 -= 1;
            } else {
                self.runway.1 -= 1;
            }
        }
        for r in [&mut self.runway, &mut self.ramp, &mut self.parked] {
            r.0 = r.0.min(r.1);
        }
        if self.normal().0 == 0 && self.normal().1 > 0 {
            if self.ramp.1 > 0 {
                self.ramp.0 = 1;
            } else {
                self.runway.0 = 1;
            }
        }
        self.alert_km = self.alert_km.clamp(5.0, 30.0);
        self.cooldown_min = self.cooldown_min.clamp(5, 240);
        self.waves = self.waves.clamp(1, 8);
        self.patrol_min = self.patrol_min.clamp(2, 60);
        self.climb_km = self.climb_km.clamp(2.0, 20.0);
        self.climb_alt_m = self.climb_alt_m.clamp(500, 6000);
    }

    /// Settings written on the `Scramble` group's Desc, read back exactly.
    fn desc(&self) -> String {
        let types: Vec<String> = self
            .types
            .iter()
            .map(|t| format!("{}:{}", t.id, t.skill))
            .collect();
        format!(
            "\"{SETTINGS_TAG} types={} runway={}-{} ramp={}-{} parked={}-{} alert={} over={} cool={} waves={} defend={} climb={} climbalt={}\"",
            types.join(","),
            self.runway.0,
            self.runway.1,
            self.ramp.0,
            self.ramp.1,
            self.parked.0,
            self.parked.1,
            self.alert_km,
            u8::from(self.over_field),
            self.cooldown_min,
            self.waves,
            self.patrol_min,
            self.climb_km,
            self.climb_alt_m,
        )
    }

    fn from_desc(desc: &str) -> Option<Self> {
        let body = desc.trim_matches('"').strip_prefix(SETTINGS_TAG)?;
        let mut cfg = Self::new(true);
        cfg.enabled = true;
        let range = |v: &str| {
            let (a, b) = v.split_once('-')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        };
        for pair in body.split_whitespace() {
            let Some((key, value)) = pair.split_once('=') else {
                continue;
            };
            match key {
                "types" => {
                    cfg.types = value
                        .split(',')
                        .filter_map(|t| {
                            let (id, skill) = t.split_once(':')?;
                            Some(ScrambleType {
                                id: id.to_string(),
                                skill: skill.parse().ok()?,
                            })
                        })
                        .collect();
                }
                "runway" => cfg.runway = range(value)?,
                "ramp" => cfg.ramp = range(value)?,
                "parked" => cfg.parked = range(value)?,
                "alert" => cfg.alert_km = value.parse().ok()?,
                "over" => cfg.over_field = value != "0",
                "cool" => cfg.cooldown_min = value.parse().ok()?,
                "waves" => cfg.waves = value.parse().ok()?,
                "defend" => cfg.patrol_min = value.parse().ok()?,
                "climb" => cfg.climb_km = value.parse().ok()?,
                "climbalt" => cfg.climb_alt_m = value.parse().ok()?,
                _ => {}
            }
        }
        Some(cfg)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    x: f64,
    z: f64,
    heading: f64,
}

/// What `add_scramble` placed, for the status line and tests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScrambleReport {
    /// Aircraft written (hidden until rolled).
    pub aircraft: usize,
    /// Ramp aircraft that had to go into parking (taxiway too short).
    pub ramp_in_parking: usize,
    /// Aircraft left out because the field has no room for them.
    pub short: usize,
    pub damage_sources: usize,
}

/// Remove an earlier scramble group and every link into it.
pub fn strip_scramble(root: &mut Il2Entity) -> bool {
    let mut deleted = HashSet::new();
    remove_named_groups(root, GROUP_NAME, &mut deleted);
    if deleted.is_empty() {
        return false;
    }
    crate::airfield::scrub_deleted(root, &deleted);
    // Blocks the scramble gave an entity go back to having none.
    root.for_each_mut(&mut |e| {
        if matches!(e.block_type.as_str(), "Block" | "Vehicle")
            && e.property("LinkTrId")
                .and_then(|v| v.parse::<i32>().ok())
                .is_some_and(|id| deleted.contains(&id))
        {
            e.set_property("LinkTrId", "0");
        }
    });
    // Field entities kept an empty OnEvents block after their damage links went.
    root.for_each_mut(&mut |e| {
        e.children
            .retain(|c| !(c.block_type == "OnEvents" && c.children.is_empty()));
    });
    true
}

fn remove_named_groups(e: &mut Il2Entity, name: &str, deleted: &mut HashSet<i32>) {
    let mut keep = Vec::with_capacity(e.children.len());
    for mut child in std::mem::take(&mut e.children) {
        if child.block_type == "Group" && child.name() == Some(name) {
            child.for_each(&mut |d| {
                if let Some(id) = d.index {
                    deleted.insert(id);
                }
            });
            continue;
        }
        remove_named_groups(&mut child, name, deleted);
        keep.push(child);
    }
    e.children = keep;
}

fn scramble_groups(root: &Il2Entity) -> Vec<&Il2Entity> {
    let mut out = Vec::new();
    fn walk<'a>(e: &'a Il2Entity, out: &mut Vec<&'a Il2Entity>) {
        for c in &e.children {
            if c.block_type == "Group" && c.name() == Some(GROUP_NAME) {
                out.push(c);
            } else {
                walk(c, out);
            }
        }
    }
    walk(root, &mut out);
    out
}

/// Read the scramble a written airfield group carries (None when it has none).
pub fn read_scramble(root: &Il2Entity) -> Option<ScrambleConfig> {
    let group = scramble_groups(root).into_iter().next()?;
    if let Some(cfg) = group.property("Desc").and_then(ScrambleConfig::from_desc) {
        return Some(cfg);
    }
    // A first-version scramble (no settings string): its aircraft type only.
    let mut script = None;
    group.for_each(&mut |e| {
        if script.is_none() && e.block_type == "Plane" {
            script = e
                .property("Script")
                .map(|s| s.trim_matches('"').to_ascii_lowercase());
        }
    });
    let ac = crate::aircraft::AIRCRAFT_TYPES
        .iter()
        .find(|a| Some(a.script.to_ascii_lowercase()) == script)?;
    let nato = ScrambleConfig::fighter_ids(true).contains(&ac.id);
    let mut cfg = ScrambleConfig::new(nato);
    cfg.enabled = true;
    cfg.types = vec![ScrambleType {
        id: ac.id.to_string(),
        skill: default_skill(ac.id),
    }];
    Some(cfg)
}

fn group_is_nato(group: &Il2Entity) -> Option<bool> {
    let mut country = None;
    group.for_each(&mut |e| {
        if country.is_none() && e.block_type == "Plane" {
            country = e.property("Country").and_then(|v| v.parse::<i32>().ok());
        }
    });
    country.and_then(country_is_nato)
}

/// Alert requests per side in `root`: the extra plans the shared cap must
/// take. (Parked aircraft answer a hit on their own field without a slot.)
pub fn request_counts(root: &Il2Entity) -> (usize, usize) {
    let mut nato = 0;
    let mut dprk = 0;
    for g in scramble_groups(root) {
        let n = [ALERT_REQUEST]
            .iter()
            .filter(|name| g.find_by_name(name).is_some())
            .count();
        match group_is_nato(g) {
            Some(true) => nato += n,
            Some(false) => dprk += n,
            None => {}
        }
    }
    (nato, dprk)
}

/// Strip any old scramble from `root` (one airfield group) and write `cfg`.
/// `start_delay_s` staggers fields so their checks do not share a tick.
pub fn add_scramble(
    root: &mut Il2Entity,
    cfg: &ScrambleConfig,
    takeoff_heading: Option<f64>,
    start_delay_s: f64,
) -> Result<ScrambleReport, String> {
    strip_scramble(root);
    let mut cfg = cfg.clone();
    cfg.clamp();
    if cfg.types.is_empty() {
        return Err("Pick at least one scramble aircraft.".into());
    }
    if cfg.total_max() == 0 {
        return Err("Scramble has no aircraft.".into());
    }
    let types: Vec<(&'static crate::aircraft::AircraftType, i32)> = cfg
        .types
        .iter()
        .filter_map(|t| aircraft_by_id(&t.id).map(|ac| (ac, t.skill)))
        .collect();
    let layout = taxi_layout(root, takeoff_heading)?;
    let country = layout
        .country
        .ok_or("The airfield has no Country, so the scramble side is unknown.")?;
    let enemy = plane_coalitions_for_country(country);
    let blocked = parking_blockers(root);

    let runway_spots = runway_spots(&layout, cfg.runway.1);
    let mut ramp_spots = ramp_spots(&layout, cfg.ramp.1);
    let mut parking = parking_spots(&layout, &blocked, &hangar_points(root));
    let mut report = ScrambleReport::default();
    // Not enough taxiway: the rest of the ramp element waits in the
    // parking spots nearest the runway (taken out of the parked pool).
    while ramp_spots.len() < cfg.ramp.1 && !parking.is_empty() {
        ramp_spots.push(parking.remove(0));
        report.ramp_in_parking += 1;
    }
    // Small fields: fewer aircraft rather than none.
    report.short = cfg.ramp.1 - ramp_spots.len() + cfg.parked.1.saturating_sub(parking.len());
    cfg.ramp.1 = ramp_spots.len();
    cfg.ramp.0 = cfg.ramp.0.min(cfg.ramp.1);
    cfg.parked.1 = cfg.parked.1.min(parking.len());
    cfg.parked.0 = cfg.parked.0.min(cfg.parked.1);
    if cfg.total_max() == 0 {
        return Err("The airfield has no room for scramble aircraft.".into());
    }
    let climb = climb_point(&layout, cfg.climb_km);

    let mut b = Builder {
        next_id: root.max_index() + 1,
        origin: (layout.field.0 + 250.0, layout.field.2 + 250.0),
        field: layout.field,
        cell: 0,
    };
    let mut scramble = b.group(GROUP_NAME);
    scramble.set_property("Desc", cfg.desc());
    let mut logic = b.group("Scramble logic");

    let mut begin = b.mcu("MCU_TR_MissionBegin", "Scramble start");
    let mut arm = b.timer("Scramble arm", 5.0 + start_delay_s);
    let mut closed_at_start = b.mcu("MCU_Deactivate", "Scramble closed at start");
    let mut closed = Vec::new();
    let mut arm_targets = vec![idx(&closed_at_start)];
    let release_s = f64::from(cfg.patrol_min) * 60.0 + RELEASE_SLACK_S;
    let cooldown_s = f64::from(cfg.cooldown_min) * 60.0;

    let has_parked = cfg.parked.1 > 0;

    // ── alert: runway + ramp ──────────────────────────────────────────────
    if cfg.normal().1 > 0 {
        let mut poll_a = b.timer("Scramble alert poll", POLL_S);
        let mut poll_b = b.timer("Scramble alert poll loop", 0.1);
        let mut zone = b.mcu("MCU_CheckZone", ALERT_ZONE);
        zone.set_property("Zone", format!("{:.0}", cfg.alert_km * 1000.0));
        zone.set_property("Cylinder", "1");
        zone.set_property("Closer", "1");
        zone.set_property("PlaneCoalitions", enemy);
        place_at(&mut zone, layout.field.0, layout.field.2);
        let mut request = b.timer(ALERT_REQUEST, 0.0);
        let mut launch = b.timer(ALERT_LAUNCH, 0.0);
        let mut stop_poll = b.mcu("MCU_Deactivate", "Scramble alert poll off");
        let mut start_poll = b.mcu("MCU_Activate", "Scramble alert poll on");
        let mut restart = b.timer("Scramble alert poll restart", 0.5);
        poll_a.set_targets(vec![idx(&poll_b), idx(&zone)]);
        poll_b.set_targets(vec![idx(&poll_a)]);
        zone.set_targets(vec![idx(&request)]);
        request.set_targets(vec![idx(&launch)]);
        stop_poll.set_targets(vec![idx(&poll_a), idx(&poll_b)]);
        start_poll.set_targets(vec![idx(&poll_a), idx(&poll_b)]);
        restart.set_targets(vec![idx(&poll_a)]);
        arm_targets.push(idx(&poll_a));

        let mut gates: Vec<Il2Entity> = (1..=cfg.waves)
            .map(|w| b.timer(&format!("Scramble alert wave {w}"), 0.1))
            .collect();
        let gate_ids: Vec<i32> = gates.iter().map(idx).collect();
        let mut wave_logic = Vec::new();
        for wave in 1..=cfg.waves {
            let mut close = b.mcu(
                "MCU_Deactivate",
                &format!("Scramble alert wave {wave} done"),
            );
            close.set_targets(vec![gate_ids[wave - 1]]);
            let mut release = b.timer(&format!("{ALERT_RELEASE} {wave}"), release_s);
            release.set_targets(Vec::new());
            let mut gate_targets = vec![idx(&close), idx(&release)];
            for (element, spots, range, no_taxi) in [
                ("runway", &runway_spots, cfg.runway, true),
                ("ramp", &ramp_spots, cfg.ramp, false),
            ] {
                if range.1 == 0 || spots.is_empty() {
                    continue;
                }
                let spots = &spots[..range.1.min(spots.len())];
                let mut options: Vec<Vec<i32>> = Vec::new();
                if range.0 == 0 {
                    options.push(Vec::new());
                }
                let mut per_type = Vec::new();
                for (ac, skill) in &types {
                    let mut flight = b.flight(
                        &format!("Scramble {element} {wave} {}", ac.label),
                        ac,
                        *skill,
                        country,
                        spots,
                        wave,
                        1,
                        no_taxi,
                    );
                    let mut go =
                        b.timer(&format!("Scramble {element} {wave} {} go", ac.label), 1.0);
                    let mut takeoff = b.mcu(
                        "MCU_CMD_TakeOff",
                        &format!("Scramble {element} {wave} {} take off", ac.label),
                    );
                    takeoff.set_objects(Builder::takeoff_objects(&flight));
                    takeoff.set_property("NoTaxiTakeoff", if no_taxi { "1" } else { "0" });
                    go.set_targets(vec![idx(&takeoff)]);
                    let tag = format!("{element} {wave} {}", ac.label);
                    let after = b.after_takeoff(&tag, &mut flight, &cfg, climb);
                    report.aircraft += flight.entities.len();
                    per_type.push((flight.entities.clone(), idx(&go)));
                    wave_logic.extend([go, takeoff]);
                    wave_logic.extend(after);
                    scramble.children.push(flight.group);
                }
                for size in range.0.max(1)..=range.1 {
                    for (entities, go) in &per_type {
                        let mut show = b.mcu(
                            "MCU_Activate",
                            &format!("Scramble {element} {wave} appear x{size}"),
                        );
                        show.set_objects(entities[..size].to_vec());
                        options.push(vec![idx(&show), *go]);
                        wave_logic.push(show);
                    }
                }
                let (input, roll) = b.roll(&format!("Scramble {element} {wave}"), options);
                gate_targets.push(input);
                wave_logic.extend(roll);
            }
            if wave < cfg.waves {
                let mut cool = b.timer(&format!("Scramble alert cooldown {wave}"), cooldown_s);
                let mut open_next = b.mcu(
                    "MCU_Activate",
                    &format!("Scramble alert wave {} open", wave + 1),
                );
                open_next.set_targets(vec![gate_ids[wave]]);
                cool.set_targets(vec![idx(&open_next), idx(&start_poll), idx(&restart)]);
                gate_targets.push(idx(&cool));
                wave_logic.extend([cool, open_next]);
            }
            gates[wave - 1].set_targets(gate_targets);
            wave_logic.extend([close, release]);
        }
        closed.extend(gate_ids.iter().skip(1).copied());
        let mut launch_targets = vec![idx(&stop_poll)];
        launch_targets.extend(gate_ids.iter().copied());
        launch.set_targets(launch_targets);
        logic.children.extend([
            poll_a, poll_b, zone, request, launch, stop_poll, start_poll, restart,
        ]);
        logic.children.extend(gates);
        logic.children.extend(wave_logic);
    }

    // ── parked: rolled into parking, go when the field is hit ─────────────
    // Kept as plain as the developers' scrambles: the field hit fires every
    // set's "go"; only the set in parking has its rolled type's "go" armed,
    // and that one gives Take Off. No shared cap, no gates.
    if has_parked {
        let mut hit = b.timer(FIELD_HIT, 0.1);
        let hit_id = idx(&hit);
        let mut set_logic = Vec::new();
        let mut roll_inputs = Vec::new();
        // Per set: (go timer, its Take Off id) for each type.
        let mut sets: Vec<Vec<(Il2Entity, i32)>> = Vec::new();
        for set in 1..=cfg.waves {
            let start = ((set - 1) * cfg.parked.1) % parking.len();
            let spots: Vec<Spot> = (0..cfg.parked.1)
                .map(|i| parking[(start + i) % parking.len()])
                .collect();
            let mut options: Vec<Vec<i32>> = Vec::new();
            if cfg.parked.0 == 0 {
                options.push(Vec::new());
            }
            let mut per_type = Vec::new();
            let mut set_gos = Vec::new();
            for (ac, skill) in &types {
                // Engine running, as the developers start every AI on the
                // ground: engine-off AI did not answer Take Off in game.
                let mut flight = b.flight(
                    &format!("Scramble parked {set} {}", ac.label),
                    ac,
                    *skill,
                    country,
                    &spots,
                    set,
                    1,
                    false,
                );
                // A strafed parked aircraft sends its own set.
                for e in flight.group.children.iter_mut() {
                    if e.block_type == "MCU_TR_Entity" {
                        attach_event(e, 12, hit_id);
                        attach_event(e, 13, hit_id);
                    }
                }
                let go = b.timer(&format!("Scramble parked {set} {} go", ac.label), 0.5);
                let mut takeoff = b.mcu(
                    "MCU_CMD_TakeOff",
                    &format!("Scramble parked {set} {} take off", ac.label),
                );
                takeoff.set_objects(Builder::takeoff_objects(&flight));
                takeoff.set_property("NoTaxiTakeoff", "0");
                let mut arm_go = b.mcu(
                    "MCU_Activate",
                    &format!("Scramble parked {set} {} ready", ac.label),
                );
                arm_go.set_targets(vec![idx(&go)]);
                let tag = format!("parked {set} {}", ac.label);
                let after = b.after_takeoff(&tag, &mut flight, &cfg, climb);
                report.aircraft += flight.entities.len();
                closed.push(idx(&go));
                per_type.push((flight.entities.clone(), idx(&arm_go)));
                set_gos.push((go, idx(&takeoff)));
                set_logic.extend([takeoff, arm_go]);
                set_logic.extend(after);
                scramble.children.push(flight.group);
            }
            for size in cfg.parked.0.max(1)..=cfg.parked.1 {
                for (entities, arm_go) in &per_type {
                    let mut show = b.mcu(
                        "MCU_Activate",
                        &format!("Scramble parked {set} appear x{size}"),
                    );
                    show.set_objects(entities[..size].to_vec());
                    options.push(vec![idx(&show), *arm_go]);
                    set_logic.push(show);
                }
            }
            let (input, roll) = b.roll(&format!("Scramble parked {set}"), options);
            roll_inputs.push(input);
            sets.push(set_gos);
            set_logic.extend(roll);
        }
        let mut all_gos = Vec::new();
        for (k, set_gos) in sets.into_iter().enumerate() {
            let set = k + 1;
            // Gone: this set's "go" switches off so later hits pass it by.
            let mut gone = b.mcu("MCU_Deactivate", &format!("Scramble parked {set} gone"));
            gone.set_targets(set_gos.iter().map(|(go, _)| idx(go)).collect());
            let mut after_go = vec![idx(&gone)];
            if set < cfg.waves {
                // Cooldown over: the next set is rolled into its own spots.
                let mut cool = b.timer(&format!("Scramble parked cooldown {set}"), cooldown_s);
                cool.set_targets(vec![roll_inputs[set]]);
                after_go.push(idx(&cool));
                set_logic.push(cool);
            }
            for (mut go, takeoff) in set_gos {
                let mut targets = vec![takeoff];
                targets.extend(after_go.iter().copied());
                go.set_targets(targets);
                all_gos.push(idx(&go));
                set_logic.push(go);
            }
            set_logic.push(gone);
        }
        hit.set_targets(all_gos);
        report.damage_sources = link_field_damage(root, hit_id, &layout);
        // Static trucks, aircraft, hangars and stores carry no entity, so a
        // strafing run on them reported nothing: give the ones that matter
        // an entity of their own.
        let hooks = hook_static_blocks(root, hit_id, &layout, &mut b);
        report.damage_sources += hooks.children.len();
        if !hooks.children.is_empty() {
            scramble.children.push(hooks);
        }
        // The first set appears just after the start switches are set.
        let mut first = b.timer("Scramble parked first set", 0.5);
        first.set_targets(vec![roll_inputs[0]]);
        arm_targets.push(idx(&first));
        if cfg.over_field {
            let mut pa = b.timer("Scramble over field poll", POLL_S);
            let mut pb = b.timer("Scramble over field poll loop", 0.1);
            let mut zone = b.mcu("MCU_CheckZone", OVER_FIELD_ZONE);
            zone.set_property("Zone", format!("{OVER_FIELD_M:.0}"));
            zone.set_property("Cylinder", "1");
            zone.set_property("Closer", "1");
            zone.set_property("PlaneCoalitions", enemy);
            place_at(&mut zone, layout.field.0, layout.field.2);
            pa.set_targets(vec![idx(&pb), idx(&zone)]);
            pb.set_targets(vec![idx(&pa)]);
            zone.set_targets(vec![hit_id]);
            arm_targets.push(idx(&pa));
            logic.children.extend([pa, pb, zone]);
        }
        logic.children.extend([hit, first]);
        logic.children.extend(set_logic);
    }

    begin.set_targets(vec![idx(&arm)]);
    arm.set_targets(arm_targets);
    closed_at_start.set_targets(closed);
    logic.children.insert(0, closed_at_start);
    logic.children.insert(0, arm);
    logic.children.insert(0, begin);
    scramble.children.insert(0, logic);
    root.children.push(scramble);
    Ok(report)
}

/// Base map: every scramble request goes through the shared "Active at once"
/// credits. Air Tasking (on a timer) already holds a proxy plan for each
/// request (`airtask::link_air_task_with`); without one, a scramble-only pool
/// with the same per-side numbers is added. The release timers hand the
/// credit back. Returns notes for the status line.
pub fn link_activation(root: &mut Il2Entity, options: &crate::airtask::AirOptions) -> Vec<String> {
    struct Field {
        nato: bool,
        request: i32,
        launch: i32,
        releases: Vec<i32>,
    }
    let mut fields = Vec::new();
    for g in scramble_groups(root) {
        let Some(nato) = group_is_nato(g) else {
            continue;
        };
        for (req, lau, rel) in [(ALERT_REQUEST, ALERT_LAUNCH, ALERT_RELEASE)] {
            let (Some(request), Some(launch)) = (
                g.find_by_name(req).and_then(|e| e.index),
                g.find_by_name(lau).and_then(|e| e.index),
            ) else {
                continue;
            };
            let mut releases = Vec::new();
            g.for_each(&mut |e| {
                if let Some(name) = e.name()
                    && (name == rel || name.strip_prefix(rel).is_some_and(|r| r.starts_with(' ')))
                    && let Some(id) = e.index
                {
                    releases.push(id);
                }
            });
            fields.push(Field {
                nato,
                request,
                launch,
                releases,
            });
        }
    }
    if fields.is_empty() {
        return Vec::new();
    }
    let mut notes = Vec::new();
    let nato_n = fields.iter().filter(|f| f.nato).count();
    let dprk_n = fields.len() - nato_n;
    if crate::airtask::scramble_proxies(root, true).len() < nato_n
        || crate::airtask::scramble_proxies(root, false).len() < dprk_n
    {
        let mut next = root.max_index() + 1;
        let anchor = root
            .find_by_name(ALERT_ZONE)
            .or_else(|| root.find_by_name(OVER_FIELD_ZONE))
            .and_then(|e| e.pos_xz())
            .unwrap_or((0.0, 0.0));
        root.children.push(crate::airtask::scramble_activation(
            options, nato_n, dprk_n, anchor, &mut next,
        ));
        notes.push(format!(
            "Scrambles share an Active at once pool of {} NATO and {} DPRK.",
            options.nato_active.max(1),
            options.dprk_active.max(1)
        ));
    } else {
        notes.push("Scrambles share Air Tasking's Active at once.".to_string());
    }
    for nato in [true, false] {
        let proxies = crate::airtask::scramble_proxies(root, nato);
        let side: Vec<&Field> = fields.iter().filter(|f| f.nato == nato).collect();
        for (field, proxy) in side.iter().zip(proxies.iter()) {
            let (req, gate, start, launch) =
                (field.request, proxy.entry, proxy.start, field.launch);
            root.for_each_mut(&mut |e| {
                if e.index == Some(req) {
                    e.set_targets(vec![gate]);
                } else if e.index == Some(start) {
                    e.append_target(launch);
                }
            });
            let give_back = proxy.release.clone();
            let releases = field.releases.clone();
            root.for_each_mut(&mut |e| {
                if e.index.is_some_and(|id| releases.contains(&id)) {
                    for id in &give_back {
                        e.append_target(*id);
                    }
                }
            });
        }
    }
    // Air Tasking keeps scrambles away from its marks for as long as the
    // longest scramble holds its slot.
    let release_ids: Vec<i32> = fields
        .iter()
        .flat_map(|f| f.releases.iter().copied())
        .collect();
    let mut hold_s: f64 = 0.0;
    root.for_each(&mut |e| {
        if e.index.is_some_and(|id| release_ids.contains(&id))
            && let Some(t) = e.property("Time").and_then(|t| t.parse::<f64>().ok())
        {
            hold_s = hold_s.max(t);
        }
    });
    if hold_s > 0.0 {
        crate::airtask::retime_scramble_quiet(root, hold_s);
    }
    notes
}

/// What the Scramble page draws for one field.
#[derive(Clone, Debug, Default)]
pub struct ScramblePreview {
    /// Taxiway segments (x1, z1, x2, z2).
    pub taxi: Vec<(f64, f64, f64, f64)>,
    /// Departure threshold → far threshold.
    pub runway: (f64, f64, f64, f64),
    /// Player field spawn (hold-short).
    pub spawn: (f64, f64),
    /// (element, set, x, z, heading): "runway", "ramp", "parked".
    pub spots: Vec<(&'static str, usize, f64, f64, f64)>,
    pub parking: Vec<(f64, f64)>,
    pub climb: (f64, f64),
}

/// Where `cfg` would put its aircraft on this field.
pub fn preview(
    root: &Il2Entity,
    cfg: &ScrambleConfig,
    takeoff_heading: Option<f64>,
) -> Result<ScramblePreview, String> {
    let mut cfg = cfg.clone();
    cfg.clamp();
    let layout = taxi_layout(root, takeoff_heading)?;
    let blocked = parking_blockers(root);
    let mut out = ScramblePreview::default();
    // Each link is written on one of its two nodes only: draw every one,
    // once.
    let mut seen = HashSet::new();
    for (i, n) in layout.nodes.iter().enumerate() {
        for &j in &n.links {
            if let Some(m) = layout.nodes.get(j)
                && j != i
                && seen.insert((i.min(j), i.max(j)))
            {
                out.taxi.push((n.x, n.z, m.x, m.z));
            }
        }
        if n.kind == 2 {
            out.parking.push((n.x, n.z));
        }
    }
    let d = &layout.nodes[layout.depart];
    let f = &layout.nodes[layout.far];
    out.runway = (d.x, d.z, f.x, f.z);
    let hs = &layout.nodes[layout.hold_short];
    out.spawn = (hs.x, hs.z);
    for s in runway_spots(&layout, cfg.runway.1) {
        out.spots.push(("runway", 1, s.x, s.z, s.heading));
    }
    let mut ramp = ramp_spots(&layout, cfg.ramp.1);
    let mut parking = parking_spots(&layout, &blocked, &hangar_points(root));
    while ramp.len() < cfg.ramp.1 && !parking.is_empty() {
        ramp.push(parking.remove(0));
    }
    for s in ramp {
        out.spots.push(("ramp", 1, s.x, s.z, s.heading));
    }
    if cfg.parked.1 > 0 && !parking.is_empty() {
        for set in 1..=cfg.waves {
            let start = ((set - 1) * cfg.parked.1) % parking.len();
            for i in 0..cfg.parked.1.min(parking.len()) {
                let s = parking[(start + i) % parking.len()];
                out.spots.push(("parked", set, s.x, s.z, s.heading));
            }
        }
    }
    out.climb = climb_point(&layout, cfg.climb_km);
    Ok(out)
}

/// `km` past the far end of the runway, along the take-off direction.
fn climb_point(layout: &TaxiLayout, km: f64) -> (f64, f64) {
    let d = &layout.nodes[layout.depart];
    let f = &layout.nodes[layout.far];
    let len = (f.x - d.x).hypot(f.z - d.z).max(1.0);
    let (ux, uz) = ((f.x - d.x) / len, (f.z - d.z) / len);
    (f.x + ux * km * 1000.0, f.z + uz * km * 1000.0)
}

fn idx(e: &Il2Entity) -> i32 {
    e.index.unwrap_or(0)
}

fn place_at(e: &mut Il2Entity, x: f64, z: f64) {
    e.set_property("XPos", format!("{x:.3}"));
    e.set_property("ZPos", format!("{z:.3}"));
}

fn attach_event(entity: &mut Il2Entity, event_type: i32, tar_id: i32) {
    let mut ev = Il2Entity::new("OnEvent");
    ev.set_property("Type", event_type.to_string());
    ev.set_property("TarId", tar_id.to_string());
    if let Some(wrap) = entity
        .children
        .iter_mut()
        .find(|c| c.block_type == "OnEvents")
    {
        wrap.children.push(ev);
        return;
    }
    let mut wrap = Il2Entity::new("OnEvents");
    wrap.children.push(ev);
    entity.children.push(wrap);
}

/// OnDamaged on every field object that has an entity (vehicles, lights,
/// radar, beacons) within 3 km of the airfield. Returns how many.
fn link_field_damage(root: &mut Il2Entity, hit_id: i32, layout: &TaxiLayout) -> usize {
    let mut objects = HashSet::new();
    root.for_each(&mut |e| {
        if !matches!(e.block_type.as_str(), "Vehicle" | "Block") {
            return;
        }
        let linked = e
            .property("LinkTrId")
            .and_then(|v| v.parse::<i32>().ok())
            .is_some_and(|id| id > 0);
        let near = e
            .pos_xz()
            .is_some_and(|(x, z)| (x - layout.field.0).hypot(z - layout.field.2) <= 3000.0);
        if linked
            && near
            && let Some(id) = e.index
        {
            objects.insert(id);
        }
    });
    let mut n = 0;
    root.for_each_mut(&mut |e| {
        if e.block_type != "MCU_TR_Entity" {
            return;
        }
        let owner = e.property("MisObjID").and_then(|v| v.parse::<i32>().ok());
        if owner.is_some_and(|id| objects.contains(&id)) {
            attach_event(e, 12, hit_id);
            attach_event(e, 13, hit_id);
            n += 1;
        }
    });
    n
}

/// Static objects worth defending: an entity of their own (in the
/// `Scramble damage hooks` group) with OnDamaged/OnKilled → field hit.
/// Nearest first, at most [`MAX_STATIC_HOOKS`].
fn hook_static_blocks(
    root: &mut Il2Entity,
    hit_id: i32,
    layout: &TaxiLayout,
    b: &mut Builder,
) -> Il2Entity {
    let mut picks: Vec<(f64, i32, f64, f64, f64)> = Vec::new();
    root.for_each(&mut |e| {
        if e.block_type != "Block" {
            return;
        }
        let unlinked = e.property("LinkTrId").is_none_or(|v| v.trim() == "0");
        let script = e.property("Script").unwrap_or("").to_ascii_lowercase();
        let worth = STATIC_HOOK_KINDS.iter().any(|k| script.contains(k));
        let (Some((x, z)), Some(id)) = (e.pos_xz(), e.index) else {
            return;
        };
        let d = (x - layout.field.0).hypot(z - layout.field.2);
        if unlinked && worth && d <= STATIC_HOOK_REACH_M {
            let y = e
                .property("YPos")
                .and_then(|v| v.parse().ok())
                .unwrap_or(layout.field.1);
            picks.push((d, id, x, y, z));
        }
    });
    picks.sort_by(|a, b| a.0.total_cmp(&b.0));
    picks.truncate(MAX_STATIC_HOOKS);
    let mut group = b.group(STATIC_HOOKS);
    let mut links = std::collections::HashMap::new();
    for (_, block, x, y, z) in picks {
        let eid = b.id();
        let mut e = Il2Entity::new("MCU_TR_Entity");
        e.index = Some(eid);
        e.set_property("Index", eid.to_string());
        e.set_name("Block entity");
        e.set_property("Desc", "\"\"");
        e.set_targets(Vec::new());
        e.set_objects(Vec::new());
        e.set_property("XPos", format!("{x:.3}"));
        e.set_property("YPos", format!("{:.3}", y + 0.2));
        e.set_property("ZPos", format!("{z:.3}"));
        e.set_property("XOri", "0");
        e.set_property("YOri", "0");
        e.set_property("ZOri", "0");
        e.set_property("Enabled", "1");
        e.set_property("MisObjID", block.to_string());
        attach_event(&mut e, 12, hit_id);
        attach_event(&mut e, 13, hit_id);
        links.insert(block, eid);
        group.children.push(e);
    }
    root.for_each_mut(&mut |e| {
        if e.block_type == "Block"
            && let Some(eid) = e.index.and_then(|i| links.get(&i))
        {
            e.set_property("LinkTrId", eid.to_string());
        }
    });
    group
}

/// Runway element: just past the departure threshold, facing down the strip.
fn runway_spots(layout: &TaxiLayout, n: usize) -> Vec<Spot> {
    let d = &layout.nodes[layout.depart];
    let f = &layout.nodes[layout.far];
    let len = (f.x - d.x).hypot(f.z - d.z).max(1.0);
    let (ux, uz) = ((f.x - d.x) / len, (f.z - d.z) / len);
    let heading = uz.atan2(ux).to_degrees().rem_euclid(360.0);
    let at = |along: f64, side: f64| Spot {
        x: d.x + ux * along - uz * side,
        z: d.z + uz * along + ux * side,
        heading,
    };
    match n {
        0 => Vec::new(),
        1 => vec![at(RUNWAY_IN_M, 0.0)],
        _ => vec![
            at(RUNWAY_IN_M, -RUNWAY_PAIR_SIDE_M),
            at(RUNWAY_IN_M - RUNWAY_PAIR_BACK_M, RUNWAY_PAIR_SIDE_M),
        ],
    }
}

fn is_taxiway(n: &crate::harvest::TaxiNode) -> bool {
    !n.runway && !matches!(n.kind, 1 | 2 | 3 | 5)
}

/// Ramp element: on the taxiway behind the hold-short (where players spawn),
/// nearest first along the graph and spaced along each segment (a long
/// segment holds a queue), nose toward the runway. The first aircraft takes
/// the nearest place; the rest queue behind it on the same branch and only
/// spill onto another branch when it ends. Never closer to the centerline
/// than the spawn (that is the way onto the runway).
fn ramp_spots(layout: &TaxiLayout, n: usize) -> Vec<Spot> {
    if n == 0 {
        return Vec::new();
    }
    let nodes = &layout.nodes;
    let mut adj = vec![Vec::new(); nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        for &j in &node.links {
            if j < nodes.len() && j != i {
                adj[i].push(j);
                adj[j].push(i);
            }
        }
    }
    let hs = &nodes[layout.hold_short];
    let d = &nodes[layout.depart];
    let f = &nodes[layout.far];
    let len = (f.x - d.x).hypot(f.z - d.z).max(1.0);
    let off_line = |x: f64, z: f64| ((f.x - d.x) * (z - d.z) - (f.z - d.z) * (x - d.x)).abs() / len;
    let spawn_off = off_line(hs.x, hs.z);
    // Shortest taxi distance from the spawn (Dijkstra on the taxiway).
    let mut dist = vec![f64::INFINITY; nodes.len()];
    let mut parent = vec![usize::MAX; nodes.len()];
    let mut done = vec![false; nodes.len()];
    dist[layout.hold_short] = 0.0;
    parent[layout.hold_short] = layout.hold_short;
    while let Some(i) = (0..nodes.len())
        .filter(|&i| !done[i] && dist[i].is_finite())
        .min_by(|a, b| dist[*a].total_cmp(&dist[*b]))
    {
        done[i] = true;
        if dist[i] > RAMP_REACH_M * 2.0 {
            break;
        }
        for &j in &adj[i] {
            if done[j] || !is_taxiway(&nodes[j]) {
                continue;
            }
            let step = (nodes[j].x - nodes[i].x).hypot(nodes[j].z - nodes[i].z);
            if dist[i] + step < dist[j] {
                dist[j] = dist[i] + step;
                parent[j] = i;
            }
        }
    }
    // Places every RAMP_GAP_M along each tree edge parent → child.
    struct Place {
        child: usize,
        along: f64,
        spot: Spot,
    }
    let mut places: Vec<Place> = Vec::new();
    for c in 0..nodes.len() {
        let p = parent[c];
        if p == usize::MAX || p == c {
            continue;
        }
        let (a, b) = (&nodes[p], &nodes[c]);
        let seg = (b.x - a.x).hypot(b.z - a.z);
        if seg < 1.0 {
            continue;
        }
        let heading = (a.z - b.z).atan2(a.x - b.x).to_degrees().rem_euclid(360.0);
        let mut t = RAMP_GAP_M.min(seg);
        loop {
            let k = (t / seg).min(1.0);
            let (x, z) = (a.x + (b.x - a.x) * k, a.z + (b.z - a.z) * k);
            let from_spawn = (x - hs.x).hypot(z - hs.z);
            if (RAMP_CLEAR_OF_SPAWN_M..=RAMP_REACH_M).contains(&from_spawn)
                && off_line(x, z) >= spawn_off - RAMP_LINE_SLACK_M
            {
                places.push(Place {
                    child: c,
                    along: dist[p] + t,
                    spot: Spot { x, z, heading },
                });
            }
            if k >= 1.0 {
                break;
            }
            t = (t + RAMP_GAP_M).min(seg);
        }
    }
    places.sort_by(|a, b| a.along.total_cmp(&b.along));
    // `c` sits behind the first pick when the pick's segment leads to it.
    let behind = |c: usize, first: usize| {
        let mut k = c;
        loop {
            if k == first {
                return true;
            }
            if parent[k] == k || parent[k] == usize::MAX {
                return false;
            }
            k = parent[k];
        }
    };
    let mut picked: Vec<usize> = Vec::new();
    for pass in 0..2 {
        for (i, place) in places.iter().enumerate() {
            if picked.len() == n {
                break;
            }
            if picked.contains(&i) {
                continue;
            }
            if pass == 0
                && picked
                    .first()
                    .is_some_and(|&f| !behind(place.child, places[f].child))
            {
                continue;
            }
            if picked.iter().any(|&q| {
                (places[q].spot.x - place.spot.x).hypot(places[q].spot.z - place.spot.z)
                    < RAMP_GAP_M - 0.5
            }) {
                continue;
            }
            picked.push(i);
        }
    }
    picked.into_iter().map(|i| places[i].spot).collect()
}

/// Positions of world objects that would sit in a parked aircraft
/// (revetment walls are expected around a spot and do not count).
fn parking_blockers(root: &Il2Entity) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    root.for_each(&mut |e| {
        if !matches!(
            e.block_type.as_str(),
            "Block" | "Vehicle" | "Ground" | "Plane"
        ) {
            return;
        }
        let model = e.property("Model").unwrap_or("").to_ascii_lowercase();
        if model.contains("caponier") || model.contains("fakefield") {
            return;
        }
        if let Some(p) = e.pos_xz() {
            out.push(p);
        }
    });
    out
}

/// Hangar centres: a parking node near one is inside or at the door of a
/// hangar. Those spots are used last.
fn hangar_points(root: &Il2Entity) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    root.for_each(&mut |e| {
        if e.block_type == "Block"
            && e.property("Model")
                .is_some_and(|m| m.to_ascii_lowercase().contains("hangar"))
            && let Some(p) = e.pos_xz()
        {
            out.push(p);
        }
    });
    out
}

/// Nodes joined to `i` by a taxi link (links are listed on one end only).
fn neighbours(layout: &TaxiLayout, i: usize) -> Vec<usize> {
    let mut out: Vec<usize> = layout.nodes[i]
        .links
        .iter()
        .copied()
        .filter(|&j| j < layout.nodes.len())
        .collect();
    for (j, n) in layout.nodes.iter().enumerate() {
        if n.links.contains(&i) && !out.contains(&j) {
            out.push(j);
        }
    }
    out
}

/// Clear parking spots: open spots before hangar spots, then shortest
/// distance to the hold-short. The nose points along the spot's own taxi
/// link (the way out of the bay), so the aircraft taxis out the way the
/// graph leads instead of across whatever lies toward the nearest taxiway.
fn parking_spots(layout: &TaxiLayout, blocked: &[(f64, f64)], hangars: &[(f64, f64)]) -> Vec<Spot> {
    let hs = &layout.nodes[layout.hold_short];
    let mut spots: Vec<(bool, f64, Spot)> = layout
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.kind == 2)
        .filter(|(_, n)| {
            !blocked
                .iter()
                .any(|(x, z)| (x - n.x).hypot(z - n.z) < PARKING_CLEAR_M)
        })
        .map(|(i, n)| {
            let exit = neighbours(layout, i)
                .into_iter()
                .map(|j| &layout.nodes[j])
                .filter(|t| (t.x - n.x).hypot(t.z - n.z) > 1.0)
                .min_by(|a, b| {
                    let da = (a.x - hs.x).hypot(a.z - hs.z);
                    let db = (b.x - hs.x).hypot(b.z - hs.z);
                    da.total_cmp(&db)
                })
                .or_else(|| {
                    layout
                        .nodes
                        .iter()
                        .filter(|t| is_taxiway(t))
                        .min_by(|a, b| {
                            (a.x - n.x)
                                .hypot(a.z - n.z)
                                .total_cmp(&(b.x - n.x).hypot(b.z - n.z))
                        })
                });
            let heading = exit.map_or(0.0, |t| {
                (t.z - n.z).atan2(t.x - n.x).to_degrees().rem_euclid(360.0)
            });
            let in_hangar = hangars
                .iter()
                .any(|(x, z)| (x - n.x).hypot(z - n.z) < HANGAR_REACH_M);
            (
                in_hangar,
                (n.x - hs.x).hypot(n.z - hs.z),
                Spot {
                    x: n.x,
                    z: n.z,
                    heading,
                },
            )
        })
        .collect();
    spots.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out: Vec<Spot> = Vec::new();
    for (_, from_spawn, spot) in spots {
        // Not on the player spawn, and one aircraft per spot (some graphs
        // repeat a parking node).
        if from_spawn < RAMP_CLEAR_OF_SPAWN_M
            || out
                .iter()
                .any(|o| (o.x - spot.x).hypot(o.z - spot.z) < PARKING_GAP_M)
        {
            continue;
        }
        out.push(spot);
    }
    out
}

struct Flight {
    group: Il2Entity,
    lead: i32,
    entities: Vec<i32>,
    /// Wingmen follow the lead. Only the runway pair: on the ground, AI
    /// wingmen keep formation by driving straight at their slot (through
    /// hangars and across the grass), so ramp and parked aircraft are each
    /// their own plane, as in the developers' scramble groups.
    formation: bool,
}

struct Builder {
    next_id: i32,
    origin: (f64, f64),
    field: (f64, f64, f64),
    cell: usize,
}

impl Builder {
    fn id(&mut self) -> i32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn group(&mut self, name: &str) -> Il2Entity {
        let mut g = Il2Entity::new("Group");
        let id = self.id();
        g.index = Some(id);
        g.set_property("Index", id.to_string());
        g.set_name(name);
        g.set_property("Desc", "\"\"");
        g
    }

    /// Next spot on a grid beside the field for an MCU.
    fn grid(&mut self) -> (f64, f64) {
        let col = (self.cell % 16) as f64;
        let row = (self.cell / 16) as f64;
        self.cell += 1;
        (self.origin.0 + row * 50.0, self.origin.1 + col * 50.0)
    }

    fn mcu(&mut self, block: &str, name: &str) -> Il2Entity {
        let (x, z) = self.grid();
        let mut e = Il2Entity::new(block);
        let id = self.id();
        e.index = Some(id);
        e.set_property("Index", id.to_string());
        e.set_name(name);
        e.set_property("Desc", "\"\"");
        e.set_targets(Vec::new());
        e.set_objects(Vec::new());
        e.set_property("XPos", format!("{x:.3}"));
        e.set_property("YPos", format!("{:.3}", self.field.1));
        e.set_property("ZPos", format!("{z:.3}"));
        e.set_property("XOri", "0");
        e.set_property("YOri", "0");
        e.set_property("ZOri", "0");
        if block == "MCU_TR_MissionBegin" {
            e.set_property("Enabled", "1");
        }
        e
    }

    fn timer(&mut self, name: &str, seconds: f64) -> Il2Entity {
        self.timer_pct(name, seconds, 100)
    }

    fn timer_pct(&mut self, name: &str, seconds: f64, pct: i32) -> Il2Entity {
        let mut t = self.mcu("MCU_Timer", name);
        let text = if (seconds - seconds.round()).abs() < 1e-9 {
            format!("{seconds:.0}")
        } else {
            format!("{seconds:.2}")
        };
        t.set_property("Time", text);
        t.set_property("Random", pct.to_string());
        t
    }

    /// Equal-odds pick, the fighter pack's waterfall: choice `i` waits
    /// `(i + 1) × ROLL_STEP_S` and fires with 1/(n − i) odds; the one that
    /// fires switches the later ones off. The last always fires. Returns the
    /// input id and the MCUs. One choice is wired straight to the input.
    fn roll(&mut self, name: &str, options: Vec<Vec<i32>>) -> (i32, Vec<Il2Entity>) {
        let n = options.len();
        let mut input = self.timer(&format!("{name} roll"), 0.0);
        if n <= 1 {
            input.set_targets(options.into_iter().next().unwrap_or_default());
            let id = idx(&input);
            return (id, vec![input]);
        }
        let mut picks: Vec<Il2Entity> = (0..n)
            .map(|i| {
                let pct = equal_odds(i, n);
                self.timer_pct(
                    &format!("{name} roll {}:{pct}%", i + 1),
                    ROLL_STEP_S * (i + 1) as f64,
                    pct,
                )
            })
            .collect();
        let ids: Vec<i32> = picks.iter().map(idx).collect();
        let mut out = Vec::new();
        for (i, mut targets) in options.into_iter().enumerate() {
            if i + 1 < n {
                let mut rest = self.mcu("MCU_Deactivate", &format!("{name} roll {} won", i + 1));
                rest.set_targets(ids[i + 1..].to_vec());
                targets.push(idx(&rest));
                out.push(rest);
            }
            picks[i].set_targets(targets);
        }
        input.set_targets(ids);
        let id = idx(&input);
        let mut all = vec![input];
        all.extend(picks);
        all.extend(out);
        (id, all)
    }

    /// One flight in its own group, hidden until a roll activates it.
    /// With `formation`, wingmen follow the lead (entity Targets); without,
    /// every aircraft is on its own.
    #[allow(clippy::too_many_arguments)]
    fn flight(
        &mut self,
        name: &str,
        ac: &crate::aircraft::AircraftType,
        skill: i32,
        country: i32,
        spots: &[Spot],
        wave: usize,
        start_type: i32,
        formation: bool,
    ) -> Flight {
        let mut group = self.group(name);
        let mut lead = 0;
        let mut entities = Vec::new();
        for (seat, spot) in spots.iter().enumerate() {
            let pid = self.id();
            let eid = self.id();
            if seat == 0 {
                lead = eid;
            }
            entities.push(eid);
            let number = flight_number(wave - 1, seat);
            let mut p = Il2Entity::new("Plane");
            p.index = Some(pid);
            p.set_name(&format!("{name} {}", seat + 1));
            p.set_property("Index", pid.to_string());
            p.set_property("LinkTrId", eid.to_string());
            p.set_property("XPos", format!("{:.3}", spot.x));
            p.set_property("YPos", format!("{:.3}", self.field.1));
            p.set_property("ZPos", format!("{:.3}", spot.z));
            p.set_property("XOri", "0");
            p.set_property("YOri", format!("{:.2}", spot.heading));
            p.set_property("ZOri", "0");
            p.set_property("Script", format!("\"{}\"", ac.script));
            p.set_property("Model", format!("\"{}\"", ac.model));
            p.set_property("Country", country.to_string());
            p.set_property("Desc", "\"\"");
            p.set_property("Skin", "\"\"");
            p.set_property("BotSkin", "\"\"");
            p.set_property("AILevel", skill.to_string());
            p.set_property("CoopStart", "0");
            p.set_property("NumberInFormation", "0");
            p.set_property("Vulnerable", "1");
            p.set_property("Engageable", "1");
            p.set_property("LimitAmmo", "1");
            p.set_property("StartType", start_type.to_string());
            p.set_property("Callsign", callsign_for(country, ac.id).to_string());
            p.set_property("Callnum", (seat + 1).to_string());
            p.set_property("DamageReport", "50");
            p.set_property("DamageThreshold", "1");
            p.set_property("PayloadId", "0");
            p.set_property("ModMask", "1");
            // Land is ordered; left to itself it picks the nearest runway.
            p.set_property("AiRTBDecision", "0");
            p.set_property("DeleteAfterDeath", "1");
            p.set_property("DeleteAfterLand", "1");
            p.set_property("Spotter", "-1");
            p.set_property("Fuel", "1");
            p.set_property("TCode", format!("\"{}\"", encode_tcode(number)));
            p.set_property(
                "TCodeColor",
                format!("\"{}\"", encode_tcode_color(flight_color(wave - 1), number)),
            );
            p.set_property("GunLoad", "[]");
            p.set_property("GunBelt", "[]");
            p.set_property("VictoryCount", "0");
            p.set_property("Emblem", "0");
            let mut e = Il2Entity::new("MCU_TR_Entity");
            e.index = Some(eid);
            e.set_property("Index", eid.to_string());
            e.set_name("Plane entity");
            e.set_property("Desc", "\"\"");
            e.set_targets(if seat == 0 || !formation {
                Vec::new()
            } else {
                vec![lead]
            });
            e.set_objects(Vec::new());
            e.set_property("XPos", format!("{:.3}", spot.x));
            e.set_property("YPos", format!("{:.3}", self.field.1 + 0.2));
            e.set_property("ZPos", format!("{:.3}", spot.z));
            e.set_property("XOri", "0");
            e.set_property("YOri", format!("{:.2}", spot.heading));
            e.set_property("ZOri", "0");
            e.set_property("Enabled", "0");
            e.set_property("MisObjID", pid.to_string());
            group.children.push(p);
            group.children.push(e);
        }
        Flight {
            group,
            lead,
            entities,
            formation,
        }
    }

    /// Who a Take Off command goes to: the lead of a formation, else every
    /// aircraft of the flight (each taxis out on its own).
    fn takeoff_objects(flight: &Flight) -> Vec<i32> {
        if flight.formation {
            vec![flight.lead]
        } else {
            flight.entities.clone()
        }
    }

    /// Took off → climb-out waypoint → defend the field (Attack Air) for
    /// `patrol_min` → Force Complete → Land. Hooks OnPlaneTookOff (6): the
    /// lead's for a formation, else each aircraft gets its own chain, so a
    /// wingman still taxiing is never given a waypoint.
    fn after_takeoff(
        &mut self,
        tag: &str,
        flight: &mut Flight,
        cfg: &ScrambleConfig,
        climb: (f64, f64),
    ) -> Vec<Il2Entity> {
        if flight.formation {
            return self.chain_after_takeoff(tag, flight.lead, &mut flight.group, cfg, climb);
        }
        let mut out = Vec::new();
        for (seat, &plane) in flight.entities.clone().iter().enumerate() {
            let tag = format!("{tag} #{}", seat + 1);
            out.extend(self.chain_after_takeoff(&tag, plane, &mut flight.group, cfg, climb));
        }
        out
    }

    fn chain_after_takeoff(
        &mut self,
        tag: &str,
        lead: i32,
        group: &mut Il2Entity,
        cfg: &ScrambleConfig,
        climb: (f64, f64),
    ) -> Vec<Il2Entity> {
        let mut up = self.timer(&format!("Scramble {tag} airborne"), 1.0);
        let mut out = self.mcu("MCU_Waypoint", &format!("Scramble {tag} climb out"));
        out.set_objects(vec![lead]);
        out.set_property("Area", "1500");
        out.set_property("Speed", "600");
        out.set_property("Priority", "1");
        place_at(&mut out, climb.0, climb.1);
        out.set_ypos(self.field.1 + f64::from(cfg.climb_alt_m));
        let mut defend = self.mcu(
            "MCU_CMD_AttackArea",
            &format!("Scramble {tag} defend field"),
        );
        defend.set_objects(vec![lead]);
        defend.set_property("AttackGround", "0");
        defend.set_property("AttackAir", "1");
        defend.set_property("AttackGTargets", "0");
        defend.set_property(
            "AttackArea",
            format!("{:.0}", cfg.alert_km * 1000.0 + DEFEND_MARGIN_M),
        );
        defend.set_property("Time", "59940");
        defend.set_property("Priority", "1");
        place_at(&mut defend, self.field.0, self.field.2);
        defend.set_ypos(self.field.1 + 1500.0);
        let mut patrol = self.timer(
            &format!("Scramble {tag} defend time"),
            f64::from(cfg.patrol_min) * 60.0,
        );
        let mut done = self.mcu("MCU_CMD_ForceComplete", &format!("Scramble {tag} stop"));
        done.set_objects(vec![lead]);
        done.set_property("Priority", "2");
        done.set_property("EmergencyOrdnanceDrop", "0");
        let mut home = self.timer(&format!("Scramble {tag} home"), 3.0);
        let mut land = self.mcu("MCU_CMD_Land", &format!("Scramble {tag} land"));
        land.set_objects(vec![lead]);
        land.set_property("Priority", "1");
        place_at(&mut land, self.field.0, self.field.2);
        up.set_targets(vec![idx(&out)]);
        out.set_targets(vec![idx(&defend), idx(&patrol)]);
        patrol.set_targets(vec![idx(&done), idx(&home)]);
        home.set_targets(vec![idx(&land)]);
        if let Some(e) = group
            .children
            .iter_mut()
            .find(|e| e.block_type == "MCU_TR_Entity" && e.index == Some(lead))
        {
            attach_event(e, 6, idx(&up));
        }
        vec![up, out, defend, patrol, done, home, land]
    }
}

/// Equal-probability waterfall: 4 choices → 25 / 33 / 50 / 100.
fn equal_odds(index: usize, n: usize) -> i32 {
    let remaining = n.saturating_sub(index).max(1);
    ((100 + remaining / 2) / remaining).clamp(1, 100) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_group_file;
    use crate::serialize::serialize_group;

    fn field(name: &str) -> Il2Entity {
        let path = format!(
            "{}/assets/airfields/{name}.Group",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(&path).unwrap();
        parse_group_file(&text).unwrap()
    }

    fn on(nato: bool) -> ScrambleConfig {
        ScrambleConfig {
            enabled: true,
            ..ScrambleConfig::new(nato)
        }
    }

    fn scramble(root: &Il2Entity) -> &Il2Entity {
        scramble_groups(root)
            .into_iter()
            .next()
            .expect("scramble group")
    }

    fn by_id(root: &Il2Entity, id: i32) -> Il2Entity {
        let mut found = None;
        root.for_each(&mut |e| {
            if e.index == Some(id) {
                found = Some(e.clone());
            }
        });
        found.unwrap_or_else(|| panic!("no index {id}"))
    }

    fn names(root: &Il2Entity, ids: &[i32]) -> Vec<String> {
        ids.iter()
            .map(|id| by_id(root, *id).name().unwrap_or("").to_string())
            .collect()
    }

    /// Every link in `root` names an Index that exists.
    fn dangling(root: &Il2Entity) -> Vec<i32> {
        let mut ids = HashSet::new();
        root.for_each(&mut |e| {
            if let Some(i) = e.index {
                ids.insert(i);
            }
        });
        let mut bad = Vec::new();
        root.for_each(&mut |e| {
            for id in crate::airfield::node_link_ids(e) {
                if !ids.contains(&id) {
                    bad.push(id);
                }
            }
        });
        bad
    }

    fn planes_in(root: &Il2Entity, group: &str) -> Vec<Il2Entity> {
        let g = root
            .find_by_name(group)
            .unwrap_or_else(|| panic!("{group}"));
        g.children
            .iter()
            .filter(|c| c.block_type == "Plane")
            .cloned()
            .collect()
    }

    fn xz(e: &Il2Entity) -> (f64, f64) {
        e.pos_xz().unwrap()
    }

    #[test]
    fn kimpo_writes_one_flight_per_type_for_each_wave_and_element() {
        let mut root = field("K-14_Kimpo_AF_601");
        let report = add_scramble(&mut root, &on(true), None, 0.0).unwrap();
        // 3 waves × 2 types × (runway 1 + ramp 2 + parked 3).
        assert_eq!(report.aircraft, 36);
        assert_eq!(report.ramp_in_parking, 0);
        assert!(report.damage_sources > 5, "{report:?}");
        assert!(dangling(&root).is_empty(), "{:?}", dangling(&root));
        let s = scramble(&root);
        assert_eq!(s.count_block_type("Plane"), 36);
        assert_eq!(s.count_block_type("MCU_CMD_TakeOff"), 18, "one per flight");
        // Runway pairs fly as a formation (one chain per flight, 6); ramp
        // and parked aircraft are each on their own (one chain per aircraft,
        // 3 × 2 × (2 + 3) = 30).
        assert_eq!(s.count_block_type("MCU_CMD_Land"), 36);
        assert_eq!(s.count_block_type("MCU_Waypoint"), 36, "a climb-out each");
        // On the ground nobody follows anybody: a wingman keeping formation
        // drives straight at its slot, through hangars.
        for group in ["Scramble ramp 1 F-86A-5", "Scramble parked 1 F-86A-5"] {
            let g = root.find_by_name(group).unwrap();
            for e in g
                .children
                .iter()
                .filter(|c| c.block_type == "MCU_TR_Entity")
            {
                assert!(e.targets.is_empty(), "{group}: {:?}", e.targets);
            }
        }
        let zone = s.find_by_name(ALERT_ZONE).unwrap();
        assert_eq!(zone.property("Zone"), Some("12000"));
        assert_eq!(
            zone.property("PlaneCoalitions"),
            Some("[1]"),
            "a NATO field watches DPRK"
        );
        let migs = planes_in(&root, "Scramble ramp 1 F-80C-10");
        assert_eq!(migs.len(), 2);
        assert_eq!(
            migs[0].property("AILevel"),
            Some("2"),
            "the type's own skill"
        );
        assert_eq!(
            planes_in(&root, "Scramble ramp 1 F-86A-5")[0].property("AILevel"),
            Some("3")
        );
        for p in planes_in(&root, "Scramble parked 1 F-86A-5") {
            assert_eq!(
                p.property("StartType"),
                Some("1"),
                "engine running: engine-off AI ignores Take Off"
            );
        }
        let mut enabled = 0;
        s.for_each(&mut |e| {
            if e.block_type == "MCU_TR_Entity"
                && e.name() == Some("Plane entity")
                && e.property("Enabled") == Some("1")
            {
                enabled += 1;
            }
        });
        assert_eq!(enabled, 0, "every scramble aircraft waits for its roll");
        // Both types of a set share the set's spots; sets do not share.
        let a = planes_in(&root, "Scramble parked 1 F-86A-5");
        let b = planes_in(&root, "Scramble parked 1 F-80C-10");
        let c2 = planes_in(&root, "Scramble parked 2 F-86A-5");
        assert_eq!(xz(&a[0]), xz(&b[0]));
        assert!(a.iter().all(|p| c2.iter().all(|q| {
            let ((ax, az), (bx, bz)) = (xz(p), xz(q));
            (ax - bx).hypot(az - bz) > 5.0
        })));
    }

    #[test]
    fn each_wave_rolls_a_type_and_a_size_with_equal_odds() {
        let mut root = field("K-14_Kimpo_AF_601");
        add_scramble(&mut root, &on(true), None, 0.0).unwrap();
        let s = scramble(&root);
        // Ramp 1–2 with two types: four choices, 25/33/50/100.
        let input = s.find_by_name("Scramble ramp 1 roll").unwrap();
        let picks = names(&root, &input.targets);
        assert_eq!(
            picks,
            vec![
                "Scramble ramp 1 roll 1:25%",
                "Scramble ramp 1 roll 2:33%",
                "Scramble ramp 1 roll 3:50%",
                "Scramble ramp 1 roll 4:100%"
            ]
        );
        let first = s.find_by_name("Scramble ramp 1 roll 1:25%").unwrap();
        assert_eq!(first.property("Random"), Some("25"));
        let won = by_id(&root, *first.targets.last().unwrap());
        assert_eq!(won.block_type, "MCU_Deactivate");
        assert_eq!(
            won.targets.len(),
            3,
            "the winner switches the later picks off"
        );
        let show = first
            .targets
            .iter()
            .map(|id| by_id(&root, *id))
            .find(|e| e.block_type == "MCU_Activate")
            .unwrap();
        assert_eq!(show.objects.len(), 1, "first choice: one aircraft");
        let go = first
            .targets
            .iter()
            .map(|id| by_id(&root, *id))
            .find(|e| e.block_type == "MCU_Timer" && e.name().unwrap().ends_with(" go"))
            .unwrap();
        let takeoff = by_id(&root, go.targets[0]);
        assert_eq!(takeoff.property("NoTaxiTakeoff"), Some("0"));
        // Runway 0–1: "none" is one of the choices.
        let runway = s.find_by_name("Scramble runway 1 roll").unwrap();
        let empty = by_id(&root, runway.targets[0]);
        assert_eq!(
            empty.targets.len(),
            1,
            "the empty choice only closes the rest"
        );
        // The wave gate starts both rolls, its release and its cooldown.
        let gate = s.find_by_name("Scramble alert wave 1").unwrap();
        let gate_targets = names(&root, &gate.targets);
        for want in [
            "Scramble runway 1 roll",
            "Scramble ramp 1 roll",
            "Scramble alert release 1",
            "Scramble alert cooldown 1",
        ] {
            assert!(gate_targets.iter().any(|n| n == want), "{gate_targets:?}");
        }
    }

    #[test]
    fn after_takeoff_they_climb_out_then_defend_the_field() {
        let mut root = field("K-14_Kimpo_AF_601");
        let layout = taxi_layout(&root, None).unwrap();
        add_scramble(&mut root, &on(true), None, 0.0).unwrap();
        let s = scramble(&root);
        let wp = s
            .find_by_name("Scramble ramp 1 F-86A-5 #1 climb out")
            .unwrap();
        let f = &layout.nodes[layout.far];
        let (x, z) = xz(wp);
        let past = (x - f.x).hypot(z - f.z);
        assert!(
            (past - 6000.0).abs() < 1.0,
            "{past:.0} m past the runway end"
        );
        assert_eq!(
            names(&root, &wp.targets),
            vec![
                "Scramble ramp 1 F-86A-5 #1 defend field",
                "Scramble ramp 1 F-86A-5 #1 defend time"
            ]
        );
        // Each aircraft's own take-off starts its own climb-out, given to it
        // alone: a wingman still taxiing is never sent to a waypoint.
        for (seat, plane) in planes_in(&root, "Scramble ramp 1 F-86A-5")
            .iter()
            .enumerate()
        {
            let eid: i32 = plane.property("LinkTrId").unwrap().parse().unwrap();
            let entity = by_id(&root, eid);
            let took_off = entity
                .children
                .iter()
                .find(|c| c.block_type == "OnEvents")
                .and_then(|w| {
                    w.children
                        .iter()
                        .find(|ev| ev.property("Type") == Some("6"))
                })
                .and_then(|ev| ev.property("TarId"))
                .map(|id| by_id(&root, id.parse().unwrap()))
                .unwrap();
            let climb = s
                .find_by_name(&format!("Scramble ramp 1 F-86A-5 #{} climb out", seat + 1))
                .unwrap();
            assert_eq!(took_off.targets, vec![climb.index.unwrap()]);
            assert_eq!(climb.objects, vec![eid]);
        }
    }

    #[test]
    fn parked_aircraft_face_down_their_own_taxi_link_and_avoid_hangars() {
        for name in [
            "K-14_Kimpo_AF_601",
            "K-20_Sinmak_AF_503",
            "K-49_Yangsu-ri_AF_503",
        ] {
            let root = field(name);
            let layout = taxi_layout(&root, None).unwrap();
            let hangars = hangar_points(&root);
            let spots = parking_spots(&layout, &parking_blockers(&root), &hangars);
            assert!(!spots.is_empty(), "{name}");
            let in_hangar = |s: &Spot| {
                hangars
                    .iter()
                    .any(|(x, z)| (x - s.x).hypot(z - s.z) < HANGAR_REACH_M)
            };
            // Open spots come first.
            let first_hangar = spots.iter().position(in_hangar).unwrap_or(spots.len());
            assert!(spots[first_hangar..].iter().all(in_hangar), "{name}");
            for spot in &spots {
                let i = layout
                    .nodes
                    .iter()
                    .position(|n| n.kind == 2 && n.x == spot.x && n.z == spot.z)
                    .unwrap();
                let links = neighbours(&layout, i);
                if links.is_empty() {
                    continue;
                }
                let along = links.iter().any(|&j| {
                    let t = &layout.nodes[j];
                    let h = (t.z - spot.z)
                        .atan2(t.x - spot.x)
                        .to_degrees()
                        .rem_euclid(360.0);
                    let d = (h - spot.heading).rem_euclid(360.0);
                    d.min(360.0 - d) < 0.5
                });
                assert!(along, "{name}: spot at {:.0}, {:.0}", spot.x, spot.z);
            }
        }
    }

    #[test]
    fn requests_go_straight_to_launch_until_a_cap_is_linked() {
        let mut root = field("K-14_Kimpo_AF_601");
        add_scramble(&mut root, &on(true), None, 1.5).unwrap();
        let s = scramble(&root);
        let request = s.find_by_name(ALERT_REQUEST).unwrap();
        assert_eq!(names(&root, &request.targets), vec![ALERT_LAUNCH]);
        let launch = s.find_by_name(ALERT_LAUNCH).unwrap();
        let t = names(&root, &launch.targets);
        assert!(t.contains(&"Scramble alert poll off".to_string()), "{t:?}");
        // The field hit goes straight to every set's "go"; no request.
        let hit = s.find_by_name(FIELD_HIT).unwrap();
        let gos = names(&root, &hit.targets);
        assert_eq!(gos.len(), 3 * 2, "3 sets × 2 types");
        assert!(
            gos.iter()
                .all(|n| n.starts_with("Scramble parked ") && n.ends_with(" go"))
        );
        assert_eq!(
            s.find_by_name("Scramble arm").unwrap().property("Time"),
            Some("6.50")
        );
        assert_eq!(
            request_counts(&root),
            (1, 0),
            "only the alert asks for a slot"
        );
        let release = s.find_by_name("Scramble alert release 1").unwrap();
        assert_eq!(release.property("Time"), Some("900"), "defend 10 min + 5");
    }

    #[test]
    fn a_field_hit_gives_the_parked_set_take_off_with_no_cap_in_between() {
        let mut root = field("K-14_Kimpo_AF_601");
        add_scramble(&mut root, &on(true), None, 0.0).unwrap();
        let s = scramble(&root);
        let id = |name: &str| s.find_by_name(name).unwrap().index.unwrap();
        let go = s.find_by_name("Scramble parked 1 F-86A-5 go").unwrap();
        assert_eq!(
            names(&root, &go.targets),
            vec![
                "Scramble parked 1 F-86A-5 take off",
                "Scramble parked 1 gone",
                "Scramble parked cooldown 1"
            ]
        );
        let takeoff = s
            .find_by_name("Scramble parked 1 F-86A-5 take off")
            .unwrap();
        let lead = planes_in(&root, "Scramble parked 1 F-86A-5")[0].clone();
        let lead_entity: i32 = lead.property("LinkTrId").unwrap().parse().unwrap();
        let set: Vec<i32> = planes_in(&root, "Scramble parked 1 F-86A-5")
            .iter()
            .map(|p| p.property("LinkTrId").unwrap().parse().unwrap())
            .collect();
        assert_eq!(set.len(), 3);
        assert_eq!(set[0], lead_entity);
        assert_eq!(
            takeoff.objects, set,
            "each parked aircraft is told to take off and taxis out on its own"
        );
        // Every "go" waits switched off until its type is rolled into parking.
        let closed = s.find_by_name("Scramble closed at start").unwrap();
        assert!(closed.targets.contains(&go.index.unwrap()));
        let ready = s.find_by_name("Scramble parked 1 F-86A-5 ready").unwrap();
        assert_eq!(ready.targets, vec![go.index.unwrap()]);
        let gone = s.find_by_name("Scramble parked 1 gone").unwrap();
        assert!(gone.targets.contains(&id("Scramble parked 1 F-80C-10 go")));
        let cool = s.find_by_name("Scramble parked cooldown 1").unwrap();
        assert_eq!(names(&root, &cool.targets), vec!["Scramble parked 2 roll"]);
        // Damage or a kill on a parked aircraft sends it.
        let entity = by_id(&root, lead_entity);
        let events: Vec<(String, String)> = entity
            .children
            .iter()
            .filter(|c| c.block_type == "OnEvents")
            .flat_map(|w| w.children.iter())
            .map(|ev| {
                (
                    ev.property("Type").unwrap().to_string(),
                    ev.property("TarId").unwrap().to_string(),
                )
            })
            .collect();
        let hit = id(FIELD_HIT).to_string();
        assert!(events.contains(&("12".into(), hit.clone())));
        assert!(events.contains(&("13".into(), hit.clone())));
        // The base map's cap leaves the parked set alone.
        let mut base = two_fields();
        link_activation(&mut base, &crate::airtask::AirOptions::default());
        let groups = scramble_groups(&base);
        let hit = groups[0].find_by_name(FIELD_HIT).unwrap();
        assert!(
            names(&base, &hit.targets)
                .iter()
                .all(|n| n.ends_with(" go"))
        );
        for name in [
            "Scramble parked request",
            "Scramble parked launch",
            "Scramble parked set 1",
        ] {
            assert!(groups[0].find_by_name(name).is_none(), "{name} is gone");
        }
    }

    #[test]
    fn strafing_static_trucks_and_stores_counts_as_a_hit() {
        // Yangsu-ri has no vehicles and no entity on any block.
        let mut root = field("K-49_Yangsu-ri_AF_503");
        let report = add_scramble(&mut root, &on(false), None, 0.0).unwrap();
        assert!(dangling(&root).is_empty());
        let s = scramble(&root);
        let hooks = s.find_by_name(STATIC_HOOKS).expect("damage hooks");
        let n = hooks.children.len();
        assert!(n > 10 && n <= MAX_STATIC_HOOKS, "{n} hooks");
        assert!(report.damage_sources >= n);
        let hit = s.find_by_name(FIELD_HIT).unwrap().index.unwrap();
        for e in &hooks.children {
            let block = by_id(&root, e.property("MisObjID").unwrap().parse().unwrap());
            assert_eq!(block.block_type, "Block");
            assert_eq!(
                block.property("LinkTrId"),
                Some(e.index.unwrap().to_string().as_str())
            );
            let types: Vec<&str> = e
                .children
                .iter()
                .flat_map(|w| w.children.iter())
                .filter(|ev| ev.property("TarId") == Some(hit.to_string().as_str()))
                .filter_map(|ev| ev.property("Type"))
                .collect();
            assert_eq!(types, vec!["12", "13"]);
        }
        assert!(strip_scramble(&mut root));
        assert_eq!(
            serialize_group(&root),
            serialize_group(&field("K-49_Yangsu-ri_AF_503")),
            "strip unhooks the blocks"
        );
    }

    #[test]
    fn settings_read_back_and_rewrite_the_same_file() {
        let mut cfg = on(true);
        cfg.types = vec![
            ScrambleType {
                id: "f84e".into(),
                skill: 1,
            },
            ScrambleType {
                id: "f51d".into(),
                skill: 4,
            },
        ];
        cfg.runway = (1, 2);
        cfg.ramp = (0, 1);
        cfg.parked = (1, 2);
        cfg.alert_km = 14.0;
        cfg.over_field = false;
        cfg.cooldown_min = 45;
        cfg.waves = 2;
        cfg.patrol_min = 8;
        cfg.climb_km = 9.0;
        cfg.climb_alt_m = 3000;
        let mut root = field("K-14_Kimpo_AF_601");
        add_scramble(&mut root, &cfg, None, 0.0).unwrap();
        assert_eq!(read_scramble(&root), Some(cfg.clone()));
        let once = serialize_group(&root);
        add_scramble(&mut root, &cfg, None, 0.0).unwrap();
        assert_eq!(
            serialize_group(&root),
            once,
            "writing again replaces, not adds"
        );
        let mut parsed = parse_group_file(&once).unwrap();
        assert_eq!(read_scramble(&parsed), Some(cfg));
        assert!(strip_scramble(&mut parsed));
        assert_eq!(
            serialize_group(&parsed),
            serialize_group(&field("K-14_Kimpo_AF_601")),
            "strip leaves the field as it was"
        );
        assert_eq!(read_scramble(&parsed), None);
    }

    #[test]
    fn never_more_than_six_and_the_alert_always_has_someone() {
        let mut cfg = on(true);
        cfg.runway = (2, 2);
        cfg.ramp = (4, 4);
        cfg.parked = (4, 4);
        cfg.clamp();
        assert_eq!(cfg.total_max(), MAX_SCRAMBLE);
        assert_eq!(cfg.normal(), (6, 6), "parked gives way first");
        let mut cfg = on(true);
        cfg.runway = (0, 1);
        cfg.ramp = (0, 2);
        cfg.clamp();
        assert_eq!(cfg.normal().0, 1, "an alert never rolls nobody");
        assert_eq!(cfg.hidden_aircraft(), 3 * 2 * (1 + 2 + 3));
    }

    #[test]
    fn dprk_field_scrambles_against_nato() {
        let mut root = field("K-20_Sinmak_AF_503");
        add_scramble(&mut root, &on(false), None, 0.0).unwrap();
        assert!(dangling(&root).is_empty());
        let s = scramble(&root);
        assert_eq!(
            s.find_by_name(ALERT_ZONE)
                .unwrap()
                .property("PlaneCoalitions"),
            Some("[2]")
        );
        let p = &planes_in(&root, "Scramble ramp 1 MiG-15bis")[0];
        assert_eq!(p.property("Country"), Some("503"));
        assert_eq!(request_counts(&root), (0, 1));
    }

    fn two_fields() -> Il2Entity {
        let mut kimpo = field("K-14_Kimpo_AF_601");
        add_scramble(&mut kimpo, &on(true), None, 0.0).unwrap();
        let mut sinmak = field("K-20_Sinmak_AF_503");
        add_scramble(&mut sinmak, &on(false), None, 0.5).unwrap();
        let mut next = 1;
        let mut root = Il2Entity::new("Group");
        root.set_name("Base");
        for g in [kimpo, sinmak] {
            let (copy, _) = crate::duplicate::duplicate_template(&g, &mut next);
            root.children.push(copy);
        }
        root
    }

    #[test]
    fn without_air_tasking_scrambles_get_their_own_pool() {
        let mut root = two_fields();
        let options = crate::airtask::AirOptions {
            nato_active: 1,
            dprk_active: 1,
            ..Default::default()
        };
        let notes = link_activation(&mut root, &options);
        assert!(notes[0].contains("pool of 1 NATO and 1 DPRK"), "{notes:?}");
        assert!(dangling(&root).is_empty(), "{:?}", dangling(&root));
        let pool = root
            .find_by_name("Scramble Activation")
            .expect("scramble-only pool");
        assert!(pool.find_by_name("NATO Credit 1").is_some());
        let groups = scramble_groups(&root);
        let request = groups[0].find_by_name(ALERT_REQUEST).unwrap();
        assert_eq!(names(&root, &request.targets), vec!["Scramble NATO Gate 1"]);
        let start = root.find_by_name("Scramble NATO Start 1").unwrap();
        assert!(names(&root, &start.targets).contains(&ALERT_LAUNCH.to_string()));
        let release = groups[0].find_by_name("Scramble alert release 1").unwrap();
        assert!(
            names(&root, &release.targets)
                .iter()
                .all(|n| n.starts_with("Plan 1 Return"))
        );
        let dprk = groups[1].find_by_name(ALERT_REQUEST).unwrap();
        assert_eq!(names(&root, &dprk.targets), vec!["Scramble DPRK Gate 1"]);
    }

    fn sortie(nato: bool) -> crate::airtask::AirTaskInput {
        let def = crate::airtask::builtin_library()
            .iter()
            .find(|d| d.nato == nato)
            .unwrap();
        crate::airtask::AirTaskInput {
            label: def.name.to_string(),
            root: crate::airtask::build_sortie(def, crate::airtask::default_target(0)).unwrap(),
            weight: 1,
            duration_s: 0.0,
            runs: 1,
            spread: crate::airtask::AirSpread::Even,
            start_min: None,
            slots: Vec::new(),
        }
    }

    #[test]
    fn air_tasking_sorties_and_scrambles_share_active_at_once() {
        let mut root = two_fields();
        let options = crate::airtask::AirOptions {
            launch_while_active: true,
            nato_active: 2,
            dprk_active: 1,
            ..Default::default()
        };
        let counts = request_counts(&root);
        assert_eq!(counts, (1, 1));
        let mut next = root.max_index() + 1;
        let plans: Vec<_> = [sortie(true), sortie(false)]
            .into_iter()
            .map(|mut p| {
                let (copy, _) = crate::duplicate::duplicate_template(&p.root, &mut next);
                p.root = copy;
                p
            })
            .collect();
        let air = crate::airtask::link_air_task_with(&plans, &options, counts).unwrap();
        root.children.push(air);
        let notes = link_activation(&mut root, &options);
        assert_eq!(notes, vec!["Scrambles share Air Tasking's Active at once."]);
        assert!(root.find_by_name("Scramble Activation").is_none());
        assert!(dangling(&root).is_empty(), "{:?}", dangling(&root));
        let logic = root.find_by_name("Air Tasking Logic").unwrap();
        // Two NATO credits for one sortie and one scramble alert.
        assert!(logic.find_by_name("NATO Credit 2").is_some());
        assert!(
            logic.find_by_name("DPRK Credit 2").is_none(),
            "DPRK keeps one"
        );
        let gate = logic.find_by_name("Scramble NATO Gate 1").unwrap();
        let entry = names(&root, &gate.targets);
        assert!(entry.iter().any(|n| n == "NATO Credit 1"), "{entry:?}");
        let groups = scramble_groups(&root);
        let request = groups[0].find_by_name(ALERT_REQUEST).unwrap();
        let ask = logic.find_by_name("Scramble NATO Ask 1").unwrap();
        assert_eq!(request.targets, vec![ask.index.unwrap()]);
        let release = groups[0].find_by_name("Scramble alert release 2").unwrap();
        assert!(
            names(&root, &release.targets)
                .iter()
                .any(|n| n == "Plan 3 Return 1")
        );
    }

    /// Air Tasking with the two fields' scrambles and `plans` NATO sorties
    /// starting at the given minutes; returns the linked root.
    fn linked(options: &crate::airtask::AirOptions, starts: &[u32]) -> Il2Entity {
        let mut root = two_fields();
        let counts = request_counts(&root);
        let mut next = root.max_index() + 1;
        let plans: Vec<_> = starts
            .iter()
            .map(|&m| {
                let mut plan = sortie(true);
                plan.start_min = Some(m);
                let (copy, _) = crate::duplicate::duplicate_template(&plan.root, &mut next);
                plan.root = copy;
                plan
            })
            .collect();
        let air = crate::airtask::link_air_task_with(&plans, options, counts).unwrap();
        root.children.push(air);
        link_activation(&mut root, options);
        assert!(dangling(&root).is_empty(), "{:?}", dangling(&root));
        root
    }

    #[test]
    fn scrambles_only_fly_between_timed_launches() {
        use crate::airtask::logic_sim::{Off, Sim};
        for while_active in [false, true] {
            let options = crate::airtask::AirOptions {
                launch_while_active: while_active,
                nato_active: 2,
                dprk_active: 2,
                ..Default::default()
            };
            // One NATO sortie on the dot at 21:00. A scramble holds its
            // slot 900 s, so scrambles close at 1260 - 900 - 30 = 330 s.
            let root = linked(&options, &[21]);
            let logic = root.find_by_name("Air Tasking Logic").unwrap().clone();
            let quiet = logic.find_by_name("Scramble Quiet 1").unwrap();
            assert_eq!(quiet.property("Time"), Some("330.0"));
            let free = logic
                .find_by_name("Scramble Free 1")
                .unwrap()
                .index
                .unwrap();
            let mut end_targets = Vec::new();
            root.for_each(&mut |e| {
                if e.targets.contains(&free) {
                    end_targets = e.targets.clone();
                }
            });
            assert!(!end_targets.is_empty(), "the sortie's end frees scrambles");
            for off in [Off::Pause, Off::Cancel] {
                // Early: nothing due for a while, the scramble flies.
                let mut sim = Sim::new(&logic, off, false);
                sim.pulse(sim.id("Air Tasking Mission Begin"));
                sim.run(100.0);
                sim.pulse(sim.id("Scramble DPRK Ask 1"));
                sim.run(200.0);
                assert_eq!(
                    sim.fired("Scramble DPRK Start 1"),
                    1,
                    "{while_active} {off:?}"
                );

                // Inside the quiet spell before the mark: held back, and the
                // sortie still launches on time.
                let mut sim = Sim::new(&logic, off, false);
                sim.pulse(sim.id("Air Tasking Mission Begin"));
                sim.run(340.0);
                sim.pulse(sim.id("Scramble DPRK Ask 1"));
                sim.run(1_300.0);
                assert_eq!(sim.fired("Scramble DPRK Start 1"), 0);
                assert_eq!(sim.fired("Plan 1 Start"), 1);
                // The sortie is out: still held after the quiet spell ends.
                sim.pulse(sim.id("Scramble DPRK Ask 1"));
                sim.run(1_350.0);
                assert_eq!(sim.fired("Scramble DPRK Start 1"), 0);
                // Its end (everything the sortie's end timer pulses in the
                // logic) frees the field.
                for id in &end_targets {
                    sim.pulse(*id);
                }
                sim.run(1_360.0);
                sim.pulse(sim.id("Scramble DPRK Ask 1"));
                sim.run(1_370.0);
                assert_eq!(
                    sim.fired("Scramble DPRK Start 1"),
                    1,
                    "{while_active} {off:?}"
                );
            }
        }
    }

    #[test]
    fn a_dot_launches_only_its_slots() {
        use crate::airtask::logic_sim::{Off, Sim};
        for (slots, want) in [(0u32, 3usize), (1, 1), (2, 2), (3, 3)] {
            let options = crate::airtask::AirOptions {
                launch_while_active: true,
                nato_active: 3,
                dprk_active: 1,
                dot_slots: slots,
                ..Default::default()
            };
            let root = linked(&options, &[1, 1, 1]);
            let logic = root.find_by_name("Air Tasking Logic").unwrap().clone();
            let mut sim = Sim::new(&logic, Off::Pause, false);
            sim.pulse(sim.id("Air Tasking Mission Begin"));
            sim.run(1_000.0);
            let started: Vec<f64> = (1..=3)
                .filter_map(|k| {
                    let id = sim.id(&format!("Plan {k} Start"));
                    sim.log.iter().find(|(_, i)| *i == id).map(|(t, _)| *t)
                })
                .collect();
            assert_eq!(started.len(), want, "slots {slots}");
            let mut sorted = started.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
            for pair in sorted.windows(2) {
                assert!(pair[1] - pair[0] >= 29.0, "slots {slots}: {sorted:?}");
            }
        }
    }

    #[test]
    fn a_scramble_gives_back_only_its_own_credit() {
        use crate::airtask::logic_sim::{Off, Sim};
        for active in [1u32, 2, 3] {
            let mut root = two_fields();
            let options = crate::airtask::AirOptions {
                launch_while_active: true,
                nato_active: active,
                dprk_active: 1,
                ..Default::default()
            };
            let counts = request_counts(&root);
            let mut next = root.max_index() + 1;
            let plans: Vec<_> = (0..5)
                .map(|k| {
                    let mut plan = sortie(true);
                    plan.start_min = Some(1 + k * 20);
                    let (copy, _) = crate::duplicate::duplicate_template(&plan.root, &mut next);
                    plan.root = copy;
                    plan
                })
                .collect();
            let air = crate::airtask::link_air_task_with(&plans, &options, counts).unwrap();
            root.children.push(air);
            link_activation(&mut root, &options);
            let logic = root.find_by_name("Air Tasking Logic").unwrap().clone();
            let groups = scramble_groups(&root);
            let release = groups[0].find_by_name("Scramble alert release 1").unwrap();
            for (off, newest) in [
                (Off::Pause, false),
                (Off::Pause, true),
                (Off::Cancel, false),
                (Off::Cancel, true),
            ] {
                let mut sim = Sim::new(&logic, off, newest);
                sim.pulse(sim.id("Air Tasking Mission Begin"));
                sim.run(300.0);
                sim.pulse(sim.id("Scramble NATO Gate 1"));
                sim.run(900.0);
                let flew = sim.fired("Scramble NATO Start 1");
                assert_eq!(flew, usize::from(active > 1), "cap {active}");
                // Home, and the release comes twice.
                for at in [905.0, 910.0] {
                    for id in &release.targets {
                        sim.pulse(*id);
                    }
                    sim.run(at);
                }
                // No sortie ever ends, so only `active` of them may be up.
                sim.run(10_000.0);
                let up = (1..=5)
                    .filter(|k| sim.fired(&format!("Plan {k} Start")) > 0)
                    .count();
                assert_eq!(up, active as usize, "cap {active} {off:?} newest={newest}");
            }
        }
    }

    #[test]
    fn one_launch_at_a_time_holds_scrambles_too() {
        let mut root = two_fields();
        let options = crate::airtask::AirOptions::default();
        assert!(!options.launch_while_active);
        let counts = request_counts(&root);
        let mut next = root.max_index() + 1;
        let mut plan = sortie(true);
        let (copy, _) = crate::duplicate::duplicate_template(&plan.root, &mut next);
        plan.root = copy;
        let air = crate::airtask::link_air_task_with(&[plan], &options, counts).unwrap();
        root.children.push(air);
        link_activation(&mut root, &options);
        assert!(dangling(&root).is_empty());
        let logic = root.find_by_name("Air Tasking Logic").unwrap();
        let hold = logic.find_by_name("Hold Launches").unwrap();
        let gate = logic.find_by_name("Scramble DPRK Gate 1").unwrap();
        assert!(
            hold.targets.contains(&gate.index.unwrap()),
            "a sortie out holds scrambles"
        );
        assert!(
            names(&root, &gate.targets)
                .iter()
                .any(|n| n == "Hold Launches")
        );
        let groups = scramble_groups(&root);
        let release = groups[1].find_by_name("Scramble alert release 1").unwrap();
        assert_eq!(names(&root, &release.targets), vec!["Release Launches"]);
    }

    #[test]
    fn ramp_aircraft_never_wait_between_the_spawn_and_the_runway() {
        let dir = format!("{}/assets/airfields", env!("CARGO_MANIFEST_DIR"));
        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "Group") {
                continue;
            }
            let Ok(root) = parse_group_file(&std::fs::read_to_string(&path).unwrap()) else {
                continue;
            };
            let Ok(layout) = taxi_layout(&root, None) else {
                continue;
            };
            let d = &layout.nodes[layout.depart];
            let f = &layout.nodes[layout.far];
            let len = (f.x - d.x).hypot(f.z - d.z);
            let off =
                |x: f64, z: f64| ((f.x - d.x) * (z - d.z) - (f.z - d.z) * (x - d.x)).abs() / len;
            let hs = &layout.nodes[layout.hold_short];
            for s in ramp_spots(&layout, 4) {
                assert!(
                    off(s.x, s.z) >= off(hs.x, hs.z) - RAMP_LINE_SLACK_M,
                    "{}: ramp spot {:.0} m off the centerline, spawn {:.0} m",
                    path.display(),
                    off(s.x, s.z),
                    off(hs.x, hs.z)
                );
                checked += 1;
            }
        }
        assert!(checked > 100, "only {checked} ramp spots checked");
    }

    #[test]
    fn preview_matches_what_is_written() {
        let root = field("K-14_Kimpo_AF_601");
        let cfg = on(true);
        let p = preview(&root, &cfg, None).unwrap();
        assert_eq!(p.spots.iter().filter(|s| s.0 == "runway").count(), 1);
        assert_eq!(p.spots.iter().filter(|s| s.0 == "ramp").count(), 2);
        assert_eq!(p.spots.iter().filter(|s| s.0 == "parked").count(), 9);
        let mut written = root.clone();
        add_scramble(&mut written, &cfg, None, 0.0).unwrap();
        let ramp = planes_in(&written, "Scramble ramp 1 F-86A-5");
        let first = p.spots.iter().find(|s| s.0 == "ramp").unwrap();
        let (x, z) = xz(&ramp[0]);
        assert!((first.2 - x).abs() < 0.01 && (first.3 - z).abs() < 0.01);
        // Links are listed on one node only; every one is drawn.
        let layout = taxi_layout(&root, None).unwrap();
        let links: usize = layout.nodes.iter().map(|n| n.links.len()).sum();
        assert_eq!(p.taxi.len(), links);
    }
}

#[cfg(test)]
mod samples {
    use super::*;

    /// `SCRAMBLE_SAMPLE_OUT=<dir> cargo test write_scramble_samples -- --ignored`
    /// writes Kimpo (NATO) and Sinmak (DPRK) with a player field spawn at the
    /// hold-short and the default scramble, the way a base map places them.
    #[test]
    #[ignore]
    fn write_scramble_samples() {
        let Ok(out) = std::env::var("SCRAMBLE_SAMPLE_OUT") else {
            return;
        };
        let assets = format!("{}/assets/airfields", env!("CARGO_MANIFEST_DIR"));
        for (src, name, nato, plane, country) in [
            (
                "K-14_Kimpo_AF_601",
                "K14_Kimpo_Scramble",
                true,
                "f86a5",
                601,
            ),
            (
                "K-20_Sinmak_AF_503",
                "K20_Sinmak_Scramble",
                false,
                "mig15bis",
                503,
            ),
        ] {
            let text = std::fs::read_to_string(format!("{assets}/{src}.Group")).unwrap();
            let mut root = crate::parser::parse_group_file(&text).unwrap();
            let mut spawn = crate::airstart::default_plane(plane);
            spawn.altitude_m = 0;
            crate::harvest::place_field_spawn(&mut root, &[spawn], None, Some(country)).unwrap();
            let cfg = ScrambleConfig {
                enabled: true,
                ..ScrambleConfig::new(nato)
            };
            let report = add_scramble(&mut root, &cfg, None, 0.0).unwrap();
            root.set_name(name);
            std::fs::write(
                format!("{out}/{name}.Group"),
                crate::serialize::serialize_group(&root),
            )
            .unwrap();
            for ext in crate::locale::LANG_EXTS {
                let side = format!("{assets}/{src}.{ext}");
                if std::path::Path::new(&side).exists() {
                    std::fs::copy(&side, format!("{out}/{name}.{ext}")).unwrap();
                }
            }
            println!("{name}: {report:?}");
        }
    }
}
