//! airtask.rs — Air Tasking: a sortie library, one permutation, then the clock
//!
//! Sorties come from the 1950 library (aircraft, side, size) or from a strike
//! group the user already built. Each library flight is generated with
//! Template Builder's current strike package (`generate_template` after
//! `apply_mission_package`), so Zone IN, Time on Target proximity, FAILSAFE
//! IP, FAILSAFE WP2, WP 2 Prox, and MISSION END are the current graph.
//! The 1950 `.Group` files are not copied: that older emitter does not build
//! this package, and a two-flight Il-10 file becomes one flight here.
//!
//! Mission Begin (two or more sorties) runs a skip-chain once. Each stage
//! claims one sortie that has not been claimed yet, so the order is a full
//! permutation, not a rotated list. Only that first sortie's Zone IN is
//! opened, and only after the clock. Each MISSION END opens the next claimed
//! sortie and no other. PACKAGE WINDOW (3 hours) stops the relays and cleans
//! up the live plan without starting another.
//!
//! The fork's clock, quiet slots, zone chance, per-side budget, and on-station
//! extension are in the graph. The fork's player-count areas are not: a timer
//! launch starts the flight itself, and a zone launch arms the template's own
//! Zone IN only until the next mark. Defaults spawn: no wait, no quiet slot,
//! zone chance 100, budget 1, no extension, 180 minute window.
//!
//! The fork's mission-log replay window is not ported. It reads a server log
//! against that fork's probe names. `Trace` records this chain instead.
//!
//! ## Public API
//! * `builtin_library` / `build_sortie` — library data through the strike builder
//! * `AirOptions` — clock, zone chance, budget, extension, mission window
//! * `inspect_air_plan` / `link_air_task` — queue built groups
//!
//! ## Used by
//! * ui.rs — Air Tasking tab and the Map dock's Air Tasking section

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::ast::Il2Entity;
use crate::duplicate::duplicate_template;
use crate::template::{
    FlightRole, MissionPackage, TemplateOptions, ZoneCoalition, append_seat, apply_mission_package,
    bundled_catalog, center_cap_on, generate_template,
};

const LOGIC_GROUP: &str = "Air Tasking Logic";
/// The base map section that holds the sorties, one group each.
pub(crate) const PACKAGE_GROUP: &str = "Air Tasking";
/// The base map section that counts kills from every other one.
const OBJECTIVES_GROUP: &str = "Objectives";
const BEGIN_NAME: &str = "Air Tasking Mission Begin";
pub const WINDOW_NAME: &str = "PACKAGE WINDOW";
pub const CLOCK_FIRST: &str = "Clock First";
pub const QUIET_SLOT: &str = "Quiet Slot";
pub const ZONE_CHANCE: &str = "Zone Chance";
pub const FORCE_HOT: &str = "Force Hot";
pub const COLD_HOLD: &str = "Cold Hold";
pub const EXTEND_WORD: &str = "Extend";
pub const TRACE_NAME: &str = "Trace";
/// Seconds between two timer launches. Marks that would spawn closer than
/// this are pushed back so the game loads one flight before the next.
pub const LAUNCH_GAP_S: f64 = 30.0;
/// Minutes before a new sortie's first mark.
pub const DEFAULT_START_MIN: u32 = 1;
/// Default time slot: 18 slots in a 3 hour mission.
pub const DEFAULT_SLOT_MIN: u32 = 10;
/// Desc on a timer-mode `Plan N Start`: the start minute asked for that sortie.
const START_DESC_KEY: &str = "start=";
/// On `Plan n Start` after the start: every slot of that sortie, `slots=2,7`.
const SLOTS_DESC_KEY: &str = "slots=";
/// On `Plan n Start`: the sortie's Preference (1–10) when not 5.
const PREF_DESC_KEY: &str = "pref=";
const STOP_NAME: &str = "Stop Advances";
const DISARM_START: &str = "Disarm At Start";
/// Name stem of the proxy plans airbase scrambles take credits through.
const SCRAMBLE_PROXY: &str = "Scramble";
const SCRAMBLE_GROUP: &str = "Scramble Activation";
/// How long a scramble keeps the field busy before its slot is handed back,
/// when the field is not known yet (`scramble::link_activation` sets the
/// real one): the default 10 min patrol plus the 5 min slack.
pub const SCRAMBLE_HOLD_S: f64 = 900.0;
/// Desc key on `Scramble Quiet n`: the mark it keeps scrambles away from.
const QUIET_MARK_KEY: &str = "mark=";
/// Desc key on `Scramble Quiet n`: slot length in seconds (0 = no slots).
const QUIET_SLOT_KEY: &str = "slot=";

/// What has to be true for the first sortie to spawn on a fresh scenario.
pub const FIRING_HINT: &str = "On a timer only, each sortie keeps its own marks and its own number of firings. Generate builds that many flights on that path, and each mark spawns one of them with no check zone. A mark that arrives while that sortie is still out is missed, not moved later, until the sortie finishes or is destroyed. Launch while a sortie is out lets each side keep its own number up. Active at once starts at one NATO and one DPRK. On a timer with a check zone, the mark opens the area and a player there starts the sortie. The gold bar is how long the route on the map takes at the set speed. 180 minutes is 3 hours. Each sortie has its own start, 1 minute in unless you change it. Two sorties never spawn in the same moment: a mark that lands within 30 s of another one waits until 30 s have passed, so the game loads one flight before the next. With these settings left as they are, one sortie is out at a time.";

/// How a pool entry is allowed to start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AirTrigger {
    /// The mark starts the flight. Nobody has to be in the area.
    Clock,
    /// The mark arms the template Zone IN until the next mark.
    Zone,
}

impl AirTrigger {
    pub const ALL: [AirTrigger; 2] = [AirTrigger::Clock, AirTrigger::Zone];

    pub fn label(self) -> &'static str {
        match self {
            AirTrigger::Clock => "On a timer only",
            AirTrigger::Zone => "On a timer with check zone trigger",
        }
    }
}

/// Where the launch marks sit inside the mission window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AirSpread {
    #[default]
    Even,
    Front,
    Middle,
    End,
}

impl AirSpread {
    pub const ALL: [AirSpread; 4] = [
        AirSpread::Even,
        AirSpread::Front,
        AirSpread::Middle,
        AirSpread::End,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AirSpread::Even => "Even",
            AirSpread::Front => "Front",
            AirSpread::Middle => "Middle",
            AirSpread::End => "End",
        }
    }
}

impl Default for AirTrigger {
    fn default() -> Self {
        AirTrigger::Clock
    }
}

/// Clock, zone chance, budget, extension, and the mission window.
///
/// Defaults spawn the first sortie as soon as the mission starts. The fork
/// waited 10 minutes, skipped 20% of slots, and rolled a 50% zone chance.
/// Those values are legal here; they are not the default. The window is 180
/// minutes. A test mission can set it to 5–10.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AirOptions {
    pub trigger: AirTrigger,
    pub first_delay_min: u32,
    pub period_min: u32,
    pub quiet_pct: u32,
    pub zone_chance_pct: u32,
    pub budget: u32,
    /// Timer mode, once launches are allowed while a sortie is out.
    /// How many NATO flights can be airborne together.
    pub nato_active: u32,
    /// How many DPRK flights can be airborne together.
    pub dprk_active: u32,
    pub extension_min: u32,
    /// Package length. 180 is a 3 hour mission. 5–10 is a short test. 360 is the long end.
    pub window_min: u32,
    /// How many launch marks to spread across the window. 0 fills every mark that fits.
    pub launches: u32,
    /// Even uses the wait and the minutes between. The others pack the marks into that part of the window.
    pub spread: AirSpread,
    /// When set, a later mark can start another sortie that is not already out.
    pub launch_while_active: bool,
    /// Check-zone mode. 0 keeps the area open until the next mark. A shorter value closes it sooner.
    pub zone_open_min: u32,
    /// Timer mode: how many of the missions set to the same time (one dot on
    /// the timeline) may launch from it, [`LAUNCH_GAP_S`] apart. 0 = all of
    /// them. Fewer than the dot holds draws them by Preference in game.
    pub dot_slots: u32,
    /// Timer mode: NATO and DPRK missions share the same dots (one draw for
    /// both sides) instead of each side having its own.
    pub dots_shared: bool,
    /// Timer mode: length of one time slot on the timeline, minutes. A
    /// sortie placed in a slot launches at its start.
    pub slot_min: u32,
    /// Timer mode: launches per side allowed from a given time slot,
    /// `(slot, launches)`, overriding `dot_slots` there. 0 = all of them.
    pub slot_caps: Vec<(u32, u32)>,
    /// Timer mode: strictly one package in the air at a time, both sides
    /// together (the single launch lock), instead of Active at Once per side.
    pub one_at_a_time: bool,
}

impl AirOptions {
    /// The options Generate writes. On a timer the slot timeline is the
    /// only plan: each side keeps its own Active at Once, and every sortie
    /// placed in a slot launches (no draw).
    pub fn for_generate(&self) -> AirOptions {
        let mut o = self.clone();
        if o.trigger == AirTrigger::Clock {
            o.launch_while_active = !o.one_at_a_time;
            o.dots_shared = false;
        }
        o
    }

    /// Launches per side from the slot that holds `secs` (0 = all).
    pub fn launches_at(&self, secs: f64) -> u32 {
        let slot = (secs / slot_len_secs(self)).floor().max(0.0) as u32;
        self.launches_in_slot(slot)
    }

    /// Launches per side from `slot`: its own setting, else the default.
    pub fn launches_in_slot(&self, slot: u32) -> u32 {
        self.slot_caps
            .iter()
            .find(|(s, _)| *s == slot)
            .map_or(self.dot_slots, |(_, n)| *n)
    }

    /// Set how many launch per side from `slot`; the default clears it.
    pub fn set_launches_in_slot(&mut self, slot: u32, launches: u32) {
        self.slot_caps.retain(|(s, _)| *s != slot);
        if launches != self.dot_slots {
            self.slot_caps.push((slot, launches));
            self.slot_caps.sort_unstable();
        }
    }

    /// Seconds until PACKAGE WINDOW stops the clock and closes zone plans.
    pub fn window_secs(&self) -> f64 {
        f64::from(self.window_min.clamp(5, 360)) * 60.0
    }

    /// How long a check zone stays open after its mark. 0 means until the next mark.
    pub fn zone_open_secs(&self) -> f64 {
        let period = f64::from(self.period_min.max(1)) * 60.0;
        if self.zone_open_min == 0 {
            period
        } else {
            f64::from(self.zone_open_min.min(self.period_min.max(1))) * 60.0
        }
    }
}

/// How many marks fit after the first wait, stepping by the minutes between, inside the window.
pub fn marks_that_fit(options: &AirOptions) -> u32 {
    let window = options.window_secs();
    let start = f64::from(options.first_delay_min) * 60.0;
    let period = f64::from(options.period_min.max(1)) * 60.0;
    if start >= window || period <= 0.0 {
        return 1;
    }
    let mut n = 0u32;
    let mut t = start;
    while t < window && n < 48 {
        n += 1;
        t += period;
    }
    n.max(1)
}

/// Launch marks actually drawn. A stored 0 means every mark that fits.
pub fn launch_count(options: &AirOptions) -> u32 {
    let cap = marks_that_fit(options);
    if options.launches == 0 {
        cap
    } else {
        options.launches.clamp(1, cap)
    }
}

/// Seconds from mission start for each launch mark.
///
/// Even spacing matches the wait and the minutes between. Front, middle, and
/// end pack that same count into that part of the window.
pub fn schedule_secs(options: &AirOptions) -> Vec<f64> {
    let cap = marks_that_fit(options);
    let count = launch_count(options);
    let start = f64::from(options.first_delay_min) * 60.0;
    let period = f64::from(options.period_min.max(1)) * 60.0;
    let end = start + f64::from(cap.saturating_sub(1)) * period;
    if count <= 1 {
        let t = match options.spread {
            AirSpread::End => end,
            AirSpread::Middle => start + (end - start) * 0.5,
            AirSpread::Even | AirSpread::Front => start,
        };
        return vec![t];
    }
    let span = (end - start).max(0.0);
    let (from, to) = match options.spread {
        AirSpread::Even => (0.0, 1.0),
        AirSpread::Front => (0.0, 0.5),
        AirSpread::Middle => (0.25, 0.75),
        AirSpread::End => (0.5, 1.0),
    };
    (0..count)
        .map(|i| {
            let u = i as f64 / f64::from(count - 1);
            start + span * (from + (to - from) * u)
        })
        .collect()
}

/// Route seconds at a waypoint speed in km/h. Distance is meters.
pub fn flight_secs(meters: f64, speed_kmh: f64) -> f64 {
    let speed = if speed_kmh < 1.0 { 100.0 } else { speed_kmh };
    if meters <= 0.0 {
        0.0
    } else {
        meters / (speed * 1000.0 / 3600.0)
    }
}

/// The sortie that owns this mark when only one flight estimate covers it.
/// None means the mark is a draw: several sorties overlap, or none do.
pub fn exclusive_plan(mark: f64, first: f64, durations: &[f64]) -> Option<usize> {
    if durations.iter().all(|d| *d <= 0.0) {
        return None;
    }
    let mut hit = Vec::new();
    for (i, duration) in durations.iter().enumerate() {
        if *duration > 0.0 && mark + 0.01 >= first && mark < first + duration {
            hit.push(i);
        }
    }
    if hit.len() == 1 { Some(hit[0]) } else { None }
}

impl Default for AirOptions {
    fn default() -> Self {
        Self {
            trigger: AirTrigger::Clock,
            first_delay_min: DEFAULT_START_MIN,
            period_min: 20,
            quiet_pct: 0,
            zone_chance_pct: 100,
            budget: 1,
            nato_active: 1,
            dprk_active: 1,
            extension_min: 0,
            window_min: 180,
            launches: 0,
            spread: AirSpread::Even,
            launch_while_active: false,
            zone_open_min: 0,
            dot_slots: 0,
            dots_shared: false,
            slot_min: DEFAULT_SLOT_MIN,
            slot_caps: Vec::new(),
            one_at_a_time: false,
        }
    }
}

fn options_desc(options: &AirOptions) -> String {
    let trigger = match options.trigger {
        AirTrigger::Clock => "clock",
        AirTrigger::Zone => "zone",
    };
    let spread = match options.spread {
        AirSpread::Even => "even",
        AirSpread::Front => "front",
        AirSpread::Middle => "middle",
        AirSpread::End => "end",
    };
    format!(
        "\"Options trigger={trigger} window={} delay={} period={} quiet={} chance={} budget={} nato={} dprk={} extend={} launches={} spread={spread} while={} zoneopen={}{}\"",
        options.window_min,
        options.first_delay_min,
        options.period_min,
        options.quiet_pct,
        options.zone_chance_pct,
        options.budget,
        options.nato_active,
        options.dprk_active,
        options.extension_min,
        options.launches,
        u32::from(options.launch_while_active),
        options.zone_open_min,
        slots_part(
            options.dot_slots,
            options.dots_shared,
            options.slot_min,
            &options.slot_caps,
            options.one_at_a_time,
        ),
    )
}

/// `slots=N` and `shared=1` for the Desc, left off at their defaults so
/// older outputs keep their text.
fn slots_part(slots: u32, shared: bool, slot_min: u32, caps: &[(u32, u32)], one: bool) -> String {
    let mut out = String::new();
    if one {
        out.push_str(" one=1");
    }
    if !caps.is_empty() {
        let list: Vec<String> = caps.iter().map(|(s, n)| format!("{s}:{n}")).collect();
        out.push_str(&format!(" caps={}", list.join(",")));
    }
    if slot_min != DEFAULT_SLOT_MIN {
        out.push_str(&format!(" slot={slot_min}"));
    }
    if slots > 0 {
        out.push_str(&format!(" slots={slots}"));
    }
    if shared {
        out.push_str(" shared=1");
    }
    out
}

/// Which side each sortie draws with: its own (`nato`), or one side for
/// all when [`AirOptions::dots_shared`] is set.
pub fn dot_sides(options: &AirOptions, nato: &[bool]) -> Vec<bool> {
    if options.dots_shared {
        vec![true; nato.len()]
    } else {
        nato.to_vec()
    }
}

/// Launch settings written into Air Tasking. A stamped Desc is exact. An older
/// file is read from the timers that setting produced.
pub fn recall_air_options(root: &Il2Entity) -> Option<AirOptions> {
    let logic = root.find_by_name(LOGIC_GROUP)?;
    let desc = logic.property("Desc").unwrap_or("").trim_matches('"');
    if let Some(options) = options_from_desc(desc) {
        return Some(options);
    }
    Some(infer_air_options(logic))
}

fn options_from_desc(desc: &str) -> Option<AirOptions> {
    let rest = desc.strip_prefix("Options ")?;
    let mut options = AirOptions::default();
    for part in rest.split_whitespace() {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        match key {
            "trigger" => {
                options.trigger = if value == "zone" {
                    AirTrigger::Zone
                } else {
                    AirTrigger::Clock
                };
            }
            "window" => options.window_min = value.parse().unwrap_or(options.window_min),
            "delay" => options.first_delay_min = value.parse().unwrap_or(options.first_delay_min),
            "period" => options.period_min = value.parse().unwrap_or(options.period_min),
            "quiet" => options.quiet_pct = value.parse().unwrap_or(options.quiet_pct),
            "chance" => options.zone_chance_pct = value.parse().unwrap_or(options.zone_chance_pct),
            "budget" => options.budget = value.parse().unwrap_or(options.budget),
            "nato" => options.nato_active = value.parse().unwrap_or(options.nato_active),
            "dprk" => options.dprk_active = value.parse().unwrap_or(options.dprk_active),
            "extend" => options.extension_min = value.parse().unwrap_or(options.extension_min),
            "launches" => options.launches = value.parse().unwrap_or(options.launches),
            "spread" => {
                options.spread = match value {
                    "front" => AirSpread::Front,
                    "middle" => AirSpread::Middle,
                    "end" => AirSpread::End,
                    _ => AirSpread::Even,
                };
            }
            "while" => options.launch_while_active = value != "0",
            "zoneopen" => options.zone_open_min = value.parse().unwrap_or(options.zone_open_min),
            "slots" => options.dot_slots = value.parse().unwrap_or(options.dot_slots),
            "shared" => options.dots_shared = value != "0",
            "slot" => options.slot_min = value.parse().unwrap_or(options.slot_min),
            "one" => options.one_at_a_time = value != "0",
            "caps" => {
                options.slot_caps = value
                    .split(',')
                    .filter_map(|pair| {
                        let (s, n) = pair.split_once(':')?;
                        Some((s.parse().ok()?, n.parse().ok()?))
                    })
                    .collect();
            }
            _ => {}
        }
    }
    Some(options)
}

fn infer_air_options(logic: &Il2Entity) -> AirOptions {
    let mut options = AirOptions::default();
    if let Some(window) = timer_minutes(logic, WINDOW_NAME) {
        options.window_min = window.clamp(5, 360);
    }
    if logic.find_by_name("Mark 1").is_some() {
        options.trigger = AirTrigger::Clock;
        if let Some(quiet) = random_named(logic, "Quiet Slot") {
            options.quiet_pct = quiet.min(100);
        }
        if let Some(chance) = random_named(logic, "Zone Chance") {
            options.zone_chance_pct = chance.min(100);
        }
        let nato = count_prefix(logic, "NATO Credit ");
        let dprk = count_prefix(logic, "DPRK Credit ");
        if nato > 0 || dprk > 0 {
            options.launch_while_active = true;
            options.nato_active = nato.max(1);
            options.dprk_active = dprk.max(1);
        }
        let mut marks = Vec::new();
        logic.for_each(&mut |entity| {
            if entity.block_type != "MCU_Timer" {
                return;
            }
            let Some(rest) = entity.name().and_then(|name| name.strip_prefix("Mark ")) else {
                return;
            };
            let Ok(n) = rest.parse::<u32>() else {
                return;
            };
            let Some(secs) = entity
                .property("Time")
                .and_then(|time| time.parse::<f64>().ok())
            else {
                return;
            };
            marks.push((n, secs));
        });
        marks.sort_by_key(|(n, _)| *n);
        if let Some((_, secs)) = marks.first() {
            options.first_delay_min = (*secs / 60.0).round() as u32;
        }
        if marks.len() >= 2 {
            let gap = ((marks[1].1 - marks[0].1) / 60.0).round() as u32;
            options.period_min = gap.max(1);
        }
        return options;
    }
    if logic.find_by_name(CLOCK_FIRST).is_some() {
        options.trigger = AirTrigger::Zone;
        if let Some(delay) = timer_minutes(logic, CLOCK_FIRST) {
            options.first_delay_min = delay;
        }
        if let Some(period) = timer_minutes(logic, "Period") {
            options.period_min = period.max(1);
        }
        if let Some(quiet) = random_named(logic, QUIET_SLOT) {
            options.quiet_pct = quiet.min(100);
        }
        if let Some(chance) = random_named(logic, ZONE_CHANCE) {
            options.zone_chance_pct = chance.min(100);
        }
        if let Some(budget) = counter_named(logic, "NATO Budget") {
            options.budget = budget.max(1);
        }
        if let Some(extend) = timer_minutes(logic, "Plan 1 Extend") {
            options.extension_min = extend;
        }
        if let Some(open) = timer_seconds(logic, "Plan 1 Zone Window") {
            let period_s = f64::from(options.period_min.max(1)) * 60.0;
            options.zone_open_min = if (open - period_s).abs() < 1.0 {
                0
            } else {
                (open / 60.0).round() as u32
            };
        }
    }
    options
}

fn timer_minutes(root: &Il2Entity, name: &str) -> Option<u32> {
    timer_seconds(root, name).map(|secs| (secs / 60.0).round() as u32)
}

fn timer_seconds(root: &Il2Entity, name: &str) -> Option<f64> {
    root.find_by_name(name)
        .filter(|entity| entity.block_type == "MCU_Timer")
        .and_then(|entity| entity.property("Time"))
        .and_then(|time| time.parse().ok())
}

fn random_named(root: &Il2Entity, name: &str) -> Option<u32> {
    let mut found = None;
    root.for_each(&mut |entity| {
        if found.is_some() || entity.block_type != "MCU_Timer" {
            return;
        }
        let Some(label) = entity.name() else {
            return;
        };
        if label == name || label.strip_prefix(name).is_some_and(|rest| rest.starts_with(' ')) {
            found = entity.property("Random").and_then(|value| value.parse().ok());
        }
    });
    found
}

fn counter_named(root: &Il2Entity, name: &str) -> Option<u32> {
    root.find_by_name(name)
        .filter(|entity| entity.block_type == "MCU_Counter")
        .and_then(|entity| entity.property("Counter"))
        .and_then(|value| value.parse().ok())
}

fn count_prefix(root: &Il2Entity, prefix: &str) -> u32 {
    let mut n = 0u32;
    root.for_each(&mut |entity| {
        if entity
            .name()
            .is_some_and(|name| name.starts_with(prefix) && name[prefix.len()..].parse::<u32>().is_ok())
        {
            n += 1;
        }
    });
    n
}

/// One historical sortie. The flight is built by the current strike template,
/// not by the 1950 file this name comes from.
#[derive(Clone, Debug)]
pub struct SortieDef {
    pub id: &'static str,
    pub name: &'static str,
    pub side: &'static str,
    pub script_part: &'static str,
    /// Aircraft in one flight (one box for heavy bombers).
    pub ships: u32,
    /// Flights in the package, each with its own lead and route. Heavy
    /// bombers stack them like the developers' Black Thursday raid.
    pub boxes: u32,
    pub country: i32,
    pub skill: i32,
    pub nato: bool,
}

impl SortieDef {
    /// Heavy bombers only fly the strike; there is no B-29 sweep.
    pub fn strike_only(&self) -> bool {
        crate::template::is_heavy_bomber(self.script_part)
    }
}

/// How far each box of a heavy raid flies below
/// [`crate::template::HEAVY_STRIKE_ALTITUDE_M`], in the order of
/// [`crate::template::BLACK_THURSDAY_BOXES`] (lead, left, right, slot). The
/// developers' Black Thursday stack is 7000 / 7500 / 6500 / 6000 m; here
/// the top box flies at the strike height, so the lead box is 500 m lower
/// and the others keep the 500 m steps. The steps keep a box clear of the
/// bombs from the box ahead of it and keep the boxes apart where their
/// routes meet at the target.
pub const HEAVY_BOX_BELOW: [f32; 4] = [500.0, 0.0, 1_000.0, 1_500.0];

/// F-80, F-51, Yak-9, and Il-10 sorties named for the 1950 set, and the
/// B-29 raid modelled on the developers' Black Thursday mission.
pub fn builtin_library() -> &'static [SortieDef] {
    &[
        SortieDef {
            id: "f80_alert",
            name: "F-80C air alert",
            side: "NATO",
            script_part: "f80c10",
            ships: 4,
            boxes: 1,
            country: 601,
            skill: 2,
            nato: true,
        },
        SortieDef {
            id: "f80_strike",
            name: "F-80C HVAR strike",
            side: "NATO",
            script_part: "f80c10",
            ships: 4,
            boxes: 1,
            country: 601,
            skill: 2,
            nato: true,
        },
        SortieDef {
            id: "f51_cas",
            name: "F-51D close support",
            side: "NATO",
            script_part: "f51d",
            ships: 4,
            boxes: 1,
            country: 601,
            skill: 2,
            nato: true,
        },
        SortieDef {
            id: "f51_recon",
            name: "F-51D armed recon",
            side: "NATO",
            script_part: "f51d",
            ships: 4,
            boxes: 1,
            country: 601,
            skill: 2,
            nato: true,
        },
        SortieDef {
            id: "yak_raid",
            name: "Yak-9P airfield raid",
            side: "DPRK",
            script_part: "yak9p",
            ships: 4,
            boxes: 1,
            country: 502,
            skill: 2,
            nato: false,
        },
        SortieDef {
            id: "il10_strike",
            name: "Il-10 strike",
            side: "DPRK",
            script_part: "il10",
            ships: 4,
            boxes: 1,
            country: 502,
            skill: 2,
            nato: false,
        },
        SortieDef {
            id: "b29_raid",
            name: "B-29 heavy raid",
            side: "NATO",
            script_part: "simpleb29",
            ships: 16,
            boxes: 4,
            country: 601,
            skill: 2,
            nato: true,
        },
    ]
}

/// Where sortie `index` sits when the user has not picked a map objective.
pub fn default_target(index: usize) -> (f64, f64) {
    (200_000.0 + index as f64 * 25_000.0, 150_000.0)
}

/// Build one strike with the current template. `target` is the Zone IN point.
pub fn build_sortie(def: &SortieDef, target: (f64, f64)) -> Result<Il2Entity, String> {
    if def.boxes > 1 {
        return build_box_raid(def, target);
    }
    let unit = catalog_plane(def.script_part)?;
    let ships = def.ships.max(1);
    let mut seats = Vec::new();
    append_seat(&mut seats, unit.clone(), ships);
    seats[0].role = FlightRole::Lead;
    seats[0].country = def.country;
    seats[0].skill = def.skill;
    for _ in 1..ships {
        append_seat(&mut seats, unit.clone(), ships);
    }
    for seat in &mut seats {
        seat.country = def.country;
        seat.skill = def.skill;
    }
    apply_mission_package(&mut seats, 0, MissionPackage::Strike, 8_000.0)?;
    let mut opts = TemplateOptions::default();
    opts.name = def.name.to_string();
    opts.seats = seats;
    opts.per_group = ships;
    opts.waypoint_speed = library_speed(&unit);
    opts.zone_out_enabled = false;
    // The zone watches the other side. A NATO flight watches DPRK.
    opts.zone_coalition = if def.nato {
        ZoneCoalition::Eastern
    } else {
        ZoneCoalition::Western
    };
    let mut group = generate_template(&opts)?;
    if let Some(zone_id) = zone_in_ids(&group).first().copied() {
        if let Some(zone) = find_ref(&group, zone_id) {
            let (x, _, z) = pos_of(zone);
            group.translate_xz(target.0 - x, target.1 - z);
        }
    }
    Ok(group)
}

/// Waypoint speed for a library package: what the Template Builder offers
/// for that aircraft (90% of cruise, so a B-29 box flies 320 km/h). The
/// library used to write the template fallback of 100 km/h on every hop,
/// and FAILSAFE times were worked out from it.
fn library_speed(unit: &crate::template::CatalogUnit) -> f32 {
    crate::model_spec::suggested_waypoint_speed_kmh([unit.script.as_str()])
}

/// (north, east) metres.
type Point = (f64, f64);

/// Several flights on one target, each its own lead with the template's
/// strike (for a B-29, the heavy raid: Combat box, IP at least 10 km out,
/// bomb run, Bombs Away, home to WP 2). Heavy boxes spawn in the Combat Box
/// layout's diamond of boxes ([`crate::template::BLACK_THURSDAY_BOXES`]),
/// fly at their [`HEAVY_BOX_BELOW`] height for the whole route, and keep
/// their side offset at the IP. Every box bombs the same target and comes
/// home to the same WP 2 (each at its own height). The package ends when
/// every box is home or lost.
fn build_box_raid(def: &SortieDef, target: (f64, f64)) -> Result<Il2Entity, String> {
    use crate::template::{FlightRole, HEAVY_STRIKE_ALTITUDE_M, OrderKind, is_heavy_bomber};
    let unit = catalog_plane(def.script_part)?;
    let ships = def.ships.max(1);
    let heavy = is_heavy_bomber(&unit.script);
    // Heavy boxes spawn in the developers' combat box placement.
    let layout = if heavy {
        crate::template::PlaceLayout::CombatBox
    } else {
        TemplateOptions::default().place_layout
    };
    let mut seats = Vec::new();
    // (lead seat, the IP and home heavy_strike_orders gave it, the box's
    // place in the diamond: metres forward, metres right).
    let mut box_ips: Vec<(usize, Point, Point, Point)> = Vec::new();
    for b in 0..def.boxes.max(1) as usize {
        let lead = seats.len();
        append_seat(&mut seats, unit.clone(), ships);
        seats[lead].role = FlightRole::Lead;
        for _ in 1..ships {
            append_seat(&mut seats, unit.clone(), ships);
        }
        for seat in &mut seats[lead..] {
            seat.country = def.country;
            seat.skill = def.skill;
        }
        apply_mission_package(&mut seats, lead, MissionPackage::Strike, 8_000.0)?;
        if !heavy {
            continue;
        }
        let below = HEAVY_BOX_BELOW[b % HEAVY_BOX_BELOW.len()];
        let (fwd, right) = crate::template::BLACK_THURSDAY_BOXES[b % HEAVY_BOX_BELOW.len()];
        let height = (HEAVY_STRIKE_ALTITUDE_M - below).max(1_000.0);
        let ceiling = crate::model_spec::ceiling_m(&unit.script);
        let height = height.min(ceiling);
        for seat in &mut seats[lead..] {
            seat.altitude = height;
        }
        let orders = &mut seats[lead].orders;
        let point = |o: &crate::template::OrderSpec| {
            Some((f64::from(o.wp_north_m?), f64::from(o.wp_east_m?)))
        };
        let home = orders
            .iter()
            .find(|o| o.kind == OrderKind::GotoWaypoint && o.priority >= 2)
            .and_then(point);
        let ip = orders
            .iter()
            .find(|o| o.kind == OrderKind::GotoWaypoint && o.priority < 2)
            .and_then(point);
        let (Some(home), Some(ip)) = (home, ip) else {
            continue;
        };
        for order in orders.iter_mut() {
            if order.kind == OrderKind::GotoWaypoint {
                order.altitude = height;
            }
        }
        box_ips.push((lead, ip, home, (fwd, right)));
    }
    // Each box's IP is the shared IP plus the box's place in the diamond,
    // in the route's frame (forward from home to the IP), so every box flies
    // a route parallel to the lead box's. A box beside or behind the lead box
    // can have its IP inside the 10 km heavy standoff, which would pull that
    // IP out and bend its route, so the shared IP first moves out along its
    // radial until every box's IP is clear.
    if let Some(&(_, ip0, home, _)) = box_ips.first() {
        let len = ip0.0.hypot(ip0.1).max(1.0);
        let (un, ue) = (ip0.0 / len, ip0.1 / len);
        let clear = f64::from(crate::template::HEAVY_STRIKE_IP_M) + 50.0;
        let offsets = |push: f64| -> Vec<(f64, f64)> {
            let base = (ip0.0 + un * push, ip0.1 + ue * push);
            let (fn_, fe) = (base.0 - home.0, base.1 - home.1);
            let l = fn_.hypot(fe).max(1.0);
            let (fn_, fe) = (fn_ / l, fe / l);
            let (rn, re) = (-fe, fn_);
            box_ips
                .iter()
                .map(|&(_, _, _, (fwd, right))| {
                    (
                        base.0 + fwd * fn_ + right * rn,
                        base.1 + fwd * fe + right * re,
                    )
                })
                .collect()
        };
        let mut push = 0.0;
        while push < 10_000.0 && offsets(push).iter().any(|p| p.0.hypot(p.1) < clear) {
            push += 50.0;
        }
        for (&(lead, ip, _, _), &(n, e)) in box_ips.iter().zip(offsets(push).iter()) {
            for order in seats[lead].orders.iter_mut() {
                let (Some(on), Some(oe)) = (order.wp_north_m, order.wp_east_m) else {
                    continue;
                };
                if order.kind == OrderKind::GotoWaypoint
                    && order.priority < 2
                    && (f64::from(on), f64::from(oe)) == ip
                {
                    order.wp_north_m = Some(n as f32);
                    order.wp_east_m = Some(e as f32);
                }
            }
        }
    }
    let opts = TemplateOptions {
        name: def.name.to_string(),
        seats,
        per_group: ships,
        place_layout: layout,
        waypoint_speed: library_speed(&unit),
        zone_out_enabled: false,
        zone_coalition: if def.nato {
            ZoneCoalition::Eastern
        } else {
            ZoneCoalition::Western
        },
        ..TemplateOptions::default()
    };
    let mut group = generate_template(&opts)?;
    let zone_at = zone_in_ids(&group)
        .first()
        .and_then(|&id| find_ref(&group, id))
        .map(pos_of);
    if let Some((x, _, z)) = zone_at {
        group.translate_xz(target.0 - x, target.1 - z);
    }
    Ok(group)
}

/// Build one CAP patrol with the current template. `center` is the Zone IN point.
/// The four corners and the RTB waypoint stay where the profile put them.
pub fn build_cap(def: &SortieDef, center: (f64, f64)) -> Result<Il2Entity, String> {
    if def.strike_only() {
        return Err(format!("{} flies strikes only.", def.name));
    }
    let unit = catalog_plane(def.script_part)?;
    build_cap_with(def.name, unit, def.ships, def.country, def.skill, def.nato, center)
}

/// Most planes a CAP built from a package file gets.
pub const CAP_MAX_SHIPS: u32 = 8;

/// A CAP flown by the aircraft of a package file (a strike package from the
/// library folder): the lead's type, country and skill, and as many planes as
/// fly that type in the file (at most [`CAP_MAX_SHIPS`]). The file itself is
/// not changed.
pub fn build_cap_like(
    package: &Il2Entity,
    name: &str,
    center: (f64, f64),
) -> Result<Il2Entity, String> {
    let mut lead: Option<(String, i32, i32)> = None;
    let mut ships = 0u32;
    package.for_each(&mut |e| {
        if e.block_type != "Plane" {
            return;
        }
        let script = crate::model_spec::script_id(e.property("Script").unwrap_or(""));
        if script.is_empty() {
            return;
        }
        match &lead {
            None => {
                let country = e.property("Country").and_then(|v| v.parse().ok()).unwrap_or(501);
                let skill = e.property("AILevel").and_then(|v| v.parse().ok()).unwrap_or(2);
                lead = Some((script, country, skill));
                ships = 1;
            }
            Some((lead_script, ..)) if *lead_script == script => ships += 1,
            Some(_) => {}
        }
    });
    let Some((script, country, skill)) = lead else {
        return Err(format!("{name} has no aircraft to fly the CAP."));
    };
    if crate::template::is_heavy_bomber(&script) {
        return Err(format!("{name} flies strikes only."));
    }
    let cat = CATALOG.get_or_init(bundled_catalog);
    let unit = cat
        .iter()
        .find(|u| crate::model_spec::script_id(&u.script) == script)
        .cloned()
        .ok_or_else(|| format!("no aircraft matching {script} in the catalog"))?;
    let skill = if skill <= 0 { 2 } else { skill };
    build_cap_with(
        name,
        unit,
        ships.clamp(1, CAP_MAX_SHIPS),
        country,
        skill,
        country / 100 == 6,
        center,
    )
}

fn build_cap_with(
    name: &str,
    unit: crate::template::CatalogUnit,
    ships: u32,
    country: i32,
    skill: i32,
    nato: bool,
    center: (f64, f64),
) -> Result<Il2Entity, String> {
    let ships = ships.max(1);
    let mut seats = Vec::new();
    append_seat(&mut seats, unit.clone(), ships);
    seats[0].role = FlightRole::Lead;
    seats[0].country = country;
    seats[0].skill = skill;
    for _ in 1..ships {
        append_seat(&mut seats, unit.clone(), ships);
    }
    for seat in &mut seats {
        seat.country = country;
        seat.skill = skill;
    }
    apply_mission_package(&mut seats, 0, MissionPackage::Cap, 8_000.0)?;
    let mut opts = TemplateOptions::default();
    opts.name = name.to_string();
    opts.seats = seats;
    opts.per_group = ships;
    opts.waypoint_speed = library_speed(&unit);
    opts.zone_coalition = if nato {
        ZoneCoalition::Eastern
    } else {
        ZoneCoalition::Western
    };
    let mut group = generate_template(&opts)?;
    if !center_cap_on(&mut group, center.0, center.1) {
        return Err("the CAP has no Zone IN to place".into());
    }
    Ok(group)
}

#[derive(Debug, Clone)]
pub struct AirPlanInfo {
    pub name: String,
    pub zone_count: usize,
    pub end_name: String,
}

#[derive(Debug, Clone)]
pub struct AirTaskInput {
    pub label: String,
    pub root: Il2Entity,
    /// Relative chance inside one stage. 1 is an even share.
    pub weight: i32,
    /// Route time in seconds. 0 means the draw does not use an overlap.
    pub duration_s: f64,
    /// How many times this path fires. Each firing is its own flight.
    pub runs: u32,
    /// Where those firings sit in the mission window.
    pub spread: AirSpread,
    /// Timer mode: minutes before this sortie's first mark. None uses the
    /// first wait in the options.
    pub start_min: Option<u32>,
    /// Timer mode: the time slot of each firing, placed on the timeline
    /// ([`slot_secs`]). Empty: the firings come from `start_min`, `runs`
    /// and `spread` as before slots.
    pub slots: Vec<u32>,
}

/// The options with this sortie's own start in place of the first wait.
pub fn starting_at(options: &AirOptions, start_min: Option<u32>) -> AirOptions {
    let mut local = options.clone();
    if let Some(start) = start_min {
        local.first_delay_min = start;
    }
    local
}

/// Marks for one sortie that starts at `start_min` (None: the first wait).
/// `runs` is how many times that path fires.
pub fn sortie_marks_from(
    options: &AirOptions,
    start_min: Option<u32>,
    runs: u32,
    spread: AirSpread,
) -> Vec<f64> {
    let dots = schedule_secs(options);
    let from = start_min.map(|m| f64::from(m) * 60.0);
    let open: Vec<f64> = dots
        .iter()
        .copied()
        .filter(|dot| from.is_none_or(|s| *dot + 0.5 >= s))
        .collect();
    if open.is_empty() {
        // Starts after the last dot: it keeps its own time, once.
        let mut local = starting_at(options, start_min);
        local.launches = 1;
        local.spread = AirSpread::Front;
        return schedule_secs(&local);
    }
    pick_dots(&open, runs.max(1) as usize, spread)
}

/// Which of the `open` dots a sortie with `runs` uses: the first ones
/// (Front), the last (End), the middle ones, or spaced across all (Even).
/// More runs than dots uses every dot once.
pub fn pick_dots(open: &[f64], runs: usize, spread: AirSpread) -> Vec<f64> {
    let n = open.len();
    if runs >= n {
        return open.to_vec();
    }
    let first = match spread {
        AirSpread::Front | AirSpread::Even => 0,
        AirSpread::End => n - runs,
        AirSpread::Middle => (n - runs) / 2,
    };
    if spread == AirSpread::Even && runs > 1 {
        return (0..runs)
            .map(|i| open[(i * (n - 1) + (runs - 1) / 2) / (runs - 1)])
            .collect();
    }
    open[first..first + runs].to_vec()
}

/// How many time slots the mission window holds (180 min / 10 = 18).
pub fn slot_count(options: &AirOptions) -> u32 {
    (options.window_min.clamp(5, 360) / options.slot_min.clamp(1, 60)).max(1)
}

/// Seconds from mission start to the start of `slot`.
/// The first slot launches a minute in, so the server has the mission loaded.
pub fn slot_secs(options: &AirOptions, slot: u32) -> f64 {
    if slot == 0 {
        return f64::from(DEFAULT_START_MIN) * 60.0;
    }
    f64::from(slot) * slot_len_secs(options)
}

/// Length of one time slot in seconds.
pub fn slot_len_secs(options: &AirOptions) -> f64 {
    f64::from(options.slot_min.clamp(1, 60)) * 60.0
}

/// `runs` firings laid onto `count` slots from `first` on: Even spaces them
/// across, Front fills the first slots, End the last, Middle the centre.
/// More firings than slots wrap round onto the same slots again.
pub fn lay_slots(count: u32, runs: u32, spread: AirSpread, first: u32) -> Vec<u32> {
    let first = first.min(count.saturating_sub(1));
    let open: Vec<f64> = (first..count).map(f64::from).collect();
    let runs = runs.max(1) as usize;
    let mut out: Vec<u32> = Vec::new();
    while out.len() < runs {
        let want = (runs - out.len()).min(open.len());
        out.extend(pick_dots(&open, want, spread).into_iter().map(|v| v as u32));
    }
    out.sort_unstable();
    out
}

/// When scrambles may start on the slot timeline: the parts of the window
/// outside every launch's quiet spell (from `quiet_secs` before it to the
/// slot edge after it) and outside every sortie's time in the air.
/// `launches` are (launch, back) in seconds.
pub fn scramble_open_windows(
    launches: &[(f64, f64)],
    hold_s: f64,
    slot_s: f64,
    window_s: f64,
) -> Vec<(f64, f64)> {
    let mut closed: Vec<(f64, f64)> = launches
        .iter()
        .map(|(t, back)| {
            let reopen = t + LAUNCH_GAP_S;
            let reopen = if slot_s > 0.0 {
                (reopen / slot_s).ceil() * slot_s
            } else {
                reopen
            };
            let from = quiet_secs(*t, hold_s, slot_s);
            let from = if from <= 0.1 { 0.0 } else { from };
            (from, reopen.max(*back))
        })
        .collect();
    closed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut open = Vec::new();
    let mut at = 0.0;
    for (from, to) in closed {
        if from > at {
            open.push((at, from.min(window_s)));
        }
        at = f64::max(at, to);
        if at >= window_s {
            break;
        }
    }
    if at < window_s {
        open.push((at, window_s));
    }
    open.retain(|(a, b)| b - a > 0.5);
    open
}

/// Push marks apart so no two launches are closer than `LAUNCH_GAP_S`.
///
/// The game stalls, and can crash, when several flights spawn in the same
/// moment. Marks are taken in time order (ties in sortie order) and a mark
/// that comes too soon after the one before waits until the gap has passed.
/// Marks already far enough apart do not move.
#[cfg(test)]
pub fn stagger_marks(schedules: &[Vec<f64>]) -> Vec<Vec<f64>> {
    dot_marks(schedules, &vec![true; schedules.len()], 0)
}

/// [`stagger_marks`] with launch slots per dot. Marks asked for the same
/// moment by different sorties of one side (`nato[plan]`) are one dot; NATO
/// and DPRK never share a dot. When `slots` is 0, or the dot
/// holds no more sorties than `slots`, every one of them launches and they
/// are pushed [`LAUNCH_GAP_S`] apart as before. When the dot holds more,
/// they all keep the dot's time (one shared mark that draws `slots` of them
/// in game, a gap apart), and the next dot waits until those draws are done.
#[cfg(test)]
pub fn dot_marks(schedules: &[Vec<f64>], nato: &[bool], slots: u32) -> Vec<Vec<f64>> {
    dot_marks_by(schedules, nato, &|_| slots)
}

/// [`dot_marks`] with the launches allowed from each dot given by its time.
pub fn dot_marks_by(
    schedules: &[Vec<f64>],
    nato: &[bool],
    slots_at: &dyn Fn(f64) -> u32,
) -> Vec<Vec<f64>> {
    let side = |plan: usize| nato.get(plan).copied().unwrap_or(true);
    let mut order: Vec<(f64, usize, usize)> = Vec::new();
    for (plan, marks) in schedules.iter().enumerate() {
        for (k, mark) in marks.iter().enumerate() {
            order.push((*mark, plan, k));
        }
    }
    order.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
    });
    let mut dots: Vec<Vec<(f64, usize, usize)>> = Vec::new();
    for entry in order {
        let joins = dots.iter().rposition(|dot| {
            (dot[0].0 - entry.0).abs() < 0.5
                && side(dot[0].1) == side(entry.1)
                && !dot.iter().any(|(_, plan, _)| *plan == entry.1)
        });
        match joins {
            Some(d) => dots[d].push(entry),
            None => dots.push(vec![entry]),
        }
    }
    let mut out: Vec<Vec<f64>> = schedules.to_vec();
    // Earliest moment the next launch may happen.
    let mut free: Option<f64> = None;
    for dot in dots {
        let draws = dot_draws(slots_at(dot[0].0), dot.len());
        if draws >= dot.len() {
            for (mark, plan, k) in dot {
                let at = free.map_or(mark, |f| mark.max(f));
                out[plan][k] = at;
                free = Some(at + LAUNCH_GAP_S);
            }
        } else {
            let at = free.map_or(dot[0].0, |f| dot[0].0.max(f));
            for (_, plan, k) in &dot {
                out[*plan][*k] = at;
            }
            free = Some(at + draws as f64 * LAUNCH_GAP_S);
        }
    }
    out
}

/// How many launches a dot of `members` sorties makes with `slots` per dot.
pub fn dot_draws(slots: u32, members: usize) -> usize {
    if slots == 0 {
        members
    } else {
        (slots as usize).min(members)
    }
}

/// Every Index under `root`.
pub fn index_set(root: &Il2Entity) -> std::collections::HashSet<i32> {
    let mut ids = std::collections::HashSet::new();
    root.for_each(&mut |entity| {
        if let Some(index) = entity.index {
            ids.insert(index);
        }
    });
    ids
}

/// Cut a sortie loose from the package it was read out of.
///
/// A generated sortie is wired into Air Tasking Logic (its end timer hands
/// back a launch credit) and into its sibling sorties. Generate rebuilds all
/// of that with new Indexes. Links left over from the old file keep their old
/// numbers, and once the mission is written again those numbers belong to
/// something else: a B-29 end timer that fires another sortie's MISSION END,
/// or targets a Plane. Links to anything that is not in `group` are dropped
/// (Targets, Objects and OnEvents), and so are Targets and Objects that land
/// on something in the group that is not an MCU: logic reaches a plane or
/// vehicle through its entity, never the object itself.
/// Returns how many links were dropped.
pub fn detach_from_pack(group: &mut Il2Entity) -> usize {
    let own = index_set(group);
    let mut not_logic = std::collections::HashSet::new();
    group.for_each(&mut |entity| {
        if let Some(index) = entity.index
            && !entity.block_type.starts_with("MCU_")
            && entity.block_type != "Group"
        {
            not_logic.insert(index);
        }
    });
    let foreign = |id: &i32| !own.contains(id) || not_logic.contains(id);
    let mut dropped = 0usize;
    group.for_each_mut(&mut |entity| {
        if entity.targets.iter().any(foreign) {
            let keep: Vec<i32> = entity
                .targets
                .iter()
                .copied()
                .filter(|id| !foreign(id))
                .collect();
            dropped += entity.targets.len() - keep.len();
            entity.set_targets(keep);
        }
        if entity.objects.iter().any(foreign) {
            let keep: Vec<i32> = entity
                .objects
                .iter()
                .copied()
                .filter(|id| !foreign(id))
                .collect();
            dropped += entity.objects.len() - keep.len();
            entity.set_objects(keep);
        }
        for events in entity
            .children
            .iter_mut()
            .filter(|child| child.block_type == "OnEvents")
        {
            let before = events.children.len();
            events.children.retain(|event| {
                !(event.block_type == "OnEvent"
                    && event
                        .property("TarId")
                        .and_then(|raw| raw.trim().parse::<i32>().ok())
                        .is_some_and(|id| foreign(&id)))
            });
            dropped += before - events.children.len();
        }
    });
    group.for_each_mut(&mut |entity| {
        entity
            .children
            .retain(|child| !(child.block_type == "OnEvents" && child.children.is_empty()));
    });
    dropped
}

/// Drop OnKilled links that leave their own part of a base map.
///
/// Files written before 2026-12-14 kept old objective links on reloaded
/// aircraft. Once the mission was numbered again they landed on whatever had
/// that Index: a lost B-29 sent another box back to its first waypoint, and a
/// shot-down MiG counted as a loss of a B-29 box. An aircraft's kill may
/// reach the logic of its own sortie or section, and a counter in Objectives.
/// Anything else is dropped: an Index that is not in the file, an object that
/// is not logic, and a sortie's own waypoint, which only a Goto timer gives.
/// Returns how many.
pub fn drop_stray_kills(root: &mut Il2Entity) -> usize {
    use std::collections::HashSet;
    let sections = || root.children.iter().filter(|c| c.block_type == "Group");
    let mut counters: HashSet<i32> = HashSet::new();
    for section in sections().filter(|s| s.name() == Some(OBJECTIVES_GROUP)) {
        section.for_each(&mut |e| {
            if e.block_type == "MCU_Counter" {
                counters.extend(e.index);
            }
        });
    }
    let mut dropped = 0usize;
    let mut clean = |part: &mut Il2Entity, sortie: bool| {
        let mut own: HashSet<i32> = HashSet::new();
        part.for_each(&mut |e| {
            if e.block_type.starts_with("MCU_") && !(sortie && e.block_type == "MCU_Waypoint") {
                own.extend(e.index);
            }
        });
        part.for_each_mut(&mut |entity| {
            for events in entity
                .children
                .iter_mut()
                .filter(|child| child.block_type == "OnEvents")
            {
                let before = events.children.len();
                events.children.retain(|event| {
                    let target = event
                        .property("TarId")
                        .and_then(|raw| raw.trim().parse::<i32>().ok());
                    event.property("Type").map(str::trim) != Some("13")
                        || target.is_none_or(|id| own.contains(&id) || counters.contains(&id))
                });
                dropped += before - events.children.len();
            }
            entity
                .children
                .retain(|child| !(child.block_type == "OnEvents" && child.children.is_empty()));
        });
    };
    for section in &mut root.children {
        if section.block_type != "Group" {
            continue;
        }
        if section.name() == Some(PACKAGE_GROUP) {
            section
                .children
                .iter_mut()
                .filter(|child| child.block_type == "Group")
                .for_each(|sortie| clean(sortie, true));
        } else {
            clean(section, false);
        }
    }
    dropped
}

/// Seconds into the mission after which Air Tasking launches nothing more, and
/// the block that stops every launch. `section` is the Air Tasking group. On a
/// timer that is the last mark, otherwise the end of the mission window.
pub(crate) fn last_launch(section: &Il2Entity) -> Option<(f64, Option<i32>)> {
    let logic = section.find_by_name(LOGIC_GROUP)?;
    let stop = logic.find_by_name(STOP_NAME).and_then(|e| e.index);
    let window = timer_seconds(logic, WINDOW_NAME)?;
    if logic.find_by_name(CLOCK_FIRST).is_some() {
        return Some((window, stop));
    }
    let begin = logic.find_by_name(BEGIN_NAME)?;
    let last = begin
        .targets
        .iter()
        .filter_map(|id| find_ref(logic, *id))
        .filter(|e| e.block_type == "MCU_Timer")
        .filter(|e| !matches!(e.name(), Some(WINDOW_NAME) | Some(TRACE_NAME)))
        .filter_map(|e| e.property("Time")?.trim().parse::<f64>().ok())
        .fold(0.0, f64::max);
    Some((if last > 0.0 { last.min(window) } else { window }, stop))
}

/// The start minute a timer-mode file asked for this sortie, read from the
/// `Plan N Start` timer that brings up one of its MCUs.
pub fn recall_sortie_start(root: &Il2Entity, group: &Il2Entity) -> Option<u32> {
    let mut own = std::collections::HashSet::new();
    group.for_each(&mut |entity| {
        if let Some(index) = entity.index {
            own.insert(index);
        }
    });
    let mut found = None;
    root.for_each(&mut |entity| {
        if found.is_some() || entity.block_type != "MCU_Timer" {
            return;
        }
        let is_start = entity
            .name()
            .and_then(|name| name.strip_prefix("Plan "))
            .is_some_and(|rest| rest.ends_with(" Start"));
        if !is_start || !entity.targets.iter().any(|id| own.contains(id)) {
            return;
        }
        let desc = entity.property("Desc").unwrap_or("").trim_matches('"');
        found = desc
            .strip_prefix(START_DESC_KEY)
            .and_then(|value| value.split_whitespace().next()?.parse().ok());
    });
    found
}

/// One `key=value` from the `Plan n Start` Desc of a generated sortie.
fn plan_start_part(mission: &Il2Entity, sortie: &Il2Entity, key: &str) -> Option<String> {
    let mut own = std::collections::HashSet::new();
    sortie.for_each(&mut |entity| {
        if let Some(index) = entity.index {
            own.insert(index);
        }
    });
    let mut found = None;
    mission.for_each(&mut |entity| {
        if found.is_some() || entity.block_type != "MCU_Timer" {
            return;
        }
        let is_start = entity
            .name()
            .and_then(|name| name.strip_prefix("Plan "))
            .is_some_and(|rest| rest.ends_with(" Start"));
        if !is_start || !entity.targets.iter().any(|id| own.contains(id)) {
            return;
        }
        let desc = entity.property("Desc").unwrap_or("").trim_matches('"');
        found = desc
            .split_whitespace()
            .find_map(|part| part.strip_prefix(key))
            .map(str::to_string);
    });
    found
}

/// The time slots a generated sortie was placed in, from its `Plan n Start`
/// (written since slots). None for an older file.
pub fn recall_sortie_slots(mission: &Il2Entity, sortie: &Il2Entity) -> Option<Vec<u32>> {
    plan_start_part(mission, sortie, SLOTS_DESC_KEY).map(|list| {
        list.split(',')
            .filter_map(|v| v.trim().parse().ok())
            .collect()
    })
}

/// A generated sortie's Preference (1–10). None when it was the default 5
/// or the file is older.
pub fn recall_sortie_pref(mission: &Il2Entity, sortie: &Il2Entity) -> Option<i32> {
    plan_start_part(mission, sortie, PREF_DESC_KEY)
        .and_then(|v| v.parse::<i32>().ok())
        .map(|w| w.clamp(1, 10))
}

/// The template Mission Begin pulses Zone IN on its own. Enabled does not stop
/// a Mission Begin, so the targets are cleared and only the tasking clock can
/// start the flight.
fn silence_template_begin(root: &mut Il2Entity) {
    root.for_each_mut(&mut |entity| {
        if entity.block_type == "MCU_TR_MissionBegin" {
            entity.set_targets(Vec::new());
        }
    });
}

/// Zone IN plus an end timer, or an error that names which one is missing.
pub fn inspect_air_plan(root: &Il2Entity) -> Result<AirPlanInfo, String> {
    let zones = zone_in_ids(root);
    if zones.is_empty() {
        return Err("this group has no Zone IN".into());
    }
    let Some(end) = end_timer_id(root) else {
        return Err("this group has no end timer".into());
    };
    let end_name = find_ref(root, end)
        .and_then(|e| e.name())
        .unwrap_or("end timer")
        .to_string();
    Ok(AirPlanInfo {
        name: root.name().unwrap_or("Mission").to_string(),
        zone_count: zones.len(),
        end_name,
    })
}

fn mark_buckets(times: &[f64], nato: &[bool]) -> Vec<(f64, Vec<usize>)> {
    let mut buckets: Vec<(f64, Vec<usize>)> = Vec::new();
    for (index, time) in times.iter().enumerate() {
        if let Some((_, members)) = buckets.iter_mut().find(|(stamp, members)| {
            (*stamp - *time).abs() < 0.5 && nato[members[0]] == nato[index]
        }) {
            members.push(index);
        } else {
            buckets.push((*time, vec![index]));
        }
    }
    buckets
}

struct MarkChain {
    mark: i32,
    hold: Vec<i32>,
}

/// One launch attempt. Several flights that share the time roll once, and the
/// winner is the only gate this mark starts.
fn wire_mark(
    logic: &mut Vec<Il2Entity>,
    next_id: &mut i32,
    options: &AirOptions,
    gates: &[i32],
    weights: &[i32],
    time: f64,
    members: &[usize],
    ordinal: usize,
    classic: bool,
    place: (f64, f64, f64),
) -> MarkChain {
    let (x, y, z) = place;
    let mut hold = Vec::new();
    let dest = if members.len() >= 2 {
        let draws = dot_draws(options.launches_at(time), members.len()).max(1);
        let mut seq = 0;
        let draw = wire_slot_tree(
            logic,
            next_id,
            gates,
            weights,
            members,
            draws,
            ordinal,
            classic && draws == 1,
            (x, y, z),
            0,
            &mut seq,
        );
        hold.push(draw);
        draw
    } else {
        gates[members[0]]
    };
    let quiet_name = if classic {
        QUIET_SLOT.to_string()
    } else {
        format!("Quiet Slot {ordinal}")
    };
    let chance_name = if classic {
        ZONE_CHANCE.to_string()
    } else {
        format!("Zone Chance {ordinal}")
    };
    let mut quiet = timer(
        &quiet_name,
        0.2,
        options.quiet_pct as i32,
        true,
        next_id,
        x,
        y,
        z + 60.0,
    );
    let quiet_id = quiet.index.unwrap();
    let mut quiet_pass = timer(
        &format!("Quiet Pass {ordinal}"),
        0.5,
        100,
        true,
        next_id,
        x,
        y,
        z + 80.0,
    );
    let quiet_pass_id = quiet_pass.index.unwrap();
    let mut off_quiet = deactivate(
        &format!("Off Quiet Pass {ordinal}"),
        next_id,
        x,
        y,
        z + 100.0,
    );
    affect(&mut off_quiet, vec![quiet_pass_id]);
    let off_quiet_id = off_quiet.index.unwrap();
    stash(logic, off_quiet);
    let mut chance = timer(
        &chance_name,
        0.2,
        options.zone_chance_pct as i32,
        true,
        next_id,
        x,
        y,
        z + 120.0,
    );
    let chance_id = chance.index.unwrap();
    let mut miss = timer(
        &format!("Zone Miss {ordinal}"),
        0.5,
        100,
        true,
        next_id,
        x,
        y,
        z + 140.0,
    );
    let miss_id = miss.index.unwrap();
    let mut off_miss = deactivate(
        &format!("Off Zone Miss {ordinal}"),
        next_id,
        x,
        y,
        z + 160.0,
    );
    affect(&mut off_miss, vec![miss_id]);
    let off_miss_id = off_miss.index.unwrap();
    stash(logic, off_miss);
    chance.set_targets(vec![off_miss_id, dest]);
    miss.set_targets(Vec::new());
    quiet.set_targets(vec![off_quiet_id]);
    quiet_pass.set_targets(vec![chance_id, miss_id]);
    logic.push(quiet);
    logic.push(quiet_pass);
    logic.push(chance);
    logic.push(miss);
    let mut launch = timer(
        &format!("Launch {ordinal}"),
        0.0,
        100,
        true,
        next_id,
        x,
        y,
        z + 180.0,
    );
    launch.set_targets(vec![quiet_id, quiet_pass_id]);
    let launch_id = stash(logic, launch);
    hold.push(launch_id);
    let mut mark = timer(
        &format!("Mark {ordinal}"),
        time,
        100,
        true,
        next_id,
        x,
        y,
        z,
    );
    mark.set_targets(vec![launch_id]);
    MarkChain {
        mark: stash(logic, mark),
        hold,
    }
}

/// `slots` launches from one dot, [`LAUNCH_GAP_S`] apart. The first draw
/// picks one sortie by Preference; the winner launches and, a gap later,
/// starts a draw among the sorties left (its own subtree, so a winner is
/// never drawn twice and the weights are those of the ones left). One sortie
/// left is launched without a draw.
#[allow(clippy::too_many_arguments)]
fn wire_slot_tree(
    logic: &mut Vec<Il2Entity>,
    next_id: &mut i32,
    gates: &[i32],
    weights: &[i32],
    members: &[usize],
    slots: usize,
    ordinal: usize,
    classic: bool,
    place: (f64, f64, f64),
    depth: usize,
    seq: &mut usize,
) -> i32 {
    if members.len() == 1 {
        return gates[members[0]];
    }
    let (x, y, z) = place;
    let mut picks = gates.to_vec();
    if slots > 1 {
        for (local, &member) in members.iter().enumerate() {
            let rest: Vec<usize> = members.iter().copied().filter(|&m| m != member).collect();
            let below = (
                x + (local as f64 + 1.0) * 400.0,
                y,
                z + (depth as f64 + 1.0) * 400.0,
            );
            let next = wire_slot_tree(
                logic,
                next_id,
                gates,
                weights,
                &rest,
                slots - 1,
                ordinal,
                false,
                below,
                depth + 1,
                seq,
            );
            let mut wait = timer(
                &format!("Dot {ordinal} Slot {} After Plan {}", depth + 2, member + 1),
                LAUNCH_GAP_S,
                100,
                true,
                next_id,
                x + member as f64 * 50.0,
                y,
                z + 340.0,
            );
            wait.set_targets(vec![next]);
            let wait = stash(logic, wait);
            let mut pick = timer(
                &format!("Dot {ordinal} Slot {} Plan {}", depth + 1, member + 1),
                0.0,
                100,
                true,
                next_id,
                x + member as f64 * 50.0,
                y,
                z + 330.0,
            );
            pick.set_targets(vec![gates[member], wait]);
            picks[member] = stash(logic, pick);
        }
    }
    let label = if depth == 0 {
        ordinal
    } else {
        *seq += 1;
        ordinal * 100 + *seq
    };
    wire_draw(
        logic, next_id, &picks, weights, members, label, classic, place,
    )
}

fn wire_draw(
    logic: &mut Vec<Il2Entity>,
    next_id: &mut i32,
    gates: &[i32],
    weights: &[i32],
    members: &[usize],
    ordinal: usize,
    classic: bool,
    place: (f64, f64, f64),
) -> i32 {
    // An if / else chain, as the credit chain: step k rolls its plan with
    // the chance weight / weights still in the draw (`Roll`, 0.1 s) and
    // tries the next step 0.1 s later (`Else` → `Go`). A winning roll
    // switches off its own `Go` while that timer is idle, so the else path
    // fires into nothing. Nothing is switched off while it counts down (IL-2
    // pauses such a timer and lets it fire when it is switched on again),
    // and `Rearm Draw` turns the `Go` timers back on once every step is over.
    let (x, y, z) = place;
    let subset: Vec<i32> = members.iter().map(|index| weights[*index].max(1)).collect();
    let n = members.len();
    let mut roll = Vec::with_capacity(n);
    let mut other = Vec::with_capacity(n);
    let mut go = Vec::with_capacity(n);
    for (local, member) in members.iter().enumerate() {
        let plan = member + 1;
        let col = x + *member as f64 * 50.0;
        let roll_name = if classic {
            format!("Stage 1 Plan {plan} Roll")
        } else {
            format!("Mark {ordinal} Plan {plan} Roll")
        };
        let pct = if local + 1 == n {
            100
        } else {
            weighted_pct(local, &subset)
        };
        roll.push(stash(
            logic,
            timer(&roll_name, 0.1, pct, true, next_id, col, y, z + 200.0),
        ));
        other.push(stash(
            logic,
            timer(
                &format!("Draw {ordinal} Plan {plan} Else"),
                0.2,
                100,
                true,
                next_id,
                col,
                y,
                z + 208.0,
            ),
        ));
        go.push(stash(
            logic,
            timer(
                &format!("Draw {ordinal} Plan {plan} Go"),
                0.0,
                100,
                true,
                next_id,
                col,
                y,
                z + 216.0,
            ),
        ));
    }
    let rearm_name = if classic {
        "Rearm Draw".to_string()
    } else {
        format!("Rearm Draw {ordinal}")
    };
    let mut rearm = activate(&rearm_name, next_id, x, y, z + 290.0);
    affect(&mut rearm, go.clone());
    let rearm = stash(logic, rearm);
    let mut rearm_wait = timer(
        &format!("Rearm Draw Wait {ordinal}"),
        0.2 * n as f64 + 0.5,
        100,
        true,
        next_id,
        x,
        y,
        z + 300.0,
    );
    rearm_wait.set_targets(vec![rearm]);
    let rearm_wait = stash(logic, rearm_wait);
    for local in 0..n {
        let plan = members[local] + 1;
        let col = x + members[local] as f64 * 50.0;
        let mut off_go = deactivate(
            &format!("Off Draw {ordinal} Plan {plan} Go"),
            next_id,
            col,
            y,
            z + 250.0,
        );
        affect(&mut off_go, vec![go[local]]);
        let off_go = stash(logic, off_go);
        let mut claim = timer(
            &format!("Stage 1 Plan {plan} Claim"),
            0.0,
            100,
            true,
            next_id,
            col,
            y,
            z + 224.0,
        );
        claim.set_targets(vec![gates[members[local]]]);
        let claim = stash(logic, claim);
        set_targets_on(logic, roll[local], vec![off_go, claim]);
        set_targets_on(logic, other[local], vec![go[local]]);
        let next = if local + 1 < n {
            vec![roll[local + 1], other[local + 1]]
        } else {
            Vec::new()
        };
        set_targets_on(logic, go[local], next);
    }
    let draw_name = if classic {
        "Draw".to_string()
    } else {
        format!("Draw {ordinal}")
    };
    let mut draw = timer(&draw_name, 0.0, 100, true, next_id, x, y, z + 320.0);
    draw.set_targets(vec![roll[0], other[0], rearm_wait]);
    stash(logic, draw)
}

/// Delay of each "else" step in a credit chain.
const CHAIN_STEP_S: f64 = 0.1;
/// When a taken step's `Go` is switched back on: after its `Pass` has fired.
const CHAIN_REARM_S: f64 = 0.3;

/// Credits for one side. A launch spends the first free credit and starts that
/// plan 0.1 s later. The plan's end gives that same credit back. While every
/// credit is spent, the next mark arms nothing and the flight stays on the
/// ground.
///
/// Each launch step is an if / else. The gate fires `Credit 1` (0 s) and
/// `Pass 1` (0.1 s) together. A free `Credit 1` launches and switches off
/// `Pass 1 Go`; `Pass 1` then fires into nothing, and `Rearm 1` turns `Pass 1
/// Go` back on 0.3 s later. A spent `Credit 1` ignores the pulse, so `Pass 1` →
/// `Pass 1 Go` tries `Credit 2` (and `Pass 2`), and so on. Nothing is switched
/// off while it is counting down: IL-2 only pauses a running timer that is
/// deactivated, and activating it again lets it fire. The old chain switched
/// off a running `Pass` and back on 0.1 s later, so one launch spent every
/// credit (TheNightShift: the B-29 took both NATO credits and the F-86 found
/// none).
///
/// `Credit n` pulses `Launch n`, which pulses every plan's `Starter n`. Only
/// the plan the gate armed has its starters on. That starter starts the plan
/// and switches on the plan's `Return n`, so the plan remembers which credit
/// it holds. The plan's end pulses all of its `Return` timers; the one that is
/// on gives its credit back and switches itself off. Two plans can end in the
/// same instant, and an end that comes twice gives nothing the second time.
///
/// Returns what Stop Advances switches off, and each plan's `Return` timers.
fn wire_side_active(
    logic: &mut Vec<Il2Entity>,
    next_id: &mut i32,
    x: f64,
    y: f64,
    z: f64,
    side: &str,
    plans: &[usize],
    slots: u32,
    gates: &[i32],
    starts: &[i32],
) -> (Vec<i32>, HashMap<usize, Vec<i32>>) {
    let mut stop = Vec::new();
    let mut give_back = HashMap::new();
    if plans.is_empty() {
        return (stop, give_back);
    }
    let slots = (slots.max(1) as usize).min(plans.len());
    let row = |i: usize| z + i as f64 * 12.0;
    let mut credits = Vec::with_capacity(slots);
    let mut gives = Vec::with_capacity(slots);
    // Per step except the last: (Pass, Pass Go).
    let mut steps: Vec<(i32, i32)> = Vec::new();
    for i in 0..slots {
        let n = i + 1;
        let credit = timer(
            &format!("{side} Credit {n}"),
            0.0,
            100,
            true,
            next_id,
            x,
            y,
            row(i),
        );
        let credit = stash(logic, credit);
        credits.push(credit);
        let mut give = activate(&format!("{side} Give {n}"), next_id, x + 140.0, y, row(i));
        affect(&mut give, vec![credit]);
        gives.push(stash(logic, give));
        if n < slots {
            let pass = timer(
                &format!("{side} Pass {n}"),
                CHAIN_STEP_S,
                100,
                true,
                next_id,
                x + 40.0,
                y,
                row(i),
            );
            let pass = stash(logic, pass);
            let go = timer(
                &format!("{side} Pass {n} Go"),
                0.0,
                100,
                true,
                next_id,
                x + 50.0,
                y,
                row(i),
            );
            let go = stash(logic, go);
            steps.push((pass, go));
        }
    }
    // starters[plan][slot], each off until the plan's gate arms them.
    let mut starters: Vec<Vec<i32>> = Vec::with_capacity(plans.len());
    for (nth, &p) in plans.iter().enumerate() {
        let col = |k: usize| x + 60.0 + k as f64 * 4.0;
        let n = p + 1;
        let mut own = Vec::with_capacity(slots);
        let mut returns = Vec::with_capacity(slots);
        for (i, &give) in gives.iter().enumerate() {
            let slot = i + 1;
            let mut back = timer(
                &format!("Plan {n} Return {slot}"),
                0.0,
                100,
                false,
                next_id,
                col(i),
                y,
                row(nth) + 4.0,
            );
            let back_id = back.index.expect("mcu index");
            let mut shut = deactivate(
                &format!("Plan {n} Close Return {slot}"),
                next_id,
                col(i),
                y,
                row(nth) + 8.0,
            );
            affect(&mut shut, vec![back_id]);
            let shut = stash(logic, shut);
            back.set_targets(vec![shut, give]);
            returns.push(stash(logic, back));
            let mut took = activate(
                &format!("Plan {n} Took {slot}"),
                next_id,
                col(i) + 2.0,
                y,
                row(nth) + 8.0,
            );
            affect(&mut took, vec![back_id]);
            let took = stash(logic, took);
            let mut starter = timer(
                &format!("Plan {n} Starter {slot}"),
                0.0,
                100,
                false,
                next_id,
                col(i),
                y,
                row(nth),
            );
            starter.set_targets(vec![took]);
            own.push(stash(logic, starter));
            stop.extend([shut, took]);
        }
        stop.extend(own.iter().copied());
        starters.push(own);
        give_back.insert(p, returns);
    }
    stop.extend(credits.iter().copied());
    stop.extend(gives.iter().copied());
    for &(pass, go) in &steps {
        stop.extend([pass, go]);
    }

    for i in 0..slots {
        let n = i + 1;
        let step = steps.get(i).copied();
        let mut launch = timer(
            &format!("{side} Launch {n}"),
            0.1,
            100,
            true,
            next_id,
            x + 20.0,
            y,
            row(i),
        );
        launch.set_targets(starters.iter().map(|own| own[i]).collect());
        let launch_id = stash(logic, launch);
        stop.push(launch_id);
        let mut off = vec![credits[i]];
        if let Some((_, go)) = step {
            off.push(go);
        }
        let mut spend = deactivate(&format!("{side} Spend {n}"), next_id, x + 120.0, y, row(i));
        affect(&mut spend, off);
        let spend_id = stash(logic, spend);
        let mut credit_targets = vec![spend_id, launch_id];
        stop.push(spend_id);
        if let Some((pass, go)) = step {
            let mut on = activate(
                &format!("{side} Rearm Pass {n}"),
                next_id,
                x + 100.0,
                y,
                row(i),
            );
            affect(&mut on, vec![go]);
            let on_id = stash(logic, on);
            let mut rearm = timer(
                &format!("{side} Rearm {n}"),
                CHAIN_REARM_S,
                100,
                true,
                next_id,
                x + 80.0,
                y,
                row(i),
            );
            rearm.set_targets(vec![on_id]);
            let rearm_id = stash(logic, rearm);
            credit_targets.push(rearm_id);
            stop.push(rearm_id);
            stop.push(on_id);
            set_targets_on(logic, pass, vec![go]);
            let mut hop = vec![credits[i + 1]];
            if let Some((next_pass, _)) = steps.get(i + 1) {
                hop.push(*next_pass);
            }
            set_targets_on(logic, go, hop);
        }
        set_targets_on(logic, credits[i], credit_targets);
    }

    // The deepest credit launches after one step per credit, plus the launch
    // delay. The starters stay armed until then.
    let cancel_s = CHAIN_STEP_S * slots as f64 + 0.3;
    for (nth, &p) in plans.iter().enumerate() {
        let mut arm = activate(
            &format!("Arm Plan {}", p + 1),
            next_id,
            x + 200.0,
            y,
            row(nth),
        );
        affect(&mut arm, starters[nth].clone());
        let arm_id = stash(logic, arm);
        let mut cancel = timer(
            &format!("Plan {} Cancel", p + 1),
            cancel_s,
            100,
            true,
            next_id,
            x + 220.0,
            y,
            row(nth),
        );
        let mut clear = deactivate(
            &format!("Plan {} Clear", p + 1),
            next_id,
            x + 240.0,
            y,
            row(nth),
        );
        affect(&mut clear, starters[nth].clone());
        let clear_id = stash(logic, clear);
        cancel.set_targets(vec![clear_id]);
        let cancel_id = stash(logic, cancel);
        for &starter in &starters[nth] {
            let mut targets = entity_targets(logic, starter);
            targets.extend([starts[p], clear_id]);
            set_targets_on(logic, starter, targets);
        }
        let mut entry = vec![arm_id, credits[0]];
        if let Some((pass, _)) = steps.first() {
            entry.push(*pass);
        }
        entry.push(cancel_id);
        set_targets_on(logic, gates[p], entry);
        stop.push(arm_id);
        stop.push(cancel_id);
        stop.push(clear_id);
    }
    (stop, give_back)
}

/// On a timer only. Each mark is an absolute time. A mark that arrives while
/// the cap of sorties is already out is missed. The next mark is not delayed.
fn link_timer_only(
    plans: &[AirTaskInput],
    options: &AirOptions,
    scrambles: (usize, usize),
) -> Result<Il2Entity, String> {
    let n = plans.len();
    let mut next_id = plans
        .iter()
        .map(|p| p.root.max_index())
        .max()
        .unwrap_or(0)
        .saturating_add(1);

    struct Copy {
        root: Il2Entity,
        end: i32,
        bring: Vec<i32>,
        time: f64,
        start_min: u32,
        slots_desc: String,
        weight: i32,
        route_s: f64,
        cap: bool,
        nato: bool,
    }
    // Each sortie's own marks, then pushed apart so two flights never spawn
    // in the same moment.
    let staggered = dot_marks_by(
        &plans
            .iter()
            .map(|plan| {
                if plan.slots.is_empty() {
                    sortie_marks_from(options, plan.start_min, plan.runs, plan.spread)
                } else {
                    plan.slots
                        .iter()
                        .map(|slot| slot_secs(options, *slot))
                        .collect()
                }
            })
            .collect::<Vec<_>>(),
        &dot_sides(
            options,
            &plans
                .iter()
                .map(|plan| plan_is_nato(&plan.root))
                .collect::<Vec<_>>(),
        ),
        &|t| options.launches_at(t),
    );
    let mut copies: Vec<Copy> = Vec::with_capacity(n);
    for (i, plan) in plans.iter().enumerate() {
        if zone_in_ids(&plan.root).is_empty() {
            return Err(format!("plan {} has no Zone IN", i + 1));
        }
        if end_timer_id(&plan.root).is_none() {
            return Err(format!("plan {} has no end timer", i + 1));
        }
        let base = plan.root.name().unwrap_or(plan.label.as_str()).to_string();
        let times = &staggered[i];
        let start_min = plan.start_min.unwrap_or(options.first_delay_min);
        let mut slots_desc = if plan.slots.is_empty() {
            String::new()
        } else {
            format!(
                " {SLOTS_DESC_KEY}{}",
                plan.slots
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )
        };
        // Preference, so a reload gets the slider back (5 is the default
        // and is left off).
        if plan.weight != 5 {
            slots_desc.push_str(&format!(" {PREF_DESC_KEY}{}", plan.weight.clamp(1, 10)));
        }
        for (k, time) in times.iter().enumerate() {
            let (mut clone, id_map) = duplicate_template(&plan.root, &mut next_id);
            silence_template_begin(&mut clone);
            let cap = crate::template::is_cap_group(&clone);
            if cap {
                // The clock starts the flight. Zone IN still watches the other
                // side, and Zone Out no longer ends the patrol when the area
                // is empty. The package window closes both and runs cleanup.
                rewire_cap_timer_zones(&mut clone);
            }
            if times.len() == 1 {
                clone.set_name(&base);
            } else if k == 0 {
                clone.set_name(&base);
            } else {
                clone.set_name(&format!("{base} {}", k + 1));
            }
            for id in zone_in_ids(&clone) {
                if let Some(zone) = find_mut(&mut clone, id) {
                    zone.set_property("Enabled", "0");
                }
            }
            let end = *id_map
                .get(&end_timer_id(&plan.root).unwrap())
                .ok_or_else(|| format!("plan {} end timer was lost while cloning", i + 1))?;
            let bring = bring_up_ids(&clone);
            if bring.is_empty() {
                return Err(format!("plan {} has no bring-up timer", i + 1));
            }
            copies.push(Copy {
                time: *time,
                start_min,
                slots_desc: slots_desc.clone(),
                weight: plan.weight.max(1),
                route_s: plan.duration_s,
                bring,
                end,
                cap,
                nato: plan_is_nato(&clone),
                root: clone,
            });
        }
    }

    let n = copies.len();
    let anchor = copies[0]
        .root
        .find_by_name("Zone IN")
        .map(pos_of)
        .unwrap_or((0.0, 0.0, 0.0));
    let (ax, ay, az) = anchor;
    let at = |col: usize, row: usize| (ax + col as f64 * 50.0, ay, az + 200.0 + row as f64 * 30.0);
    let mut logic: Vec<Il2Entity> = Vec::new();
    let mut gate = Vec::with_capacity(n);
    let mut start = Vec::with_capacity(n);
    for p in 0..n {
        let (x, y, z) = at(p, 0);
        let mut started = timer(
            &format!("Plan {} Start", p + 1),
            0.1,
            100,
            true,
            &mut next_id,
            x,
            y,
            z,
        );
        let mut start_targets = copies[p].bring.clone();
        if copies[p].cap {
            // Arm the check after Disarm At Start. PULSE OUT would enable
            // Zone Out, and an empty Zone Out used to end the flight.
            start_targets.extend(ids_named(
                &copies[p].root,
                "MCU_Activate",
                "Zone In ReActivate",
            ));
        } else {
            // Time on Target is armed by PULSE OUT, not by the bring-up timer.
            // Without it the flight attacks until a failsafe, and the home
            // waypoint never gets the order.
            start_targets.extend(pulse_out_ids(&copies[p].root));
        }
        started.set_targets(start_targets);
        started.set_property(
            "Desc",
            format!(
                "\"{START_DESC_KEY}{}{}\"",
                copies[p].start_min, copies[p].slots_desc
            ),
        );
        start.push(stash(&mut logic, started));
        let gated = timer(
            &format!("Plan {} Gate", p + 1),
            0.0,
            100,
            true,
            &mut next_id,
            x,
            y,
            z + 20.0,
        );
        gate.push(stash(&mut logic, gated));
    }

    // Airbase scrambles take credits like sorties: one proxy plan per
    // request. `scramble::link_activation` wires the field's request to the
    // gate and the start to the field's launch.
    let mut proxy_nato = Vec::new();
    for (nato, count) in [(true, scrambles.0), (false, scrambles.1)] {
        let side = if nato { "NATO" } else { "DPRK" };
        for k in 0..count {
            let (x, y, z) = at(gate.len(), 0);
            let started = timer(
                &format!("{SCRAMBLE_PROXY} {side} Start {}", k + 1),
                0.0,
                100,
                true,
                &mut next_id,
                x,
                y,
                z,
            );
            start.push(stash(&mut logic, started));
            let gated = timer(
                &format!("{SCRAMBLE_PROXY} {side} Gate {}", k + 1),
                0.0,
                100,
                true,
                &mut next_id,
                x,
                y,
                z + 20.0,
            );
            gate.push(stash(&mut logic, gated));
            proxy_nato.push(nato);
        }
    }
    let total = gate.len();
    let is_nato = |p: usize| {
        if p < n {
            copies[p].nato
        } else {
            proxy_nato[p - n]
        }
    };

    let (x, y, z) = at(0, 2);
    let weights: Vec<i32> = copies.iter().map(|copy| copy.weight).collect();
    let times: Vec<f64> = copies.iter().map(|copy| copy.time).collect();
    let sides = dot_sides(
        options,
        &copies.iter().map(|copy| copy.nato).collect::<Vec<_>>(),
    );
    let buckets = mark_buckets(&times, &sides);
    let mut held = Vec::new();
    let mut mark_ids = Vec::new();
    for (index, (time, members)) in buckets.iter().enumerate() {
        let chain = wire_mark(
            &mut logic,
            &mut next_id,
            options,
            &gate,
            &weights,
            *time,
            members,
            index + 1,
            buckets.len() == 1,
            (x, y, z + index as f64 * 40.0),
        );
        mark_ids.push(chain.mark);
        held.extend(chain.hold);
    }
    held.extend(gate.iter().copied());
    let mut release_ids = Vec::new();
    if options.launch_while_active {
        let nato: Vec<usize> = (0..total).filter(|&p| is_nato(p)).collect();
        let dprk: Vec<usize> = (0..total).filter(|&p| !is_nato(p)).collect();
        let (nx, ny, nz) = at(0, 6);
        let (nato_stop, nato_returns) = wire_side_active(
            &mut logic,
            &mut next_id,
            nx,
            ny,
            nz,
            "NATO",
            &nato,
            options.nato_active,
            &gate,
            &start,
        );
        let (dx, dy, dz) = at(4, 6);
        let (dprk_stop, dprk_returns) = wire_side_active(
            &mut logic,
            &mut next_id,
            dx,
            dy,
            dz,
            "DPRK",
            &dprk,
            options.dprk_active,
            &gate,
            &start,
        );
        for (&p, returns) in nato_returns.iter().chain(&dprk_returns) {
            if p >= n {
                continue;
            }
            let end = copies[p].end;
            if let Some(node) = find_mut(&mut copies[p].root, end) {
                for id in returns {
                    node.append_target(*id);
                }
            }
        }
        release_ids.extend(nato_stop);
        release_ids.extend(dprk_stop);
    } else {
        let mut hold = deactivate("Hold Launches", &mut next_id, x, y, z + 140.0);
        affect(&mut hold, held.clone());
        let hold_id = stash(&mut logic, hold);
        for p in 0..total {
            set_targets_on(&mut logic, gate[p], vec![start[p], hold_id]);
        }
        let mut release = activate("Release Launches", &mut next_id, x, y, z + 200.0);
        affect(&mut release, held.clone());
        let release_id = stash(&mut logic, release);
        release_ids.push(release_id);
        for copy in &mut copies {
            if let Some(node) = find_mut(&mut copy.root, copy.end) {
                node.append_target(release_id);
            }
        }
    }

    // Scrambles are costly on the server, so they come last: a request only
    // passes while no sortie of this Air Tasking is out (`Idle n` per plan,
    // off from its start to its end) and no mark is due before the scramble
    // would hand its slot back (`Clear`, off from `Scramble Quiet n` to
    // `Scramble Reopen n`).
    let mut quiet_timers: Vec<i32> = Vec::new();
    if total > n {
        let proxy_side = proxy_nato.clone();
        let mut idle: Vec<Vec<i32>> = vec![Vec::new(); n];
        let mut clears = Vec::new();
        for p in n..total {
            let nato = proxy_side[p - n];
            let side = if nato { "NATO" } else { "DPRK" };
            let k = if nato {
                p - n + 1
            } else {
                p - n - scrambles.0 + 1
            };
            let (x, y, z) = at(p, 2);
            let mut clear = timer(
                &format!("{SCRAMBLE_PROXY} {side} Clear {k}"),
                0.0,
                100,
                true,
                &mut next_id,
                x,
                y,
                z,
            );
            clear.set_targets(vec![gate[p]]);
            let mut next = stash(&mut logic, clear);
            clears.push(next);
            for plan in (0..n).rev() {
                let mut pass = timer(
                    &format!("{SCRAMBLE_PROXY} {side} {k} Idle {}", plan + 1),
                    0.0,
                    100,
                    true,
                    &mut next_id,
                    x,
                    y,
                    z + 10.0 + plan as f64 * 6.0,
                );
                pass.set_targets(vec![next]);
                next = stash(&mut logic, pass);
                idle[plan].push(next);
            }
            let mut ask = timer(
                &format!("{SCRAMBLE_PROXY} {side} Ask {k}"),
                0.0,
                100,
                true,
                &mut next_id,
                x,
                y,
                z - 10.0,
            );
            ask.set_targets(vec![next]);
            stash(&mut logic, ask);
        }
        for plan in 0..n {
            let (x, y, z) = at(plan, 4);
            let mut busy = deactivate(
                &format!("Scramble Busy {}", plan + 1),
                &mut next_id,
                x,
                y,
                z,
            );
            affect(&mut busy, idle[plan].clone());
            let busy = stash(&mut logic, busy);
            if let Some(started) = logic.iter_mut().find(|e| e.index == Some(start[plan])) {
                started.append_target(busy);
            }
            let mut free = activate(
                &format!("Scramble Free {}", plan + 1),
                &mut next_id,
                x,
                y,
                z + 10.0,
            );
            affect(&mut free, idle[plan].clone());
            let free = stash(&mut logic, free);
            let end = copies[plan].end;
            if let Some(node) = find_mut(&mut copies[plan].root, end) {
                node.append_target(free);
            }
        }
        let (qx, qy, qz) = at(0, 8);
        let mut close = deactivate("Scramble Quiet Close", &mut next_id, qx, qy, qz);
        affect(&mut close, clears.clone());
        let close = stash(&mut logic, close);
        let mut open = activate("Scramble Quiet Open", &mut next_id, qx, qy, qz + 10.0);
        affect(&mut open, clears);
        let open = stash(&mut logic, open);
        let mut reopens: Vec<i32> = Vec::new();
        // On the slot timeline scramble windows open and close on slot edges.
        let slot_s = if plans.iter().any(|plan| !plan.slots.is_empty()) {
            slot_len_secs(options)
        } else {
            0.0
        };
        for (b, (time, members)) in buckets.iter().enumerate() {
            let (x, y, z) = (qx + 50.0 + b as f64 * 50.0, qy, qz);
            let draws = dot_draws(options.launches_at(*time), members.len()).max(1);
            let reopen_at = time + draws as f64 * LAUNCH_GAP_S;
            let reopen_at = if slot_s > 0.0 {
                (reopen_at / slot_s).ceil() * slot_s
            } else {
                reopen_at
            };
            let mut reopen = timer(
                &format!("Scramble Reopen {}", b + 1),
                reopen_at,
                100,
                true,
                &mut next_id,
                x,
                y,
                z + 20.0,
            );
            reopen.set_targets(vec![open]);
            let reopen = stash(&mut logic, reopen);
            let mut targets = vec![close];
            if !reopens.is_empty() {
                // A later quiet spell starting before an earlier one ends:
                // the earlier reopen must not cut it short.
                let mut cancel = deactivate(
                    &format!("Scramble Keep Quiet {}", b + 1),
                    &mut next_id,
                    x,
                    y,
                    z + 10.0,
                );
                affect(&mut cancel, reopens.clone());
                targets.push(stash(&mut logic, cancel));
            }
            let mut quiet = timer(
                &format!("Scramble Quiet {}", b + 1),
                quiet_secs(*time, SCRAMBLE_HOLD_S, slot_s),
                100,
                true,
                &mut next_id,
                x,
                y,
                z,
            );
            quiet.set_property(
                "Desc",
                format!("\"{QUIET_MARK_KEY}{time:.1} {QUIET_SLOT_KEY}{slot_s:.0}\""),
            );
            quiet.set_targets(targets);
            quiet_timers.push(stash(&mut logic, quiet));
            quiet_timers.push(reopen);
            reopens.push(reopen);
        }
    }

    let mut stop_ids = held;
    stop_ids.extend(release_ids);
    stop_ids.extend(mark_ids.iter().copied());
    let mut stop = deactivate(STOP_NAME, &mut next_id, x, y, z + 240.0);
    affect(&mut stop, stop_ids);
    let stop_id = stash(&mut logic, stop);
    let mut close = deactivate("Close Zones", &mut next_id, x, y, z + 260.0);
    let mut zones: Vec<i32> = copies.iter().flat_map(|c| zone_in_ids(&c.root)).collect();
    for copy in &copies {
        if copy.cap {
            zones.extend(zone_out_ids(&copy.root));
        }
    }
    affect(&mut close, zones);
    let close_id = stash(&mut logic, close);
    let mut window = timer(
        WINDOW_NAME,
        options.window_secs(),
        100,
        true,
        &mut next_id,
        x,
        y,
        z + 280.0,
    );
    let mut window_targets = vec![stop_id, close_id];
    for copy in &copies {
        if copy.cap {
            window_targets.push(copy.end);
        }
    }
    window.set_targets(window_targets);
    let window_id = stash(&mut logic, window);
    let mut trace = timer(TRACE_NAME, 0.0, 100, true, &mut next_id, x, y, z + 300.0);
    let route_s = copies.iter().map(|copy| copy.route_s).fold(0.0, f64::max);
    trace.set_property(
        "Desc",
        &format!(
            "\"Timer only. Each mark spawns with no check zone. A mark while the cap is full is missed. Longest route {route_s:.0} s.\""
        ),
    );
    let trace_id = stash(&mut logic, trace);
    let mut begin = mcu(
        "MCU_TR_MissionBegin",
        BEGIN_NAME,
        &mut next_id,
        x,
        y,
        z + 320.0,
    );
    begin.set_property("Enabled", "1");
    let mut begin_targets = vec![trace_id, window_id];
    begin_targets.extend(mark_ids);
    begin_targets.extend(quiet_timers);
    begin.set_targets(begin_targets);
    logic.push(begin);

    let mut logic_group = Il2Entity::new("Group");
    logic_group.index = Some(next_id);
    logic_group.set_property("Index", next_id.to_string());
    next_id += 1;
    logic_group.set_name(LOGIC_GROUP);
    logic_group.set_property("Desc", &options_desc(options));
    logic_group.children = logic;
    let _ = next_id;

    let mut out = Il2Entity::new("Group");
    out.index = Some(next_id);
    out.set_property("Index", next_id.to_string());
    out.set_name("Air Tasking");
    out.set_property("Desc", "\"\"");
    out.children = copies.into_iter().map(|c| c.root).collect();
    out.children.push(logic_group);
    disarm_illegal_enabled(&mut out);
    Ok(out)
}

/// Timer mode owns the launch and the cleanup. Zone IN still watches the
/// other coalition, but it does not bring the flight up. Zone Out still
/// turns itself off when that check clears, and it does not end the patrol
/// or arm the check again. The package window closes both zones and pulses
/// MISSION END.
fn rewire_cap_timer_zones(root: &mut Il2Entity) {
    let bring = bring_up_ids(root);
    let pulse = pulse_out_ids(root);
    let mission_end = root.find_by_name("MISSION END").and_then(|e| e.index);
    let cooldown = root.find_by_name("COOLDOWN").and_then(|e| e.index);
    let react_in = root
        .find_by_name("Zone In ReActivate")
        .and_then(|e| e.index);
    if let Some(zone) = root.find_by_name_mut("Zone IN") {
        zone.targets
            .retain(|id| !bring.contains(id) && !pulse.contains(id));
    }
    if let Some(zone) = root.find_by_name_mut("Zone Out") {
        zone.targets.retain(|id| {
            Some(*id) != mission_end && Some(*id) != cooldown && Some(*id) != react_in
        });
        zone.set_property("Enabled", "0");
    }
}

fn ids_named(root: &Il2Entity, block: &str, name: &str) -> Vec<i32> {
    let mut ids = Vec::new();
    root.for_each(&mut |entity| {
        if entity.block_type == block && entity.name() == Some(name) {
            if let Some(id) = entity.index {
                ids.push(id);
            }
        }
    });
    ids
}

fn zone_out_ids(root: &Il2Entity) -> Vec<i32> {
    ids_named(root, "MCU_CheckZone", "Zone Out")
}

pub(crate) fn bring_up_ids(root: &Il2Entity) -> Vec<i32> {
    let mut ids = Vec::new();
    root.for_each(&mut |e| {
        if e.block_type == "MCU_Timer"
            && matches!(e.name(), Some("MISSION BEGIN") | Some("SPAWN UNITS"))
        {
            if let Some(id) = e.index {
                ids.push(id);
            }
        }
    });
    ids
}

fn pulse_out_ids(root: &Il2Entity) -> Vec<i32> {
    let mut ids = Vec::new();
    root.for_each(&mut |e| {
        if e.block_type == "MCU_Timer" && e.name() == Some("PULSE OUT") {
            if let Some(id) = e.index {
                ids.push(id);
            }
        }
    });
    ids
}

/// Clone `plans` into one Air Tasking group and wire the queue.
pub fn link_air_task(plans: &[AirTaskInput], options: &AirOptions) -> Result<Il2Entity, String> {
    link_air_task_with(plans, options, (0, 0))
}

/// [`link_air_task`] with `scrambles` (NATO, DPRK) proxy plans in the
/// per-side "Active at once" credits (on a timer only), so airbase
/// scrambles and sorties share one cap.
pub fn link_air_task_with(
    plans: &[AirTaskInput],
    options: &AirOptions,
    scrambles: (usize, usize),
) -> Result<Il2Entity, String> {
    if plans.is_empty() {
        return Err("add at least one sortie".into());
    }
    let options = clamped(options);
    if options.trigger == AirTrigger::Clock {
        return link_timer_only(plans, &options, scrambles);
    }
    let n = plans.len();
    let mut wanted: Vec<(Vec<i32>, i32)> = Vec::with_capacity(n);
    for (i, plan) in plans.iter().enumerate() {
        let zones = zone_in_ids(&plan.root);
        if zones.is_empty() {
            return Err(format!("plan {} has no Zone IN", i + 1));
        }
        let end =
            end_timer_id(&plan.root).ok_or_else(|| format!("plan {} has no end timer", i + 1))?;
        wanted.push((zones, end));
    }

    let mut next_id = plans
        .iter()
        .map(|p| p.root.max_index())
        .max()
        .unwrap_or(0)
        .saturating_add(1);

    let anchor = find_ref(&plans[0].root, wanted[0].0[0])
        .map(pos_of)
        .unwrap_or((0.0, 0.0, 0.0));

    struct Copy {
        root: Il2Entity,
        zones: Vec<i32>,
        end: i32,
        nato: bool,
        /// What Zone IN would start. A timer launch fires these directly.
        start_targets: Vec<i32>,
    }
    let mut copies: Vec<Copy> = Vec::with_capacity(n);
    for (i, plan) in plans.iter().enumerate() {
        let (mut clone, id_map) = duplicate_template(&plan.root, &mut next_id);
        let base = plan.root.name().unwrap_or(plan.label.as_str());
        let copies_of_base = plans
            .iter()
            .filter(|other| other.root.name().unwrap_or(other.label.as_str()) == base)
            .count();
        if copies_of_base > 1 {
            let ord = plans
                .iter()
                .take(i + 1)
                .filter(|other| other.root.name().unwrap_or(other.label.as_str()) == base)
                .count();
            clone.set_name(&format!("{base} [{ord}]"));
        } else {
            clone.set_name(base);
        }
        silence_template_begin(&mut clone);
        let zones = map_ids(&wanted[i].0, &id_map)
            .ok_or_else(|| format!("plan {} Zone IN was lost while cloning", i + 1))?;
        let end = *id_map
            .get(&wanted[i].1)
            .ok_or_else(|| format!("plan {} end timer was lost while cloning", i + 1))?;
        // The template Mission Begin no longer pulses Zone IN. A Mission Begin
        // still runs when Enabled is 0, so its targets are cleared instead.
        for id in &zones {
            if let Some(zone) = find_mut(&mut clone, *id) {
                zone.set_property("Enabled", "0");
            }
        }
        let start_targets = zones
            .iter()
            .filter_map(|id| find_ref(&clone, *id).map(|zone| zone.targets.clone()))
            .flatten()
            .collect();
        copies.push(Copy {
            nato: plan_is_nato(&clone),
            start_targets,
            root: clone,
            zones,
            end,
        });
    }

    let weights: Vec<i32> = plans.iter().map(|p| p.weight.max(1)).collect();
    let (ax, ay, az) = anchor;
    let at = |col: usize, row: usize| (ax + col as f64 * 50.0, ay, az + 200.0 + row as f64 * 30.0);

    let mut logic: Vec<Il2Entity> = Vec::new();

    // Per-plan open, live, budget gate, and player area.
    let mut open_zone = Vec::with_capacity(n);
    let mut pulse_zone = Vec::with_capacity(n);
    let mut live = Vec::with_capacity(n);
    let mut arm_live = Vec::with_capacity(n);
    let mut pause_live = Vec::with_capacity(n);
    let mut extend = Vec::with_capacity(n);
    let mut gate = Vec::with_capacity(n);
    let mut slot = Vec::with_capacity(n);
    let mut arm_slot = Vec::with_capacity(n);
    let mut disarm_live = Vec::with_capacity(n);
    // Zone mode: these fire when a player enters, not when the mark only arms the area.
    let mut launch_on_zone: Vec<(usize, Vec<i32>)> = Vec::new();

    for p in 0..n {
        let (x, y, z) = at(p, 0);
        let mut open = activate(&format!("Plan {} Open Zone", p + 1), &mut next_id, x, y, z);
        affect(&mut open, copies[p].zones.clone());
        open_zone.push(stash(&mut logic, open));
        let mut pulse = timer(
            &format!("Plan {} Pulse Zone", p + 1),
            0.1,
            100,
            true,
            &mut next_id,
            x,
            y,
            z + 10.0,
        );
        pulse.set_targets(copies[p].zones.clone());
        pulse_zone.push(stash(&mut logic, pulse));
        let mut lived = timer(
            &format!("Plan {} Live", p + 1),
            1.0,
            100,
            false,
            &mut next_id,
            x,
            y,
            z + 20.0,
        );
        lived.set_targets(vec![copies[p].end]);
        live.push(stash(&mut logic, lived));
        let mut arm = activate(
            &format!("Plan {} Arm Live", p + 1),
            &mut next_id,
            x,
            y,
            z + 30.0,
        );
        affect(&mut arm, vec![live[p]]);
        arm_live.push(stash(&mut logic, arm));
        let mut pause = deactivate(
            &format!("Plan {} Pause Live", p + 1),
            &mut next_id,
            x,
            y,
            z + 40.0,
        );
        affect(&mut pause, vec![live[p]]);
        pause_live.push(stash(&mut logic, pause));
        let mut ext = timer(
            &format!("Plan {} {EXTEND_WORD}", p + 1),
            (options.extension_min as f64) * 60.0,
            100,
            true,
            &mut next_id,
            x,
            y,
            z + 50.0,
        );
        ext.set_targets(vec![arm_live[p]]);
        extend.push(stash(&mut logic, ext));
        let mut gated = timer(
            &format!("Plan {} Gate", p + 1),
            0.0,
            100,
            true,
            &mut next_id,
            x,
            y,
            z + 60.0,
        );
        // A timer mark starts the flight. A zone mark only arms Zone IN, and
        // a window of one period closes it again if nobody enters.
        let mut launch = Vec::new();
        if options.extension_min > 0 {
            launch.push(pause_live[p]);
            launch.push(extend[p]);
        } else {
            launch.push(arm_live[p]);
        }
        if options.trigger == AirTrigger::Clock {
            let mut started = timer(
                &format!("Plan {} Start", p + 1),
                0.1,
                100,
                true,
                &mut next_id,
                x,
                y,
                z + 95.0,
            );
            started.set_targets(copies[p].start_targets.clone());
            launch.push(stash(&mut logic, started));
            gated.set_targets(launch);
        } else {
            let mut close_one = deactivate(
                &format!("Plan {} Close Zone", p + 1),
                &mut next_id,
                x,
                y,
                z + 95.0,
            );
            affect(&mut close_one, copies[p].zones.clone());
            let close_one = stash(&mut logic, close_one);
            let mut zone_window = timer(
                &format!("Plan {} Zone Window", p + 1),
                options.zone_open_secs(),
                100,
                false,
                &mut next_id,
                x,
                y,
                z + 100.0,
            );
            zone_window.set_targets(vec![close_one]);
            let zone_window = stash(&mut logic, zone_window);
            let mut arm_window = activate(
                &format!("Plan {} Arm Zone Window", p + 1),
                &mut next_id,
                x,
                y,
                z + 105.0,
            );
            affect(&mut arm_window, vec![zone_window]);
            let arm_window = stash(&mut logic, arm_window);
            gated.set_targets(vec![open_zone[p], pulse_zone[p], arm_window, zone_window]);
            launch_on_zone.push((p, launch));
        }
        gate.push(stash(&mut logic, gated));
        let mut ready = timer(
            &format!("Slot {} Ready", p + 1),
            0.0,
            100,
            n == 1,
            &mut next_id,
            x,
            y,
            z + 70.0,
        );
        ready.set_targets(vec![gate[p]]);
        slot.push(stash(&mut logic, ready));
        let mut arm_ready = activate(&format!("Arm Slot {}", p + 1), &mut next_id, x, y, z + 80.0);
        affect(&mut arm_ready, vec![slot[p]]);
        arm_slot.push(stash(&mut logic, arm_ready));
        let mut disarm = deactivate(
            &format!("Plan {} Disarm Live", p + 1),
            &mut next_id,
            x,
            y,
            z + 90.0,
        );
        affect(&mut disarm, vec![live[p]]);
        disarm_live.push(stash(&mut logic, disarm));
    }

    // Per-side budget. A real launch ticks that side's counter. At zero the
    // side's gates switch off, so the other side can still be released.
    // Arming a zone does not spend the budget: the player still has to enter.
    // gates switch off, so the other side can still be released.
    let nato_plans: Vec<usize> = (0..n).filter(|&p| copies[p].nato).collect();
    let dprk_plans: Vec<usize> = (0..n).filter(|&p| !copies[p].nato).collect();
    let (x, y, z) = at(0, 4);
    let nato_budget = stash(
        &mut logic,
        counter("NATO Budget", options.budget, &mut next_id, x, y, z),
    );
    let dprk_budget = stash(
        &mut logic,
        counter("DPRK Budget", options.budget, &mut next_id, x + 40.0, y, z),
    );
    let mut nato_closed = deactivate("NATO Budget Closed", &mut next_id, x, y, z + 20.0);
    affect(
        &mut nato_closed,
        nato_plans.iter().map(|&p| gate[p]).collect(),
    );
    let nato_closed = stash(&mut logic, nato_closed);
    let mut dprk_closed = deactivate("DPRK Budget Closed", &mut next_id, x + 40.0, y, z + 20.0);
    affect(
        &mut dprk_closed,
        dprk_plans.iter().map(|&p| gate[p]).collect(),
    );
    let dprk_closed = stash(&mut logic, dprk_closed);
    set_targets_on(&mut logic, nato_budget, vec![nato_closed]);
    set_targets_on(&mut logic, dprk_budget, vec![dprk_closed]);
    let mut nato_release = activate("NATO Release", &mut next_id, x, y, z + 40.0);
    affect(
        &mut nato_release,
        nato_plans.iter().map(|&p| gate[p]).collect(),
    );
    let nato_release = stash(&mut logic, nato_release);
    let mut dprk_release = activate("DPRK Release", &mut next_id, x + 40.0, y, z + 40.0);
    affect(
        &mut dprk_release,
        dprk_plans.iter().map(|&p| gate[p]).collect(),
    );
    let dprk_release = stash(&mut logic, dprk_release);
    let mut off_slots = deactivate("Off Slots", &mut next_id, x, y, z + 60.0);
    affect(&mut off_slots, slot.clone());
    let off_slots = stash(&mut logic, off_slots);
    for p in 0..n {
        let budget = if copies[p].nato {
            nato_budget
        } else {
            dprk_budget
        };
        if options.trigger == AirTrigger::Clock {
            let mut targets = entity_targets(&logic, gate[p]);
            targets.push(budget);
            targets.push(off_slots);
            set_targets_on(&mut logic, gate[p], targets);
        }
    }
    for (p, mut launch) in launch_on_zone {
        let budget = if copies[p].nato {
            nato_budget
        } else {
            dprk_budget
        };
        launch.push(budget);
        launch.push(off_slots);
        let zones = copies[p].zones.clone();
        for id in zones {
            if let Some(zone) = find_mut(&mut copies[p].root, id) {
                for target in &launch {
                    zone.append_target(*target);
                }
            }
        }
    }

    // Clock: first delay, then a quiet slot, then the zone chance.
    let (x, y, z) = at(1, 6);
    let mut period = timer(
        "Period",
        (options.period_min as f64) * 60.0,
        100,
        true,
        &mut next_id,
        x,
        y,
        z,
    );
    let period_id = period.index.unwrap();
    let mut quiet = timer(
        QUIET_SLOT,
        0.2,
        options.quiet_pct as i32,
        true,
        &mut next_id,
        x,
        y,
        z + 20.0,
    );
    let quiet_id = quiet.index.unwrap();
    let mut quiet_pass = timer("Quiet Pass", 0.5, 100, true, &mut next_id, x, y, z + 40.0);
    let quiet_pass_id = quiet_pass.index.unwrap();
    let mut off_quiet_pass = deactivate("Off Quiet Pass", &mut next_id, x, y, z + 60.0);
    affect(&mut off_quiet_pass, vec![quiet_pass_id]);
    let off_quiet_pass_id = off_quiet_pass.index.unwrap();
    let mut chance = timer(
        ZONE_CHANCE,
        0.2,
        options.zone_chance_pct as i32,
        true,
        &mut next_id,
        x,
        y,
        z + 80.0,
    );
    let chance_id = chance.index.unwrap();
    let mut miss = timer("Zone Miss", 0.5, 100, true, &mut next_id, x, y, z + 100.0);
    let miss_id = miss.index.unwrap();
    let mut off_miss = deactivate("Off Zone Miss", &mut next_id, x, y, z + 120.0);
    affect(&mut off_miss, vec![miss_id]);
    let off_miss_id = off_miss.index.unwrap();
    let mut force = timer(FORCE_HOT, 0.0, 100, true, &mut next_id, x, y, z + 140.0);
    force.set_targets(slot.clone());
    let force_id = force.index.unwrap();
    chance.set_targets(vec![off_miss_id, force_id]);
    miss.set_targets(vec![period_id]);
    quiet.set_targets(vec![off_quiet_pass_id, period_id]);
    quiet_pass.set_targets(vec![chance_id, miss_id]);
    period.set_targets(vec![quiet_id, quiet_pass_id]);
    let mut clock = timer(
        CLOCK_FIRST,
        (options.first_delay_min as f64) * 60.0,
        100,
        true,
        &mut next_id,
        x,
        y,
        z + 180.0,
    );
    clock.set_targets(vec![quiet_id, quiet_pass_id]);
    let clock_id = clock.index.unwrap();
    logic.push(period);
    logic.push(quiet);
    logic.push(quiet_pass);
    logic.push(off_quiet_pass);
    logic.push(chance);
    logic.push(miss);
    logic.push(off_miss);
    logic.push(force);
    logic.push(clock);

    // Both modes wait for the clock. A zone mark arms the area; it does not
    // start the flight by itself.
    let spawn_start = clock_id;

    // One-shot permutation. Stage 1 claims the first sortie. Each later stage
    // claims a different one. A taken sortie's later roll is off, so the pass
    // skips it. The sweep is the 100% fallback when the last roll was taken.
    let mut hold: Vec<Vec<i32>> = Vec::new();
    let mut open_relay: Vec<Vec<i32>> = Vec::new();
    let mut stage_start: Vec<i32> = Vec::new();
    if n >= 2 {
        let handoffs = n - 1;
        for h in 0..handoffs {
            let mut holds = Vec::with_capacity(n);
            let mut opens = Vec::with_capacity(n);
            for p in 0..n {
                let (x, y, z) = at(p, 10 + h);
                let rel = timer(
                    &format!("Hold {} Plan {}", h + 1, p + 1),
                    0.0,
                    100,
                    false,
                    &mut next_id,
                    x,
                    y,
                    z,
                );
                holds.push(stash(&mut logic, rel));
                let mut op = timer(
                    &format!("Open {} Plan {}", h + 1, p + 1),
                    0.0,
                    100,
                    false,
                    &mut next_id,
                    x,
                    y,
                    z + 15.0,
                );
                op.set_targets(vec![gate[p]]);
                opens.push(stash(&mut logic, op));
            }
            for p in 0..n {
                let mut off_hold = deactivate(
                    &format!("Off Hold {} Plan {}", h + 1, p + 1),
                    &mut next_id,
                    ax,
                    ay,
                    az,
                );
                affect(&mut off_hold, vec![holds[p]]);
                let off_hold = stash(&mut logic, off_hold);
                let mut targets = opens.clone();
                targets.push(off_hold);
                set_targets_on(&mut logic, holds[p], targets);
            }
            hold.push(holds);
            open_relay.push(opens);
        }

        let mut roll = vec![vec![0; n]; n];
        let mut pass = vec![vec![0; n]; n];
        let mut claim = vec![vec![0; n]; n];
        let mut sweep = vec![vec![0; n]; n];
        let mut skip = vec![vec![0; n]; n];
        let mut off_roll = vec![vec![0; n]; n];
        let mut off_sweep = vec![vec![0; n]; n];
        let mut off_pass = vec![vec![0; n]; n];
        let mut off_skip = vec![vec![0; n]; n];
        let mut arm_claim = vec![vec![0; n]; n];
        let mut stop_sweep = vec![0; n];

        for s in 0..n {
            let (sx, sy, sz) = at(0, 20 + s * 3);
            for p in 0..n {
                let pct = weighted_pct(p, &weights);
                let (x, y, z) = at(p, 20 + s * 3);
                roll[s][p] = stash(
                    &mut logic,
                    timer(
                        &format!("Stage {} Plan {} Roll", s + 1, p + 1),
                        0.2,
                        pct,
                        true,
                        &mut next_id,
                        x,
                        y,
                        z,
                    ),
                );
                pass[s][p] = stash(
                    &mut logic,
                    timer(
                        &format!("Stage {} Plan {} Pass", s + 1, p + 1),
                        0.5,
                        100,
                        true,
                        &mut next_id,
                        x,
                        y,
                        z + 8.0,
                    ),
                );
                // The claim stays on. It is only targeted by a roll or sweep that
                // already succeeded. Starting it off and arming it in that same
                // target list drops the pulse, so the clock never starts.
                claim[s][p] = stash(
                    &mut logic,
                    timer(
                        &format!("Stage {} Plan {} Claim", s + 1, p + 1),
                        0.0,
                        100,
                        true,
                        &mut next_id,
                        x,
                        y,
                        z + 16.0,
                    ),
                );
                sweep[s][p] = stash(
                    &mut logic,
                    timer(
                        &format!("Stage {} Sweep {}", s + 1, p + 1),
                        0.2,
                        100,
                        true,
                        &mut next_id,
                        x,
                        y,
                        z + 24.0,
                    ),
                );
                skip[s][p] = stash(
                    &mut logic,
                    timer(
                        &format!("Stage {} Sweep {} Skip", s + 1, p + 1),
                        0.5,
                        100,
                        true,
                        &mut next_id,
                        x,
                        y,
                        z + 32.0,
                    ),
                );
                off_roll[s][p] = stash(
                    &mut logic,
                    deactivate(
                        &format!("Off Stage {} Plan {} Roll", s + 1, p + 1),
                        &mut next_id,
                        x,
                        y,
                        z + 40.0,
                    ),
                );
                off_sweep[s][p] = stash(
                    &mut logic,
                    deactivate(
                        &format!("Off Stage {} Plan {} Sweep", s + 1, p + 1),
                        &mut next_id,
                        x,
                        y,
                        z + 48.0,
                    ),
                );
                off_pass[s][p] = stash(
                    &mut logic,
                    deactivate(
                        &format!("Off Stage {} Plan {} Pass", s + 1, p + 1),
                        &mut next_id,
                        x,
                        y,
                        z + 56.0,
                    ),
                );
                off_skip[s][p] = stash(
                    &mut logic,
                    deactivate(
                        &format!("Off Stage {} Sweep {} Skip", s + 1, p + 1),
                        &mut next_id,
                        x,
                        y,
                        z + 64.0,
                    ),
                );
                arm_claim[s][p] = stash(
                    &mut logic,
                    activate(
                        &format!("Arm Stage {} Plan {} Claim", s + 1, p + 1),
                        &mut next_id,
                        x,
                        y,
                        z + 72.0,
                    ),
                );
            }
            stop_sweep[s] = stash(
                &mut logic,
                deactivate(
                    &format!("Stage {} Stop Sweep", s + 1),
                    &mut next_id,
                    sx,
                    sy,
                    sz + 80.0,
                ),
            );
            stage_start.push(stash(
                &mut logic,
                timer(
                    &format!("Stage {} Start", s + 1),
                    0.0,
                    100,
                    true,
                    &mut next_id,
                    sx,
                    sy,
                    sz + 88.0,
                ),
            ));
        }

        for s in 0..n {
            set_affected_on(&mut logic, stop_sweep[s], sweep[s].clone());
            set_targets_on(&mut logic, stage_start[s], vec![roll[s][0], pass[s][0]]);
            for p in 0..n {
                set_affected_on(&mut logic, off_roll[s][p], vec![roll[s][p]]);
                set_affected_on(&mut logic, off_sweep[s][p], vec![sweep[s][p]]);
                set_affected_on(&mut logic, off_pass[s][p], vec![pass[s][p]]);
                set_affected_on(&mut logic, off_skip[s][p], vec![skip[s][p]]);
                set_affected_on(&mut logic, arm_claim[s][p], vec![claim[s][p]]);
                set_targets_on(
                    &mut logic,
                    roll[s][p],
                    vec![off_pass[s][p], stop_sweep[s], arm_claim[s][p], claim[s][p]],
                );
                let next_pass = if p + 1 < n {
                    vec![roll[s][p + 1], pass[s][p + 1]]
                } else {
                    vec![sweep[s][0], skip[s][0]]
                };
                set_targets_on(&mut logic, pass[s][p], next_pass);
                set_targets_on(
                    &mut logic,
                    sweep[s][p],
                    vec![off_skip[s][p], arm_claim[s][p], claim[s][p]],
                );
                let next_skip = if p + 1 < n {
                    vec![sweep[s][p + 1], skip[s][p + 1]]
                } else {
                    Vec::new()
                };
                set_targets_on(&mut logic, skip[s][p], next_skip);

                let mut targets = Vec::new();
                for later in (s + 1)..n {
                    targets.push(off_roll[later][p]);
                    targets.push(off_sweep[later][p]);
                }
                if s == 0 {
                    targets.push(arm_slot[p]);
                    if n > 1 {
                        let arm_hold = stash(
                            &mut logic,
                            activate(
                                &format!("Arm Hold 1 Plan {}", p + 1),
                                &mut next_id,
                                ax,
                                ay,
                                az,
                            ),
                        );
                        set_affected_on(&mut logic, arm_hold, vec![hold[0][p]]);
                        targets.push(arm_hold);
                    }
                    targets.push(spawn_start);
                } else {
                    let arm_open = stash(
                        &mut logic,
                        activate(
                            &format!("Arm Open {} Plan {}", s, p + 1),
                            &mut next_id,
                            ax,
                            ay,
                            az,
                        ),
                    );
                    set_affected_on(&mut logic, arm_open, vec![open_relay[s - 1][p]]);
                    targets.push(arm_open);
                    if s < n - 1 {
                        let arm_hold = stash(
                            &mut logic,
                            activate(
                                &format!("Arm Hold {} Plan {}", s + 1, p + 1),
                                &mut next_id,
                                ax,
                                ay,
                                az,
                            ),
                        );
                        set_affected_on(&mut logic, arm_hold, vec![hold[s][p]]);
                        targets.push(arm_hold);
                    }
                }
                if s + 1 < n {
                    targets.push(stage_start[s + 1]);
                }
                set_targets_on(&mut logic, claim[s][p], targets);
            }
        }
    }

    // The order is fixed at mission start. Each finished sortie arms only its
    // own advance. The next clock mark fires that advance, which opens the
    // next sortie. A mark does not open the next flight by itself.
    let (x, y, z) = at(3, 8);
    let mut advance_ids = Vec::with_capacity(n);
    let mut arm_advance = Vec::with_capacity(n);
    for p in 0..n {
        let mut adv = timer(
            &format!("Advance {}", p + 1),
            0.0,
            100,
            false,
            &mut next_id,
            x + p as f64 * 40.0,
            y,
            z,
        );
        let adv_id = adv.index.unwrap();
        let mut off = deactivate(
            &format!("Advance {} Off", p + 1),
            &mut next_id,
            x + p as f64 * 40.0,
            y,
            z + 15.0,
        );
        affect(&mut off, vec![adv_id]);
        let off_id = stash(&mut logic, off);
        let mut targets: Vec<i32> = hold.iter().map(|row| row[p]).collect();
        targets.push(off_id);
        adv.set_targets(targets);
        advance_ids.push(stash(&mut logic, adv));
        let mut arm = activate(
            &format!("Arm Advance {}", p + 1),
            &mut next_id,
            x + p as f64 * 40.0,
            y,
            z + 30.0,
        );
        affect(&mut arm, vec![adv_id]);
        arm_advance.push(stash(&mut logic, arm));
    }
    let mut force_targets = slot.clone();
    force_targets.extend(advance_ids.iter().copied());
    force_targets.push(period_id);
    set_targets_on(&mut logic, force_id, force_targets);

    let all_zones: Vec<i32> = copies.iter().flat_map(|c| c.zones.clone()).collect();
    let (x, y, z) = at(2, 8);
    let mut close_zones = deactivate("Close Zones", &mut next_id, x, y, z);
    affect(&mut close_zones, all_zones);
    let close_zones_id = stash(&mut logic, close_zones);

    let mut stop_targets = Vec::new();
    stop_targets.extend(slot.iter().copied());
    stop_targets.extend(gate.iter().copied());
    stop_targets.extend(hold.iter().flatten().copied());
    stop_targets.extend(open_relay.iter().flatten().copied());
    stop_targets.extend([clock_id, quiet_pass_id, chance_id, force_id, period_id]);
    stop_targets.extend(advance_ids.iter().copied());
    let mut stop = deactivate(STOP_NAME, &mut next_id, x, y, z + 20.0);
    affect(&mut stop, stop_targets);
    let stop_id = stash(&mut logic, stop);

    // The mission window. It switches the relays off, closes every Zone IN,
    // then pulses the running plan's end timer one second later. That cleanup
    // cannot open the next sortie: the advances are already off.
    let mut window = timer(
        WINDOW_NAME,
        options.window_secs(),
        100,
        true,
        &mut next_id,
        x,
        y,
        z + 40.0,
    );
    let mut window_targets = vec![stop_id, close_zones_id];
    window_targets.extend(live.iter().copied());
    window.set_targets(window_targets);
    let window_id = stash(&mut logic, window);

    let mut trace = timer(TRACE_NAME, 0.0, 100, true, &mut next_id, x, y, z + 60.0);
    trace.set_property(
        "Desc",
        "\"Clock First, Quiet Slot, Zone Chance, Force Hot, Slot Ready, then the flight or Zone IN. MISSION END arms the next mark. PACKAGE WINDOW stops advances.\"",
    );
    let trace_id = stash(&mut logic, trace);

    let mut begin = mcu(
        "MCU_TR_MissionBegin",
        BEGIN_NAME,
        &mut next_id,
        x,
        y,
        z + 80.0,
    );
    begin.set_property("Enabled", "1");
    let mut begin_targets = vec![trace_id, window_id];
    if n >= 2 {
        begin_targets.push(stage_start[0]);
    } else {
        begin_targets.push(spawn_start);
    }
    begin.set_targets(begin_targets);
    logic.push(begin);

    for p in 0..n {
        let release = if copies[p].nato {
            nato_release
        } else {
            dprk_release
        };
        let end_targets = vec![release, disarm_live[p], arm_advance[p]];
        let end_id = copies[p].end;
        if let Some(node) = find_mut(&mut copies[p].root, end_id) {
            for id in end_targets {
                node.append_target(id);
            }
        }
    }

    let mut logic_group = Il2Entity::new("Group");
    logic_group.index = Some(next_id);
    logic_group.set_property("Index", next_id.to_string());
    next_id += 1;
    logic_group.set_name(LOGIC_GROUP);
    logic_group.set_property("Desc", &options_desc(&options));
    logic_group.children = logic;

    let mut out = Il2Entity::new("Group");
    out.index = Some(next_id);
    out.set_property("Index", next_id.to_string());
    out.set_name("Air Tasking");
    out.set_property("Desc", "\"\"");
    out.children = copies.into_iter().map(|c| c.root).collect();
    out.children.push(logic_group);
    disarm_illegal_enabled(&mut out);
    Ok(out)
}

/// The editor loads `Enabled` on translators and entities. On a timer, checkzone,
/// activate, deactivate, or counter the same line fails the group import.
/// Objects marked `Enabled = 0` are turned off by Disarm At Start, which Mission
/// Begin runs before the clock, so a closed zone still drops the template pulse.
/// A claim is not in that set: the roll triggers it in the same breath as the
/// arm, and the game drops that pulse.
fn disarm_illegal_enabled(root: &mut Il2Entity) {
    let mut off = Vec::new();
    collect_disabled(&mut root.children, &mut off);
    if off.is_empty() {
        return;
    }
    let mut next = root.max_index().saturating_add(1);
    let Some(logic) = root
        .children
        .iter_mut()
        .find(|child| child.name() == Some(LOGIC_GROUP))
    else {
        return;
    };
    let (x, y, z) = logic
        .find_by_name(BEGIN_NAME)
        .map(pos_of)
        .unwrap_or((0.0, 0.0, 0.0));
    let mut disarm = deactivate(DISARM_START, &mut next, x, y, z);
    affect(&mut disarm, off);
    let disarm_id = disarm.index.unwrap();
    if let Some(begin) = logic.find_by_name_mut(BEGIN_NAME) {
        let mut targets = vec![disarm_id];
        targets.extend(begin.targets.iter().copied());
        begin.set_targets(targets);
    }
    logic.children.push(disarm);
}

fn collect_disabled(nodes: &mut [Il2Entity], off: &mut Vec<i32>) {
    for node in nodes {
        if !editor_keeps_enabled(&node.block_type) {
            if let Some(value) = node.property("Enabled").map(str::to_string) {
                node.properties.retain(|(key, _)| key != "Enabled");
                if value == "0" {
                    if let Some(id) = node.index {
                        off.push(id);
                    }
                }
            }
        }
        collect_disabled(&mut node.children, off);
    }
}

/// Block types whose saved form includes `Enabled`. Everything else loses the key.
fn editor_keeps_enabled(block: &str) -> bool {
    matches!(
        block,
        "MCU_TR_Entity"
            | "MCU_TR_MissionBegin"
            | "MCU_Icon"
            | "MCU_DateTime"
            | "MCU_TR_TaxiGraph"
            | "MCU_TR_InfluenceArea"
            | "MCU_TR_CustomTrigger"
            | "MCU_TR_ComplexTrigger"
    )
}

fn clamped(options: &AirOptions) -> AirOptions {
    let mut o = options.clone();
    o.quiet_pct = o.quiet_pct.min(100);
    o.zone_chance_pct = o.zone_chance_pct.min(100);
    o.budget = o.budget.max(1);
    o.nato_active = o.nato_active.max(1);
    o.dprk_active = o.dprk_active.max(1);
    o.period_min = o.period_min.max(1);
    o.window_min = o.window_min.clamp(5, 360);
    o
}

/// Arm checkzones that live outside this group, and close them with the package window.
///
/// Map export uses this so Exclusive Activation plans can fire only while the
/// mission window is open. Mission Begin turns the zones off. Clock First turns
/// them back on. The editor does not load `Enabled` on a checkzone.
pub fn bind_outside_zones(air: &mut Il2Entity, zone_ids: &[i32], next_id: &mut i32) {
    if zone_ids.is_empty() {
        return;
    }
    let Some(logic) = air
        .children
        .iter_mut()
        .find(|child| child.name() == Some(LOGIC_GROUP))
    else {
        return;
    };
    let (x, y, z) = logic
        .find_by_name(CLOCK_FIRST)
        .map(pos_of)
        .unwrap_or((0.0, 0.0, 0.0));
    let mut arm = activate("Arm Zone Plans", next_id, x, y, z + 15.0);
    affect(&mut arm, zone_ids.to_vec());
    drop_enabled(&mut arm);
    let arm_id = arm.index.unwrap();
    let mut pulse = timer("Pulse Zone Plans", 0.1, 100, true, next_id, x, y, z + 30.0);
    pulse.set_targets(zone_ids.to_vec());
    drop_enabled(&mut pulse);
    let pulse_id = pulse.index.unwrap();
    if let Some(clock) = logic.find_by_name_mut(CLOCK_FIRST) {
        clock.append_target(arm_id);
        clock.append_target(pulse_id);
    }
    if let Some(close) = logic.find_by_name_mut("Close Zones") {
        for id in zone_ids {
            append_affected(close, *id);
        }
    }
    // The editor will not load Enabled on a checkzone. Mission Begin turns
    // these zones off; Clock First's activate turns them back on.
    prepend_disarm(logic, zone_ids, next_id, x, y, z);
    logic.children.push(arm);
    logic.children.push(pulse);
}

fn drop_enabled(entity: &mut Il2Entity) {
    if !editor_keeps_enabled(&entity.block_type) {
        entity.properties.retain(|(key, _)| key != "Enabled");
    }
}

fn prepend_disarm(logic: &mut Il2Entity, ids: &[i32], next_id: &mut i32, x: f64, y: f64, z: f64) {
    if ids.is_empty() {
        return;
    }
    let disarm_id = if let Some(disarm) = logic.find_by_name_mut(DISARM_START) {
        for id in ids {
            append_affected(disarm, *id);
        }
        disarm.index
    } else {
        let mut disarm = deactivate(DISARM_START, next_id, x, y, z);
        affect(&mut disarm, ids.to_vec());
        let id = disarm.index;
        logic.children.push(disarm);
        id
    };
    let Some(disarm_id) = disarm_id else {
        return;
    };
    if let Some(begin) = logic.find_by_name_mut(BEGIN_NAME) {
        if !begin.targets.contains(&disarm_id) {
            let mut targets = vec![disarm_id];
            targets.extend(begin.targets.iter().copied());
            begin.set_targets(targets);
        }
    }
}

fn catalog_plane(script_part: &str) -> Result<crate::template::CatalogUnit, String> {
    let cat = CATALOG.get_or_init(bundled_catalog);
    let needle = script_part.to_ascii_lowercase();
    cat.iter()
        .find(|u| u.script.to_ascii_lowercase().contains(&needle))
        .cloned()
        .ok_or_else(|| format!("no aircraft matching {script_part} in the catalog"))
}

static CATALOG: OnceLock<Vec<crate::template::CatalogUnit>> = OnceLock::new();

pub(crate) fn plan_is_nato(root: &Il2Entity) -> bool {
    let mut country = None;
    root.for_each(&mut |e| {
        if e.block_type == "Plane" && country.is_none() {
            country = e.property("Country").and_then(|v| v.parse().ok());
        }
    });
    country.unwrap_or(501) / 100 == 6
}

fn weighted_pct(index: usize, weights: &[i32]) -> i32 {
    let rest: i32 = weights[index..]
        .iter()
        .copied()
        .map(|w| w.max(1))
        .sum::<i32>()
        .max(1);
    let w = weights[index].max(1);
    ((100 * w + rest / 2) / rest).clamp(1, 100)
}

fn stash(logic: &mut Vec<Il2Entity>, entity: Il2Entity) -> i32 {
    let id = entity.index.expect("mcu index");
    logic.push(entity);
    id
}

fn entity_targets(logic: &[Il2Entity], id: i32) -> Vec<i32> {
    logic
        .iter()
        .find(|e| e.index == Some(id))
        .map(|e| e.targets.clone())
        .unwrap_or_default()
}

fn set_targets_on(logic: &mut [Il2Entity], id: i32, targets: Vec<i32>) {
    if let Some(e) = logic.iter_mut().find(|e| e.index == Some(id)) {
        e.set_targets(targets);
    }
}

/// An activate or deactivate names the MCUs it toggles in both lists.
/// Checkzones follow Targets. Timers in the strike template follow Objects.
fn affect(entity: &mut Il2Entity, ids: Vec<i32>) {
    entity.set_targets(ids.clone());
    entity.set_objects(ids);
}

fn set_affected_on(logic: &mut [Il2Entity], id: i32, ids: Vec<i32>) {
    if let Some(e) = logic.iter_mut().find(|e| e.index == Some(id)) {
        affect(e, ids);
    }
}

fn append_affected(entity: &mut Il2Entity, id: i32) {
    entity.append_target(id);
    if entity.objects.contains(&id) {
        return;
    }
    let mut ids = entity.objects.clone();
    ids.push(id);
    entity.set_objects(ids);
}

pub(crate) fn zone_in_ids(root: &Il2Entity) -> Vec<i32> {
    let mut ids = Vec::new();
    root.for_each(&mut |e| {
        if e.block_type != "MCU_CheckZone" {
            return;
        }
        if is_zone_in_name(e.name().unwrap_or("")) {
            if let Some(id) = e.index {
                ids.push(id);
            }
        }
    });
    ids
}

fn is_zone_in_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("zone in") && !n.contains("out") && !n.contains("reactivat")
}

/// `MISSION END`, then a timer named `END`, then `Mission Complete`.
pub(crate) fn end_timer_id(root: &Il2Entity) -> Option<i32> {
    let mut mission_end = None;
    let mut end = None;
    let mut complete = None;
    root.for_each(&mut |e| {
        if e.block_type != "MCU_Timer" {
            return;
        }
        let Some(id) = e.index else {
            return;
        };
        let name = e.name().unwrap_or("");
        if name.eq_ignore_ascii_case("MISSION END") {
            mission_end.get_or_insert(id);
        } else if name.eq_ignore_ascii_case("END") {
            end.get_or_insert(id);
        } else if name.eq_ignore_ascii_case("Mission Complete") {
            complete.get_or_insert(id);
        }
    });
    mission_end.or(end).or(complete)
}

fn map_ids(ids: &[i32], id_map: &HashMap<i32, i32>) -> Option<Vec<i32>> {
    let mapped: Vec<i32> = ids
        .iter()
        .filter_map(|id| id_map.get(id).copied())
        .collect();
    (mapped.len() == ids.len()).then_some(mapped)
}

fn pos_of(entity: &Il2Entity) -> (f64, f64, f64) {
    let p = |key: &str| {
        entity
            .property(key)
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0)
    };
    (p("XPos"), p("YPos"), p("ZPos"))
}

fn find_ref(root: &Il2Entity, index: i32) -> Option<&Il2Entity> {
    if root.index == Some(index) {
        return Some(root);
    }
    root.children.iter().find_map(|c| find_ref(c, index))
}

fn find_mut(root: &mut Il2Entity, index: i32) -> Option<&mut Il2Entity> {
    if root.index == Some(index) {
        return Some(root);
    }
    for child in &mut root.children {
        if let Some(found) = find_mut(child, index) {
            return Some(found);
        }
    }
    None
}

fn mcu(kind: &str, name: &str, next_id: &mut i32, x: f64, y: f64, z: f64) -> Il2Entity {
    let mut e = Il2Entity::new(kind);
    let id = *next_id;
    *next_id += 1;
    e.index = Some(id);
    e.set_property("Index", id.to_string());
    e.set_name(name);
    e.set_property("Desc", "\"\"");
    e.set_targets(Vec::new());
    e.set_objects(Vec::new());
    e.set_property("XPos", format!("{x:.3}"));
    e.set_property("YPos", format!("{y:.3}"));
    e.set_property("ZPos", format!("{z:.3}"));
    e.set_property("XOri", "0");
    e.set_property("YOri", "0");
    e.set_property("ZOri", "0");
    if kind == "MCU_Timer" {
        e.set_property("Time", "0");
        e.set_property("Random", "100");
    }
    if kind == "MCU_TR_MissionBegin" {
        e.set_property("Enabled", "1");
    }
    e
}

/// When `Scramble Quiet` closes scrambles for a mark at `mark` s: a scramble
/// that starts just before then has handed its slot back, plus a launch gap.
pub fn quiet_secs(mark: f64, hold_s: f64, slot_s: f64) -> f64 {
    let at = mark - hold_s - LAUNCH_GAP_S;
    let at = if slot_s > 0.0 {
        (at / slot_s).floor() * slot_s
    } else {
        at
    };
    at.max(0.1)
}

/// Set every `Scramble Quiet n` for scrambles that hold their slot `hold_s`.
pub fn retime_scramble_quiet(root: &mut Il2Entity, hold_s: f64) {
    root.for_each_mut(&mut |e| {
        if e.block_type != "MCU_Timer"
            || !e.name().is_some_and(|n| n.starts_with("Scramble Quiet "))
        {
            return;
        }
        let desc = e
            .property("Desc")
            .unwrap_or("")
            .trim_matches('"')
            .to_string();
        let value = |key: &str| {
            desc.split_whitespace()
                .find_map(|part| part.strip_prefix(key))
                .and_then(|v| v.parse::<f64>().ok())
        };
        if let Some(mark) = value(QUIET_MARK_KEY) {
            let slot_s = value(QUIET_SLOT_KEY).unwrap_or(0.0);
            e.set_property("Time", format!("{:.1}", quiet_secs(mark, hold_s, slot_s)));
        }
    });
}

/// One scramble request's place in a credit pool.
pub struct ScrambleProxy {
    #[allow(dead_code)]
    pub gate: i32,
    /// Where the field's request goes: `Ask` (through the idle and quiet
    /// checks) when Air Tasking has one, else the gate.
    pub entry: i32,
    pub start: i32,
    /// What hands the credit back: the proxy plan's own Return timers, or
    /// Release Launches when one sortie at a time holds every launch.
    pub release: Vec<i32>,
}

/// Proxy plans for `nato`'s side, in order, from the group that holds the
/// most of them (Air Tasking Logic or Scramble Activation).
pub fn scramble_proxies(root: &Il2Entity, nato: bool) -> Vec<ScrambleProxy> {
    let side = if nato { "NATO" } else { "DPRK" };
    let mut best: Vec<ScrambleProxy> = Vec::new();
    let mut groups = Vec::new();
    root.for_each(&mut |e| {
        if e.block_type == "Group"
            && e.children.iter().any(|c| {
                c.name()
                    .is_some_and(|n| n.starts_with(&format!("{SCRAMBLE_PROXY} {side} Gate ")))
            })
        {
            groups.push(e.clone());
        }
    });
    for g in &groups {
        let named = |name: &str| {
            g.children
                .iter()
                .find(|c| c.name() == Some(name))
                .and_then(|c| c.index)
        };
        // The gate arms its own plan (`Arm Plan N`), whose Return timers are
        // `Plan N Return 1`, `Plan N Return 2` and so on.
        let release = |gate: i32| -> Vec<i32> {
            let plan = find_ref(g, gate).and_then(|e| {
                e.targets
                    .iter()
                    .filter_map(|id| find_ref(g, *id)?.name()?.strip_prefix("Arm Plan "))
                    .next()
            });
            match plan {
                Some(plan) => (1..)
                    .map_while(|i| named(&format!("Plan {plan} Return {i}")))
                    .collect(),
                None => named("Release Launches").into_iter().collect(),
            }
        };
        let found: Vec<ScrambleProxy> = (1..)
            .map_while(|k| {
                let gate = named(&format!("{SCRAMBLE_PROXY} {side} Gate {k}"))?;
                Some(ScrambleProxy {
                    gate,
                    entry: named(&format!("{SCRAMBLE_PROXY} {side} Ask {k}")).unwrap_or(gate),
                    start: named(&format!("{SCRAMBLE_PROXY} {side} Start {k}"))?,
                    release: release(gate),
                })
            })
            .collect();
        if found.len() > best.len() {
            best = found;
        }
    }
    best
}

/// A credit pool for scrambles alone (no Air Tasking on a timer in the
/// mission): `nato_active` / `dprk_active` credits per side, a proxy plan per
/// request. Starters and returns begin switched off, as in Air Tasking.
pub fn scramble_activation(
    options: &AirOptions,
    nato_n: usize,
    dprk_n: usize,
    anchor: (f64, f64),
    next_id: &mut i32,
) -> Il2Entity {
    let (x, z) = anchor;
    let y = 0.0;
    let at = |col: usize, row: usize| (x + 400.0 + row as f64 * 30.0, z + col as f64 * 50.0);
    let mut logic = Vec::new();
    let mut gate = Vec::new();
    let mut start = Vec::new();
    let mut sides = Vec::new();
    for (nato, count) in [(true, nato_n), (false, dprk_n)] {
        let side = if nato { "NATO" } else { "DPRK" };
        for k in 0..count {
            let (px, pz) = at(gate.len(), 0);
            let s = timer(
                &format!("{SCRAMBLE_PROXY} {side} Start {}", k + 1),
                0.0,
                100,
                true,
                next_id,
                px,
                y,
                pz,
            );
            start.push(stash(&mut logic, s));
            let g = timer(
                &format!("{SCRAMBLE_PROXY} {side} Gate {}", k + 1),
                0.0,
                100,
                true,
                next_id,
                px + 20.0,
                y,
                pz,
            );
            gate.push(stash(&mut logic, g));
            sides.push(nato);
        }
    }
    let nato: Vec<usize> = (0..gate.len()).filter(|&p| sides[p]).collect();
    let dprk: Vec<usize> = (0..gate.len()).filter(|&p| !sides[p]).collect();
    let (nx, nz) = at(0, 4);
    wire_side_active(
        &mut logic,
        next_id,
        nx,
        y,
        nz,
        "NATO",
        &nato,
        options.nato_active,
        &gate,
        &start,
    );
    let (dx, dz) = at(8, 4);
    wire_side_active(
        &mut logic,
        next_id,
        dx,
        y,
        dz,
        "DPRK",
        &dprk,
        options.dprk_active,
        &gate,
        &start,
    );
    let mut off = Vec::new();
    collect_disabled(&mut logic, &mut off);
    let mut disarm = deactivate(DISARM_START, next_id, x, y, z - 40.0);
    affect(&mut disarm, off);
    let disarm_id = stash(&mut logic, disarm);
    let mut begin = mcu(
        "MCU_TR_MissionBegin",
        "Scramble Activation Begin",
        next_id,
        x,
        y,
        z - 80.0,
    );
    begin.set_property("Enabled", "1");
    begin.set_targets(vec![disarm_id]);
    logic.push(begin);
    let mut group = Il2Entity::new("Group");
    group.index = Some(*next_id);
    group.set_property("Index", next_id.to_string());
    *next_id += 1;
    group.set_name(SCRAMBLE_GROUP);
    group.set_property(
        "Desc",
        format!(
            "\"Scrambles only: {} NATO and {} DPRK at once\"",
            options.nato_active.max(1),
            options.dprk_active.max(1)
        ),
    );
    group.children = logic;
    group
}

fn timer(
    name: &str,
    time: f64,
    random: i32,
    enabled: bool,
    next_id: &mut i32,
    x: f64,
    y: f64,
    z: f64,
) -> Il2Entity {
    let mut e = mcu("MCU_Timer", name, next_id, x, y, z);
    e.set_property("Time", format_secs(time));
    e.set_property("Random", random.to_string());
    e.set_property("Enabled", if enabled { "1" } else { "0" });
    e
}

fn activate(name: &str, next_id: &mut i32, x: f64, y: f64, z: f64) -> Il2Entity {
    mcu("MCU_Activate", name, next_id, x, y, z)
}

fn deactivate(name: &str, next_id: &mut i32, x: f64, y: f64, z: f64) -> Il2Entity {
    mcu("MCU_Deactivate", name, next_id, x, y, z)
}

fn counter(name: &str, count: u32, next_id: &mut i32, x: f64, y: f64, z: f64) -> Il2Entity {
    let mut e = mcu("MCU_Counter", name, next_id, x, y, z);
    e.set_property("Counter", count.to_string());
    e.set_property("Dropcount", "1");
    e
}

fn format_secs(s: f64) -> String {
    if (s - s.round()).abs() < 1e-9 {
        format!("{s:.0}")
    } else {
        format!("{s:.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_group_file;
    use crate::serialize::serialize_group;
    use crate::template::is_cap_group;

    fn one(name: &'static str, nato: bool) -> SortieDef {
        SortieDef {
            id: "test",
            name,
            side: if nato { "NATO" } else { "DPRK" },
            script_part: if nato { "f80c10" } else { "yak9p" },
            ships: 1,
            boxes: 1,
            country: if nato { 601 } else { 502 },
            skill: 2,
            nato,
        }
    }

    fn input(def: &SortieDef, index: usize, weight: i32) -> AirTaskInput {
        let root = build_sortie(def, default_target(index)).expect("sortie");
        AirTaskInput {
            label: def.name.to_string(),
            root,
            weight,
            duration_s: 0.0,
            runs: 1,
            spread: AirSpread::Even,
            start_min: None,
            slots: Vec::new(),
        }
    }

    fn linked(n: usize, options: &AirOptions) -> Il2Entity {
        let defs: Vec<SortieDef> = (0..n)
            .map(|i| {
                one(
                    if i % 2 == 0 {
                        "NATO strike"
                    } else {
                        "DPRK strike"
                    },
                    i % 2 == 0,
                )
            })
            .collect();
        let plans: Vec<AirTaskInput> = defs
            .iter()
            .enumerate()
            .map(|(i, def)| input(def, i, 1))
            .collect();
        link_air_task(&plans, options).expect("link")
    }

    fn collect<'a>(root: &'a Il2Entity, name: &str, out: &mut Vec<&'a Il2Entity>) {
        if root.name() == Some(name) {
            out.push(root);
        }
        for child in &root.children {
            collect(child, name, out);
        }
    }

    fn only<'a>(root: &'a Il2Entity, name: &str) -> &'a Il2Entity {
        let mut found = Vec::new();
        collect(root, name, &mut found);
        assert_eq!(found.len(), 1, "{name} count {}", found.len());
        found[0]
    }

    fn many<'a>(root: &'a Il2Entity, name: &str) -> Vec<&'a Il2Entity> {
        let mut found = Vec::new();
        collect(root, name, &mut found);
        found
    }

    fn find_id(root: &Il2Entity, id: i32) -> Option<&Il2Entity> {
        if root.index == Some(id) {
            return Some(root);
        }
        root.children.iter().find_map(|c| find_id(c, id))
    }

    fn names_of(root: &Il2Entity, ids: &[i32]) -> Vec<String> {
        ids.iter()
            .filter_map(|id| {
                find_id(root, *id)
                    .and_then(|e| e.name())
                    .map(str::to_string)
            })
            .collect()
    }

    fn b29_raid() -> SortieDef {
        builtin_library()
            .iter()
            .find(|def| def.id == "b29_raid")
            .expect("B-29 raid in the library")
            .clone()
    }

    fn prop_f(e: &Il2Entity, key: &str) -> f64 {
        e.property(key).and_then(|v| v.parse().ok()).unwrap_or(f64::NAN)
    }

    /// Box suffixes in wiring order: "", " 2", " 3", " 4".
    const BOXES: [&str; 4] = ["", " 2", " 3", " 4"];

    #[test]
    fn b29_raid_is_four_boxes_of_sixteen_stacked_like_black_thursday() {
        let def = b29_raid();
        assert!(def.nato && def.strike_only());
        assert!(build_cap(&def, (0.0, 0.0)).is_err());
        let root = build_sortie(&def, (200_000.0, 150_000.0)).expect("raid");
        let mut planes = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "Plane" {
                planes.push(e.clone());
            }
        });
        assert_eq!(planes.len(), 64);
        assert!(planes.iter().all(|p| p
            .property("Script")
            .is_some_and(|s| s.to_ascii_lowercase().contains("simpleb29"))));
        let mut lead_heights: Vec<i64> = planes
            .iter()
            .filter(|p| prop_f(p, "NumberInFormation") == 0.0)
            .map(|p| prop_f(p, "YPos").round() as i64)
            .collect();
        assert_eq!(lead_heights, vec![7500, 8000, 7000, 6500]);
        lead_heights.sort();
        // Each box flies its route at its own height.
        let mut entity_height = std::collections::HashMap::new();
        root.for_each(&mut |e| {
            if e.block_type == "MCU_TR_Entity" {
                let plane = e
                    .property("MisObjID")
                    .and_then(|v| v.parse::<i32>().ok())
                    .and_then(|id| planes.iter().find(|p| p.index == Some(id)));
                if let (Some(id), Some(plane)) = (e.index, plane) {
                    entity_height.insert(id, prop_f(plane, "YPos"));
                }
            }
        });
        let mut checked = 0;
        root.for_each(&mut |e| {
            if e.block_type == "MCU_Waypoint" {
                let lead = e.objects.first().and_then(|o| entity_height.get(o));
                assert_eq!(Some(prop_f(e, "YPos")), lead.copied(), "{:?}", e.name());
                checked += 1;
            }
        });
        assert_eq!(checked, 12, "IP, bomb run and home for each box");
        // The boxes spawn apart: no lead within 1.5 km of another.
        let leads: Vec<(f64, f64)> = planes
            .iter()
            .filter(|p| prop_f(p, "NumberInFormation") == 0.0)
            .map(|p| (prop_f(p, "XPos"), prop_f(p, "ZPos")))
            .collect();
        for i in 0..leads.len() {
            for j in i + 1..leads.len() {
                let d = (leads[i].0 - leads[j].0).hypot(leads[i].1 - leads[j].1);
                assert!(d > 1_500.0, "boxes {i} and {j} spawn {d:.0} m apart");
            }
        }
        assert!(inspect_air_plan(&root).is_ok());
    }

    #[test]
    fn b29_raid_boxes_spawn_in_the_black_thursday_slots() {
        use crate::template::BLACK_THURSDAY_BOX;
        let root = build_sortie(&b29_raid(), (200_000.0, 150_000.0)).expect("raid");
        let mut planes = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "Plane" {
                planes.push(e.clone());
            }
        });
        let mut boxes_checked = 0;
        for lead in planes.iter().filter(|p| prop_f(p, "NumberInFormation") == 0.0) {
            let lead_entity = lead.property("LinkTrId").unwrap().to_string();
            let h = prop_f(lead, "YOri").to_radians();
            let (fx, fz) = (h.cos(), h.sin());
            let (rx, rz) = (-h.sin(), h.cos());
            let (lx, ly, lz) = (prop_f(lead, "XPos"), prop_f(lead, "YPos"), prop_f(lead, "ZPos"));
            let mut members = 0;
            for p in &planes {
                // Wingmen of this box: their entity follows the lead entity.
                let entity = find_id(&root, p.property("LinkTrId").unwrap().parse().unwrap())
                    .unwrap();
                let follows = entity
                    .targets
                    .iter()
                    .any(|t| t.to_string() == lead_entity);
                if !follows && p.index != lead.index {
                    continue;
                }
                let n = prop_f(p, "NumberInFormation") as usize;
                let (dx, dz) = (prop_f(p, "XPos") - lx, prop_f(p, "ZPos") - lz);
                let fwd = dx * fx + dz * fz;
                let right = dx * rx + dz * rz;
                let (bf, br, bu) = BLACK_THURSDAY_BOX[n];
                assert!(
                    (fwd - bf).abs() < 1.0 && (right - br).abs() < 1.0,
                    "seat {n}: ({fwd:.0}, {right:.0}) vs ({bf}, {br})"
                );
                assert!((prop_f(p, "YPos") - ly - bu).abs() < 0.5, "seat {n} height");
                assert!((prop_f(p, "YOri") - prop_f(lead, "YOri")).abs() < 0.01);
                members += 1;
            }
            assert_eq!(members, 16);
            boxes_checked += 1;
        }
        assert_eq!(boxes_checked, 4);
        // The four boxes: the Black Thursday diamond of boxes, one heading.
        let leads: Vec<&Il2Entity> = planes
            .iter()
            .filter(|p| prop_f(p, "NumberInFormation") == 0.0)
            .collect();
        let a = leads[0];
        let h = prop_f(a, "YOri").to_radians();
        for (b, lead) in leads.iter().enumerate() {
            let (dx, dz) = (prop_f(lead, "XPos") - prop_f(a, "XPos"), prop_f(lead, "ZPos") - prop_f(a, "ZPos"));
            let fwd = dx * h.cos() + dz * h.sin();
            let right = -dx * h.sin() + dz * h.cos();
            let (bf, br) = crate::template::BLACK_THURSDAY_BOXES[b];
            assert!(
                (fwd - bf).abs() < 60.0 && (right - br).abs() < 60.0,
                "box {b} lead at ({fwd:.0}, {right:.0}), Black Thursday ({bf}, {br})"
            );
            assert!((prop_f(lead, "YOri") - prop_f(a, "YOri")).abs() < 1.0, "box {b} heading");
        }
        let mut densities = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "MCU_CMD_Formation" {
                densities.push(e.property("FormationDensity").unwrap().to_string());
            }
        });
        assert!(!densities.is_empty() && densities.iter().all(|d| d == "1"), "{densities:?}");
    }

    #[test]
    fn b29_raid_ends_when_every_box_is_home_or_lost() {
        let root = build_sortie(&b29_raid(), (200_000.0, 150_000.0)).expect("raid");
        let home = only(&root, crate::template::FLIGHTS_HOME);
        assert_eq!(home.property("Counter"), Some("4"));
        assert_eq!(names_of(&root, &home.targets), vec!["MISSION END"]);
        // The last kill no longer pulses MISSION END beside FLIGHTS HOME.
        assert!(only(&root, crate::template::ALL_DESTROYED).targets.is_empty());
        for k in BOXES {
            let done = format!("Flight Done{k}");
            let prox = names_of(&root, &only(&root, &format!("WP 2 Prox{k}")).targets);
            assert!(prox.contains(&done), "WP 2 Prox{k} → {prox:?}");
            assert!(!prox.iter().any(|n| n == "MISSION END"));
            let failsafe = names_of(&root, &only(&root, &format!("FAILSAFE WP2{k}")).targets);
            assert_eq!(failsafe, vec![done.clone()]);
            let lost = only(&root, &format!("Flight Lost{k}"));
            assert_eq!(lost.property("Counter"), Some("16"));
            assert_eq!(names_of(&root, &lost.targets), vec![done.clone()]);
            let done_node = only(&root, &done);
            assert_eq!(done_node.property("Counter"), Some("1"));
            assert_eq!(
                names_of(&root, &done_node.targets),
                vec![
                    crate::template::FLIGHTS_HOME.to_string(),
                    format!("Flight Force Complete{k}"),
                    format!("Flight Cleanup{k}"),
                ]
            );
            // The box leaves at once: its lead's orders end, then its 16
            // aircraft are deactivated, without waiting for the other boxes.
            let force = only(&root, &format!("Flight Force Complete{k}"));
            assert_eq!(force.property("Priority"), Some("2"));
            assert_eq!(force.objects, only(&root, &format!("WP 2 Prox{k}")).objects[..1]);
            let cleanup = only(&root, &format!("Flight Cleanup{k}"));
            assert_eq!(cleanup.property("Time"), Some("2"));
            let off = only(&root, &format!("Deactivate Flight{k}"));
            assert_eq!(names_of(&root, &cleanup.targets), vec![format!("Deactivate Flight{k}")]);
            assert_eq!(off.objects.len(), 16);
        }
        // Home is reached 10 km out, and the home proximity reaches from its
        // ground mark up to the box's height.
        for k in BOXES {
            let prox = only(&root, &format!("WP 2 Prox{k}"));
            let d = prop_f(prox, "Distance");
            let y = prop_f(prox, "YPos");
            assert!(d > y + 1_000.0, "WP 2 Prox{k}: {d} m at {y} m");
        }
        let mut home_areas = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "MCU_Waypoint" && e.property("Priority") == Some("2") {
                home_areas.push(e.property("Area").unwrap().to_string());
            }
        });
        assert!(home_areas.len() == 4 && home_areas.iter().all(|a| a == "10000"), "{home_areas:?}");
        // Arriving home (Mission Complete) ends that box only.
        let mut completes = 0;
        root.for_each(&mut |e| {
            if e.block_type == "MCU_Timer"
                && e.name().is_some_and(|n| n.starts_with("Mission Complete"))
            {
                let to = names_of(&root, &e.targets);
                assert!(!to.iter().any(|n| n == "MISSION END"), "{:?} → {to:?}", e.name());
                assert!(to.iter().all(|n| n.starts_with("Flight Done")), "{to:?}");
                completes += 1;
            }
        });
        assert_eq!(completes, 4);
        // Every bomber's OnKilled counts toward its own box.
        let mut lost_hooks = 0;
        root.for_each(&mut |e| {
            if e.block_type != "MCU_TR_Entity" {
                return;
            }
            for wrap in e.children.iter().filter(|c| c.block_type == "OnEvents") {
                for ev in &wrap.children {
                    let tar = ev.property("TarId").and_then(|v| v.parse().ok());
                    let name = tar.and_then(|t| find_id(&root, t)).and_then(|t| t.name());
                    if ev.property("Type") == Some("13")
                        && name.is_some_and(|n| n.starts_with("Flight Lost"))
                    {
                        lost_hooks += 1;
                    }
                }
            }
        });
        assert_eq!(lost_hooks, 64);
    }

    #[test]
    fn a_strike_package_file_can_fly_a_cap() {
        let f51 = builtin_library().iter().find(|d| d.id == "f51_cas").unwrap();
        let strike = build_sortie(f51, (150_000.0, 150_000.0)).unwrap();
        let cap = build_cap_like(&strike, "Folder F51", (120_000.0, 140_000.0)).unwrap();
        assert!(crate::template::is_cap_group(&cap));
        let mut planes = Vec::new();
        cap.for_each(&mut |e| {
            if e.block_type == "Plane" {
                planes.push((
                    crate::model_spec::script_id(e.property("Script").unwrap_or("")),
                    e.property("Country").unwrap_or("").to_string(),
                ));
            }
        });
        assert_eq!(planes.len(), 4);
        for (script, country) in &planes {
            assert_eq!(script, "f51d");
            assert_eq!(country, "601");
        }
        let zone = cap.find_by_name("Zone IN").and_then(|z| z.pos_xz()).unwrap();
        assert!((zone.0 - 120_000.0).abs() < 1.0 && (zone.1 - 140_000.0).abs() < 1.0);
        let raid = builtin_library().iter().find(|d| d.id == "b29_raid").unwrap();
        let bombers = build_sortie(raid, (150_000.0, 150_000.0)).unwrap();
        let err = build_cap_like(&bombers, "Raid", (120_000.0, 140_000.0)).unwrap_err();
        assert!(err.contains("strikes only"), "{err}");
    }

    #[test]
    fn library_packages_fly_the_builders_cruise_speed() {
        let root = build_sortie(&b29_raid(), (200_000.0, 150_000.0)).expect("raid");
        let mut speeds = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "MCU_Waypoint" {
                speeds.push(e.property("Speed").unwrap().to_string());
            }
        });
        // B-29 cruise 350 km/h × 0.9, as the Template Builder suggests.
        assert!(speeds.len() == 12 && speeds.iter().all(|v| v == "320"), "{speeds:?}");
        // FAILSAFE WP2 is three times the home leg at that speed, not at 100.
        for k in BOXES {
            let t = prop_f(only(&root, &format!("FAILSAFE WP2{k}")), "Time");
            assert!(t < 1_000.0, "FAILSAFE WP2{k} {t:.0} s");
        }
        let f80 = builtin_library().iter().find(|d| d.id == "f80_strike").unwrap();
        let root = build_sortie(f80, (200_000.0, 150_000.0)).unwrap();
        root.for_each(&mut |e| {
            if e.block_type == "MCU_Waypoint" {
                assert_ne!(e.property("Speed"), Some("100"));
            }
        });
    }

    #[test]
    fn b29_raid_bombs_away_listens_to_its_own_box() {
        let root = build_sortie(&b29_raid(), (200_000.0, 150_000.0)).expect("raid");
        let mut plane_names: Vec<String> = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "Plane" {
                plane_names.push(e.name().unwrap_or_default().to_string());
            }
        });
        let mut seen: Vec<String> = Vec::new();
        for k in BOXES {
            let ct = only(&root, &format!("Bombs Away{k}"));
            let names: Vec<String> = ct
                .properties
                .iter()
                .filter(|(key, _)| key == "ObjectName")
                .map(|(_, v)| v.trim_matches('"').to_string())
                .collect();
            assert_eq!(names.len(), 16, "Bombs Away{k}");
            assert!(names.iter().all(|n| plane_names.contains(n)));
            assert!(names.iter().all(|n| !seen.contains(n)), "boxes share a name");
            seen.extend(names);
        }
        assert_eq!(seen.len(), 64);
    }

    #[test]
    fn placing_the_b29_raid_moves_every_box_route() {
        let mut root = build_sortie(&b29_raid(), (200_000.0, 150_000.0)).expect("raid");
        let wp = |root: &Il2Entity, id: i32| {
            let e = find_id(root, id).unwrap();
            (prop_f(e, "XPos"), prop_f(e, "ZPos"))
        };
        let named = |root: &Il2Entity, n: &str| {
            let e = only(root, n);
            (prop_f(e, "XPos"), prop_f(e, "ZPos"))
        };
        // Each box: (its home prox, the waypoint under it, the other waypoints).
        let boxes = |root: &Il2Entity| -> Vec<(String, i32, Vec<i32>)> {
            BOXES
                .iter()
                .map(|k| {
                    let prox = only(root, &format!("WP 2 Prox{k}"));
                    let lead = prox.objects[0];
                    let mut mine = Vec::new();
                    root.for_each(&mut |e| {
                        if e.block_type == "MCU_Waypoint" && e.objects.contains(&lead) {
                            mine.push(e.index.unwrap());
                        }
                    });
                    let at = (prop_f(prox, "XPos"), prop_f(prox, "ZPos"));
                    let home = *mine
                        .iter()
                        .min_by(|a, b| {
                            let (pa, pb) = (wp(root, **a), wp(root, **b));
                            (pa.0 - at.0)
                                .hypot(pa.1 - at.1)
                                .total_cmp(&(pb.0 - at.0).hypot(pb.1 - at.1))
                        })
                        .unwrap();
                    (format!("WP 2 Prox{k}"), home, mine)
                })
                .collect()
        };
        // Later boxes: (IP, home, bomb run) offsets from WP 1, WP 2, target.
        let shape = |root: &Il2Entity| -> Vec<(i64, i64, i64)> {
            let ip0 = named(root, "WP 1");
            let home0 = named(root, "WP 2");
            let target = named(root, "Zone IN");
            boxes(root)
                .iter()
                .skip(1)
                .map(|(_, home, ids)| {
                    let d = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
                    let run = *ids
                        .iter()
                        .min_by(|a, b| d(wp(root, **a), target).total_cmp(&d(wp(root, **b), target)))
                        .unwrap();
                    let ip = *ids.iter().find(|id| **id != *home && **id != run).unwrap();
                    (
                        d(wp(root, ip), ip0).round() as i64,
                        d(wp(root, *home), home0).round() as i64,
                        d(wp(root, run), target).round() as i64,
                    )
                })
                .collect()
        };
        let before = shape(&root);
        // An IP beside the lead's may be pulled back out to 10 km from the
        // target (the heavy-strike rule), so it can sit closer than the stack.
        // Boxes share WP 2's point (each at its own height) and the target.
        assert!(before.iter().all(|(ip, home, run)| *ip > 300 && *home == 0 && *run == 0));
        // Turn the raid round: start east of the target instead of south.
        let pose = crate::template::StrikePose {
            target_x: 250_000.0,
            target_z: 180_000.0,
            start_x: 250_000.0,
            start_z: 230_000.0,
            ip_x: 258_000.0,
            ip_z: 194_000.0,
        };
        assert!(crate::template::place_strike_at(&mut root, pose));
        assert_eq!(shape(&root), before, "later boxes kept their place on the route");
        for (prox, home, _) in boxes(&root) {
            let at = named(&root, &prox);
            let h = wp(&root, home);
            assert!((at.0 - h.0).abs() < 1.0 && (at.1 - h.1).abs() < 1.0, "{prox} off its home");
            let d = (h.0 - pose.start_x).hypot(h.1 - pose.start_z);
            assert!(d < 7_000.0, "{prox}: home {d:.0} m from the start");
        }
    }

    #[test]
    fn b29_raid_loads_back_into_the_builder_and_rebuilds_the_same_logic() {
        let root = build_sortie(&b29_raid(), (200_000.0, 150_000.0)).expect("raid");
        let loaded = crate::template::load_template(&root, &bundled_catalog()).expect("load");
        assert!(loaded.native_format);
        assert!(
            loaded
                .warnings
                .iter()
                .all(|w| !w.contains("Flight") && !w.contains("FLIGHTS")),
            "{:?}",
            loaded.warnings
        );
        let leads: Vec<usize> = crate::template::lead_indexes(&loaded.options.seats);
        assert_eq!(leads.len(), 4);
        // Four boxes, each turned to its route and in its own stack slot:
        // the Builder still sees Combat Box, 16 per group.
        assert_eq!(
            loaded.options.place_layout,
            crate::template::PlaceLayout::CombatBox
        );
        assert_eq!(loaded.options.per_group, 16);
        assert!(
            !loaded.warnings.iter().any(|w| w.contains("Non-standard placement")),
            "{:?}",
            loaded.warnings
        );
        let again = generate_template(&loaded.options).expect("rebuild");
        let home = only(&again, crate::template::FLIGHTS_HOME);
        assert_eq!(home.property("Counter"), Some("4"));
        for k in BOXES {
            only(&again, &format!("Flight Lost{k}"));
        }
        if let Ok(path) = std::env::var("B29_RAID_SAMPLE_OUT") {
            std::fs::write(path, serialize_group(&root)).unwrap();
        }
    }

    #[test]
    fn b29_raid_aim_points_take_the_bomb_run_and_bombs_away_with_them() {
        use crate::template::{place_flight_attack_areas, separable_flight_attacks};
        let mut root = build_sortie(&b29_raid(), (200_000.0, 150_000.0)).expect("raid");
        let slots = separable_flight_attacks(&root);
        assert_eq!(slots.len(), 3, "boxes 2–4 each have an aim point");
        let pos = |root: &Il2Entity, e: &Il2Entity| {
            let e = find_id(root, e.index.unwrap()).unwrap();
            (prop_f(e, "XPos"), prop_f(e, "ZPos"))
        };
        let ct1 = only(&root, "Bombs Away").clone();
        let ct2 = only(&root, "Bombs Away 2").clone();
        let ct1_at = pos(&root, &ct1);
        // Box 2's bomb run: its waypoint on the target with the 10 km Area.
        let lead2 = only(&root, "WP 2 Prox 2").objects[0];
        let mut run2 = None;
        root.for_each(&mut |e| {
            if e.block_type == "MCU_Waypoint"
                && e.objects.contains(&lead2)
                && e.property("Area") == Some("10000")
            {
                run2 = Some(e.clone());
            }
        });
        let run2 = run2.expect("box 2 bomb run");
        let aim = (215_000.0, 160_000.0);
        place_flight_attack_areas(&mut root, &[(slots[0].ordinal, aim.0, aim.1)]);
        let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) < 1.0;
        assert!(close(pos(&root, &run2), aim), "bomb run follows the aim point");
        assert!(close(pos(&root, &ct2), aim), "Bombs Away 2 follows the aim point");
        assert!(close(pos(&root, &ct1), ct1_at), "box 1 stays on the main target");
        let mut areas = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "MCU_CMD_AttackArea" {
                areas.push((prop_f(e, "XPos"), prop_f(e, "ZPos")));
            }
        });
        assert!(close(areas[slots[0].ordinal], aim));
        assert!(close(areas[0], ct1_at));
        // Placing the mission again keeps box 2's bomb run on its aim point.
        let pose = crate::template::StrikePose {
            target_x: 200_000.0,
            target_z: 150_000.0,
            start_x: 180_000.0,
            start_z: 170_000.0,
            ip_x: 190_000.0,
            ip_z: 165_000.0,
        };
        assert!(crate::template::place_strike_at(&mut root, pose));
        assert!(close(pos(&root, &run2), aim), "re-placing left the aim alone");
    }

    #[test]
    fn a_sortie_uses_the_current_strike_template() {
        assert!(builtin_library().iter().all(|def| !def.id.is_empty()));
        let group = build_sortie(&one("NATO strike", true), default_target(0)).unwrap();
        for name in [
            "WP 2 Prox",
            "Time on Target 1",
            "FAILSAFE IP",
            "FAILSAFE WP2",
            "MISSION END",
        ] {
            assert!(group.find_by_name(name).is_some(), "missing {name}");
        }
        let prox = only(&group, "WP 2 Prox");
        let prox_id = prox.index.unwrap();
        let goto = only(&group, "Goto WP 2");
        assert!(
            goto.targets.contains(&prox_id),
            "Goto WP 2 targets {:?}",
            goto.targets
        );
        let pulse = only(&group, "PULSE OUT");
        assert!(
            !pulse.targets.contains(&prox_id),
            "PULSE OUT must not arm WP 2 Prox"
        );
        let fake = only(&group, "Fake Object WP2");
        let mut plane_country = None;
        group.for_each(&mut |e| {
            if e.block_type == "Plane" && plane_country.is_none() {
                plane_country = e.property("Country").map(str::to_string);
            }
        });
        assert_eq!(fake.property("Country"), plane_country.as_deref());
        assert_eq!(fake.property("Country"), Some("601"));
    }

    #[test]
    fn two_sorties_are_one_permutation_and_the_window_stops_the_queue() {
        let mut options = AirOptions::default();
        options.trigger = AirTrigger::Zone;
        let group = linked(2, &options);
        let text = serialize_group(&group);
        let group = parse_group_file(&text).expect("round trip");

        assert!(only(&group, "Stage 1 Plan 1 Roll").index.is_some());
        assert!(only(&group, "Stage 1 Plan 2 Roll").index.is_some());
        assert!(only(&group, "Stage 2 Plan 1 Roll").index.is_some());
        assert!(only(&group, "Stage 2 Plan 2 Roll").index.is_some());
        assert_eq!(
            only(&group, "Stage 1 Plan 1 Roll").property("Random"),
            Some("50")
        );
        assert_eq!(
            only(&group, "Stage 1 Plan 2 Roll").property("Random"),
            Some("100")
        );

        let begin = only(&group, BEGIN_NAME);
        let begin_names = names_of(&group, &begin.targets);
        assert!(begin_names.iter().any(|n| n == "Stage 1 Start"));
        assert!(!begin_names.iter().any(|n| n == "Stage 2 Start"));
        assert!(!begin_names.iter().any(|n| n == CLOCK_FIRST));

        let claim = only(&group, "Stage 1 Plan 1 Claim");
        let disarm = only(&group, DISARM_START);
        let claim_id = claim.index.unwrap();
        assert!(
            !disarm.targets.contains(&claim_id) && !disarm.objects.contains(&claim_id),
            "the first draw stays on so its pulse is not dropped"
        );
        let roll = only(&group, "Stage 1 Plan 1 Roll");
        assert!(
            roll.targets.contains(&claim_id),
            "a winning roll still fires the claim"
        );
        let slot = only(&group, "Slot 1 Ready");
        let slot_id = slot.index.unwrap();
        assert!(disarm.targets.contains(&slot_id));
        let arm_slot = only(&group, "Arm Slot 1");
        assert!(arm_slot.objects.contains(&slot_id));
        assert!(arm_slot.targets.contains(&slot_id));
        let claim1 = names_of(&group, &claim.targets);
        assert!(claim1.iter().any(|n| n == "Arm Slot 1"));
        assert!(!claim1.iter().any(|n| n.starts_with("Arm Slot 2")));
        assert!(claim1.iter().any(|n| n == "Off Stage 2 Plan 1 Roll"));
        assert!(!claim1.iter().any(|n| n == "Off Stage 2 Plan 2 Roll"));
        assert!(claim1.iter().any(|n| n == "Arm Hold 1 Plan 1"));
        assert!(claim1.iter().any(|n| n == CLOCK_FIRST));
        assert!(!claim1.iter().any(|n| n.starts_with("Arm Open")));

        let claim2 = names_of(&group, &only(&group, "Stage 2 Plan 2 Claim").targets);
        assert!(claim2.iter().any(|n| n == "Arm Open 1 Plan 2"));
        assert!(!claim2.iter().any(|n| n == "Arm Open 1 Plan 1"));
        assert!(!claim2.iter().any(|n| n.starts_with("Arm Slot")));

        let hold = only(&group, "Hold 1 Plan 1");
        let hold_names = names_of(&group, &hold.targets);
        assert_eq!(hold_names.len(), 3);
        assert!(hold_names.iter().any(|n| n == "Open 1 Plan 1"));
        assert!(hold_names.iter().any(|n| n == "Open 1 Plan 2"));
        assert!(hold_names.iter().any(|n| n == "Off Hold 1 Plan 1"));
        assert_eq!(
            names_of(&group, &only(&group, "Open 1 Plan 2").targets),
            vec!["Plan 2 Gate".to_string()]
        );

        let mut zone_ids = Vec::new();
        group.for_each(&mut |e| {
            if matches!(
                e.block_type.as_str(),
                "MCU_Timer" | "MCU_Activate" | "MCU_Deactivate" | "MCU_Counter" | "MCU_CheckZone"
            ) {
                assert!(
                    e.property("Enabled").is_none(),
                    "{} {} still has Enabled",
                    e.block_type,
                    e.name().unwrap_or("")
                );
            }
            if e.block_type == "MCU_CheckZone" && is_zone_in_name(e.name().unwrap_or("")) {
                zone_ids.push(e.index.unwrap());
            }
        });
        assert!(zone_ids.len() >= 2);
        let disarm = only(&group, DISARM_START);
        assert_eq!(begin.targets.first().copied(), disarm.index);
        for id in &zone_ids {
            assert!(
                disarm.targets.contains(id) && disarm.objects.contains(id),
                "Zone IN starts off without an Enabled field"
            );
        }

        let ends = many(&group, "MISSION END");
        assert_eq!(ends.len(), 2);
        for end in &ends {
            let targeted = names_of(&group, &end.targets);
            assert!(
                targeted.iter().any(|n| n.starts_with("Arm Advance")),
                "the end arms the next mark: {targeted:?}"
            );
            assert!(
                !targeted.iter().any(|n| n.starts_with("Hold ")),
                "the end waits for the next mark: {targeted:?}"
            );
            assert!(!targeted.iter().any(|n| n.contains("Open Zone")));
            for id in &end.targets {
                assert!(!zone_ids.contains(id), "MISSION END must not enable a zone");
            }
        }
        let force_names = names_of(&group, &only(&group, FORCE_HOT).targets);
        assert!(force_names.iter().any(|n| n == "Period"));
        assert!(force_names.iter().any(|n| n == "Advance 1"));
        assert!(force_names.iter().any(|n| n == "Slot 1 Ready"));
        assert!(many(&group, "Plan 1 Start").is_empty());
        assert!(many(&group, "Plan 1 Area").is_empty());
        assert!(many(&group, "Plan 1 Players").is_empty());

        let window = only(&group, WINDOW_NAME);
        assert_eq!(window.property("Time"), Some("10800"));
        assert_eq!(
            window.targets.first().copied(),
            only(&group, STOP_NAME).index
        );
        let stop_names = names_of(&group, &only(&group, STOP_NAME).targets);
        assert!(stop_names.iter().any(|n| n == "Hold 1 Plan 1"));
        assert!(stop_names.iter().any(|n| n == "Hold 1 Plan 2"));
        assert!(stop_names.iter().any(|n| n == "Slot 1 Ready"));
        let window_names = names_of(&group, &window.targets);
        assert!(!window_names.iter().any(|n| n.starts_with("Open ")));
        assert!(!window_names.iter().any(|n| n.starts_with("Slot ")));
        assert!(
            window_names
                .iter()
                .any(|n| n.starts_with("Plan ") && n.ends_with("Live"))
        );

        for name in [
            "WP 2 Prox",
            "Time on Target 1",
            "FAILSAFE IP",
            "FAILSAFE WP2",
        ] {
            assert_eq!(many(&group, name).len(), 2, "{name}");
        }
        let prox_ids: Vec<i32> = many(&group, "WP 2 Prox")
            .iter()
            .map(|e| e.index.unwrap())
            .collect();
        for pulse in many(&group, "PULSE OUT") {
            for id in &prox_ids {
                assert!(!pulse.targets.contains(id));
            }
        }
        for goto in many(&group, "Goto WP 2") {
            assert!(prox_ids.iter().any(|id| goto.targets.contains(id)));
        }
    }

    #[test]
    fn one_sortie_spawns_from_the_mark_without_a_zone() {
        let group = linked(1, &AirOptions::default());
        assert!(many(&group, "Stage 1 Plan 1 Roll").is_empty());
        let start = only(&group, "Plan 1 Start");
        let started = names_of(&group, &start.targets);
        assert!(started.iter().any(|n| n == "MISSION BEGIN"));
        assert!(started.iter().any(|n| n == "PULSE OUT"));
        assert!(!started.iter().any(|n| n == "Self Deactivate"));
        assert!(many(&group, "Time on Target Prox").is_empty());
        let run = names_of(&group, &only(&group, "WP 3").targets);
        assert!(
            run.iter().any(|n| n == "Time on Target 1"),
            "the waypoint on the target starts the time: {run:?}"
        );
        let timer = names_of(&group, &only(&group, "Time on Target 1").targets);
        assert!(
            timer.iter().any(|n| n == "Force Complete 1"),
            "Time on Target breaks off the attack: {timer:?}"
        );
        let gate = names_of(&group, &only(&group, "Plan 1 Gate").targets);
        assert!(gate.iter().any(|n| n == "Plan 1 Start"));
        assert!(gate.iter().any(|n| n == "Hold Launches"));
        let begin = names_of(&group, &only(&group, BEGIN_NAME).targets);
        assert!(begin.iter().any(|n| n == "Mark 1"));
        assert_eq!(only(&group, "Mark 1").property("Time"), Some("60"));
        let end = names_of(&group, &only(&group, "MISSION END").targets);
        assert!(end.iter().any(|n| n == "Release Launches"));
        let zone = only(&group, "Zone IN").index.unwrap();
        let disarm = only(&group, DISARM_START);
        assert!(disarm.targets.contains(&zone));
        assert!(disarm.objects.contains(&zone));
        assert_eq!(only(&group, WINDOW_NAME).property("Time"), Some("10800"));
        assert_template_begin_is_silent(&group);
    }

    #[test]
    fn cap_on_a_timer_checks_the_other_side_and_cleans_up_with_the_window() {
        let nato = build_cap(&one("NATO CAP", true), default_target(0)).unwrap();
        assert!(is_cap_group(&nato));
        assert_eq!(
            nato.find_by_name("Zone IN")
                .unwrap()
                .property("PlaneCoalitions"),
            Some("[1]")
        );
        assert_eq!(
            nato.find_by_name("Zone Out")
                .unwrap()
                .property("PlaneCoalitions"),
            Some("[1]")
        );
        assert!(nato.find_by_name("Goto WP 4").is_some());
        assert!(nato.find_by_name("Return to WP 1").is_some());
        let dprk = build_cap(&one("DPRK CAP", false), default_target(1)).unwrap();
        assert_eq!(
            dprk.find_by_name("Zone IN")
                .unwrap()
                .property("PlaneCoalitions"),
            Some("[2]")
        );

        let mut nato = nato;
        assert!(crate::template::ensure_cap_shift(&mut nato, 25));
        let plan = AirTaskInput {
            label: "NATO CAP".into(),
            root: nato,
            weight: 1,
            duration_s: 25.0 * 60.0,
            runs: 1,
            spread: AirSpread::Even,
            start_min: None,
            slots: Vec::new(),
        };
        let group = link_air_task(&[plan], &AirOptions::default()).unwrap();
        let started = names_of(&group, &only(&group, "Plan 1 Start").targets);
        assert!(started.iter().any(|n| n == "MISSION BEGIN"));
        assert!(started.iter().any(|n| n == "Zone In ReActivate"));
        assert!(!started.iter().any(|n| n == "PULSE OUT"));
        let brought = names_of(&group, &only(&group, "MISSION BEGIN").targets);
        assert!(brought.iter().any(|n| n == "CAP Shift"));
        let shift = only(&group, "CAP Shift");
        assert_eq!(shift.property("Time"), Some("1500"));
        // Random is the chance to fire: 0 never ended the shift.
        assert_eq!(shift.property("Random"), Some("100"));
        let shift_names = names_of(&group, &shift.targets);
        assert!(shift_names.iter().any(|n| n == "Stop Patrol"));
        assert!(shift_names.iter().any(|n| n == "Force Complete - High"));
        assert!(shift_names.iter().any(|n| n == "CAP Head Home"));
        assert!(
            !shift_names.iter().any(|n| n == "Goto WP 5"),
            "Goto WP 5 force-completes in the same pulse and cancels the home leg"
        );
        let home = only(&group, "CAP Head Home");
        assert_eq!(home.property("Time"), Some("0.50"));
        assert!(
            home.targets
                .iter()
                .any(|id| { find_id(&group, *id).and_then(|e| e.name()) == Some("WP 5") }),
            "the delayed timer orders the home waypoint"
        );
        let stop = only(&group, "Stop Patrol");
        assert!(
            stop.objects.iter().any(|id| {
                find_id(&group, *id).and_then(|e| e.name()) == Some("Return to WP 1")
            }),
            "the loop cannot order another lap"
        );
        assert_eq!(home.property("Random"), Some("100"));
        let stopped = names_of(&group, &stop.objects);
        for n in 1..=4 {
            assert!(
                stopped.iter().any(|s| *s == format!("Goto WP {n}")),
                "{stopped:?}"
            );
        }
        // Reaching home ends the sortie there.
        let wp5 = names_of(&group, &only(&group, "WP 5").targets);
        assert!(wp5.iter().any(|n| n == "MISSION END"), "{wp5:?}");
        // An abort takes the same three steps, not Goto WP 5.
        let once = names_of(&group, &only(&group, "Go Home Once 1").targets);
        assert!(once.iter().any(|n| n == "Stop Patrol"), "{once:?}");
        assert!(once.iter().any(|n| n == "CAP Head Home"), "{once:?}");
        assert!(!once.iter().any(|n| n == "Goto WP 5"), "{once:?}");

        let zone_in = only(&group, "Zone IN");
        let zone_in_names = names_of(&group, &zone_in.targets);
        assert!(zone_in_names.iter().any(|n| n == "Zone Out ReActivate"));
        assert!(!zone_in_names.iter().any(|n| n == "MISSION BEGIN"));
        assert!(!zone_in_names.iter().any(|n| n == "PULSE OUT"));

        let zone_out = only(&group, "Zone Out");
        let zone_out_names = names_of(&group, &zone_out.targets);
        assert!(!zone_out_names.iter().any(|n| n == "MISSION END"));
        assert!(!zone_out_names.iter().any(|n| n == "COOLDOWN"));
        assert!(!zone_out_names.iter().any(|n| n == "Zone In ReActivate"));
        assert!(zone_out_names.iter().any(|n| n == "Self Deactivate"));

        let window = names_of(&group, &only(&group, WINDOW_NAME).targets);
        assert!(window.iter().any(|n| n == "Close Zones"));
        assert!(window.iter().any(|n| n == "MISSION END"));
        let close = only(&group, "Close Zones");
        assert!(close.objects.contains(&zone_in.index.unwrap()));
        assert!(close.objects.contains(&zone_out.index.unwrap()));
        let disarm = only(&group, DISARM_START);
        assert!(disarm.objects.contains(&zone_in.index.unwrap()));
        assert!(disarm.objects.contains(&zone_out.index.unwrap()));
    }

    #[test]
    fn clock_quiet_zone_and_hot_gate_follow_the_options() {
        let mut options = AirOptions::default();
        options.first_delay_min = 10;
        options.quiet_pct = 20;
        options.zone_chance_pct = 50;
        options.window_min = 10;
        let group = linked(1, &options);
        assert_eq!(only(&group, "Mark 1").property("Time"), Some("600"));
        assert_eq!(only(&group, QUIET_SLOT).property("Random"), Some("20"));
        let chance = only(&group, ZONE_CHANCE);
        assert_eq!(chance.property("Random"), Some("50"));
        let chance_names = names_of(&group, &chance.targets);
        assert!(chance_names.iter().any(|n| n == "Plan 1 Gate"));
        assert!(!chance_names.iter().any(|n| n == COLD_HOLD));
        assert!(many(&group, "Plan 1 Area").is_empty());
        assert_eq!(only(&group, WINDOW_NAME).property("Time"), Some("600"));
    }

    #[test]
    fn a_zone_mark_arms_the_template_zone_for_one_period() {
        let mut options = AirOptions::default();
        options.trigger = AirTrigger::Zone;
        options.period_min = 5;
        let group = linked(1, &options);
        assert!(many(&group, "Plan 1 Start").is_empty());
        assert!(many(&group, "Plan 1 Players").is_empty());
        let gate = names_of(&group, &only(&group, "Plan 1 Gate").targets);
        assert!(gate.iter().any(|n| n == "Plan 1 Open Zone"));
        assert!(gate.iter().any(|n| n == "Plan 1 Zone Window"));
        assert!(!gate.iter().any(|n| n == "NATO Budget"));
        assert_eq!(
            only(&group, "Plan 1 Zone Window").property("Time"),
            Some("300")
        );
        let zone = only(&group, "Zone IN");
        let zone_names = names_of(&group, &zone.targets);
        assert!(zone_names.iter().any(|n| n == "NATO Budget"));
        assert!(zone_names.iter().any(|n| n == "Plan 1 Arm Live"));
        let begin = names_of(&group, &only(&group, BEGIN_NAME).targets);
        assert!(begin.iter().any(|n| n == CLOCK_FIRST));
    }

    #[test]
    fn the_default_path_starts_a_minute_in_and_needs_no_players() {
        let group = linked(1, &AirOptions::default());
        assert_eq!(only(&group, "Mark 1").property("Time"), Some("60"));
        assert_eq!(only(&group, QUIET_SLOT).property("Random"), Some("0"));
        let chance = only(&group, ZONE_CHANCE);
        assert_eq!(chance.property("Random"), Some("100"));
        let names = names_of(&group, &chance.targets);
        assert!(names.iter().any(|n| n == "Plan 1 Gate"));
        assert!(!names.iter().any(|n| n == COLD_HOLD));
        assert!(many(&group, "Plan 1 Area").is_empty());
        assert!(
            only(&group, TRACE_NAME)
                .property("Desc")
                .unwrap()
                .contains("no check zone")
        );
    }

    #[test]
    fn budget_and_extension_change_the_spawn_gate() {
        let mut options = AirOptions::default();
        options.budget = 2;
        options.nato_active = 1;
        options.dprk_active = 2;
        options.launch_while_active = true;
        let group = linked(2, &options);
        let nato_gate = names_of(&group, &only(&group, "Plan 1 Gate").targets);
        assert!(nato_gate.iter().any(|n| n == "Arm Plan 1"));
        assert!(nato_gate.iter().any(|n| n == "NATO Credit 1"));
        assert!(!nato_gate.iter().any(|n| n == "Plan 1 Start"));
        assert!(!nato_gate.iter().any(|n| n == "Hold Launches"));
        assert!(!nato_gate.iter().any(|n| n == "DPRK Credit 1"));
        let dprk_gate = names_of(&group, &only(&group, "Plan 2 Gate").targets);
        assert!(dprk_gate.iter().any(|n| n == "DPRK Credit 1"));
        assert!(
            only(&group, "Plan 1 Starter 1")
                .targets
                .iter()
                .any(|id| find_id(&group, *id).and_then(|e| e.name()) == Some("Plan 1 Start"))
        );
        let nato_end = many(&group, "MISSION END")
            .into_iter()
            .find(|e| {
                names_of(&group, &e.targets)
                    .iter()
                    .any(|n| n == "Plan 1 Return 1")
            })
            .expect("the NATO sortie returns a NATO credit");
        assert!(
            !names_of(&group, &nato_end.targets)
                .iter()
                .any(|n| n == "Plan 2 Return 1")
        );
        assert!(
            many(&group, "DPRK Credit 2").is_empty(),
            "one DPRK plan keeps one credit"
        );
    }

    #[test]
    fn inspect_rejects_a_group_with_no_zone_or_end() {
        let mut root = Il2Entity::new("Group");
        root.set_name("Bare");
        assert_eq!(
            inspect_air_plan(&root).unwrap_err(),
            "this group has no Zone IN"
        );
        let mut zone = Il2Entity::new("MCU_CheckZone");
        zone.index = Some(1);
        zone.set_name("Zone IN");
        root.children.push(zone);
        assert_eq!(
            inspect_air_plan(&root).unwrap_err(),
            "this group has no end timer"
        );
        let mut end = Il2Entity::new("MCU_Timer");
        end.index = Some(2);
        end.set_name("MISSION END");
        root.children.push(end);
        let info = inspect_air_plan(&root).unwrap();
        assert_eq!(info.zone_count, 1);
        assert_eq!(info.end_name, "MISSION END");
    }

    #[test]
    fn authored_targets_are_kept() {
        let options = AirOptions::default();
        let a = build_sortie(&one("NATO strike", true), (12345.0, 67890.0)).unwrap();
        let b = build_sortie(&one("DPRK strike", false), (50000.0, 60000.0)).unwrap();
        let group = link_air_task(
            &[
                AirTaskInput {
                    label: "a".into(),
                    root: a,
                    weight: 1,
                    duration_s: 0.0,
                    runs: 1,
                    spread: AirSpread::Even,
                    start_min: None,
                    slots: Vec::new(),
                },
                AirTaskInput {
                    label: "b".into(),
                    root: b,
                    weight: 9,
                    duration_s: 0.0,
                    runs: 1,
                    spread: AirSpread::Even,
                    start_min: None,
                    slots: Vec::new(),
                },
            ],
            &options,
        )
        .unwrap();
        let mut xs = Vec::new();
        group.for_each(&mut |e| {
            if e.block_type == "MCU_CheckZone" && is_zone_in_name(e.name().unwrap_or("")) {
                if let Some(x) = e.property("XPos") {
                    xs.push(x.to_string());
                }
            }
        });
        assert!(
            xs.iter().any(|x| x.starts_with("12345")),
            "zones moved off the authored target: {xs:?}"
        );
        assert!(
            xs.iter().any(|x| x.starts_with("50000")),
            "zones moved off the authored target: {xs:?}"
        );
        // Same minute on a timer: both launch, a gap apart, with no draw.
        assert!(many(&group, "Draw").is_empty());
    }

    #[test]
    fn ten_minute_steps_fill_a_hundred_minute_window() {
        let mut options = AirOptions::default();
        options.window_min = 100;
        options.first_delay_min = 10;
        options.period_min = 10;
        options.launches = 9;
        assert_eq!(marks_that_fit(&options), 9);
        let marks = schedule_secs(&options);
        assert_eq!(marks.len(), 9);
        assert!((marks[0] - 600.0).abs() < 0.01);
        assert!((marks[8] - 5400.0).abs() < 0.01);
        options.launches = 40;
        assert_eq!(launch_count(&options), 9);
        options.spread = AirSpread::Front;
        options.launches = 9;
        let front = schedule_secs(&options);
        assert!(front.last().copied().unwrap_or(0.0) <= 600.0 + (5400.0 - 600.0) * 0.5 + 0.01);
        options.spread = AirSpread::End;
        let end = schedule_secs(&options);
        assert!(end[0] >= 600.0 + (5400.0 - 600.0) * 0.5 - 0.01);
        options.launches = 1;
        options.spread = AirSpread::End;
        let single = schedule_secs(&options);
        assert!((single[0] - 5400.0).abs() < 0.01);
        options.spread = AirSpread::Even;
        let single = schedule_secs(&options);
        assert!((single[0] - 600.0).abs() < 0.01);
    }

    #[test]
    fn draw_applies_where_the_flight_estimates_overlap() {
        let both = [600.0, 1200.0];
        assert_eq!(exclusive_plan(100.0, 0.0, &both), None);
        assert_eq!(exclusive_plan(700.0, 0.0, &both), Some(1));
        assert_eq!(exclusive_plan(1300.0, 0.0, &both), None);
        assert_eq!(exclusive_plan(10.0, 0.0, &[0.0, 0.0]), None);
        assert!((flight_secs(36_000.0, 360.0) - 360.0).abs() < 0.01);
    }

    #[test]
    fn a_shorter_zone_window_is_not_the_whole_period() {
        let mut options = AirOptions::default();
        options.trigger = AirTrigger::Zone;
        options.period_min = 10;
        options.zone_open_min = 4;
        let group = linked(1, &options);
        assert_eq!(
            only(&group, "Plan 1 Zone Window").property("Time"),
            Some("240")
        );
    }

    fn assert_template_begin_is_silent(group: &Il2Entity) {
        let mut found = 0;
        group.for_each(&mut |entity| {
            if entity.block_type == "MCU_TR_MissionBegin"
                && entity.name() == Some("Translator Mission Begin")
            {
                found += 1;
                assert!(
                    entity.targets.is_empty(),
                    "the template still starts its own flight"
                );
            }
        });
        assert!(found > 0, "the cloned sortie lost Translator Mission Begin");
    }

    #[test]
    fn bombers_head_home_without_waiting_for_the_formation() {
        let def = builtin_library()
            .iter()
            .find(|d| d.script_part == "simpleb29")
            .unwrap();
        let mut root = build_sortie(def, default_target(0)).unwrap();
        let waits = |root: &Il2Entity| {
            let mut out = Vec::new();
            root.for_each(&mut |e| {
                if e.block_type == "MCU_CMD_Formation" {
                    out.push((
                        e.index.unwrap(),
                        e.property("WaitForWingmen").map(str::to_string),
                    ));
                }
            });
            out.sort();
            out
        };
        let forms = waits(&root);
        assert!(forms.len() >= 2, "{forms:?}");
        // Forming up before the IP waits; the re-form after the bomb run does not.
        assert!(
            forms.iter().any(|(_, w)| w.as_deref() == Some("1")),
            "{forms:?}"
        );
        assert!(
            forms.iter().any(|(_, w)| w.as_deref() == Some("0")),
            "{forms:?}"
        );
        // An older sortie that waited on the way home is put right, and only there.
        root.for_each_mut(&mut |e| {
            if e.block_type == "MCU_CMD_Formation" {
                e.set_property("WaitForWingmen", "1");
            }
        });
        let returns = forms
            .iter()
            .filter(|(_, w)| w.as_deref() == Some("0"))
            .count();
        assert_eq!(crate::template::no_wait_going_home(&mut root), returns);
        assert_eq!(waits(&root), forms);
    }

    #[test]
    fn dot_marks_share_a_dot_when_slots_are_fewer() {
        let at = |v: f64| vec![v];
        let s = vec![at(60.0), at(60.0), at(60.0), at(70.0)];
        let nato = [true; 4];
        // All launch: pushed a gap apart as before.
        assert_eq!(
            dot_marks(&s, &nato, 0),
            vec![at(60.0), at(90.0), at(120.0), at(150.0)]
        );
        assert_eq!(dot_marks(&s, &nato, 0), stagger_marks(&s));
        // Two of three: one shared mark, the next dot after both draws.
        assert_eq!(
            dot_marks(&s, &nato, 2),
            vec![at(60.0), at(60.0), at(60.0), at(120.0)]
        );
        // Enough slots for the whole dot: as if unlimited.
        assert_eq!(dot_marks(&s, &nato, 3), dot_marks(&s, &nato, 0));
        // NATO and DPRK at the same minute are two dots, a gap apart.
        let mixed = [true, true, false, false];
        let s2 = vec![at(60.0), at(60.0), at(60.0), at(60.0)];
        assert_eq!(
            dot_marks(&s2, &mixed, 1),
            vec![at(60.0), at(60.0), at(90.0), at(90.0)]
        );
        // Sharing dots: all four in one draw.
        let shared = AirOptions {
            dots_shared: true,
            ..AirOptions::default()
        };
        assert_eq!(
            dot_marks(&s2, &dot_sides(&shared, &mixed), 1),
            vec![at(60.0); 4]
        );
        // The file keeps both settings.
        let back = options_from_desc(
            options_desc(&AirOptions {
                dot_slots: 2,
                ..shared.clone()
            })
            .trim_matches('"'),
        )
        .unwrap();
        assert_eq!((back.dot_slots, back.dots_shared), (2, true));
    }

    #[test]
    fn launches_lay_onto_time_slots() {
        assert_eq!(lay_slots(18, 3, AirSpread::Front, 0), vec![0, 1, 2]);
        assert_eq!(lay_slots(18, 3, AirSpread::End, 0), vec![15, 16, 17]);
        assert_eq!(lay_slots(18, 3, AirSpread::Even, 0), vec![0, 9, 17]);
        assert_eq!(lay_slots(18, 2, AirSpread::Middle, 0), vec![8, 9]);
        assert_eq!(lay_slots(18, 1, AirSpread::Front, 4), vec![4]);
        let options = AirOptions::default();
        assert_eq!(slot_count(&options), 18);
        assert_eq!(slot_secs(&options, 0), 60.0, "the first slot launches a minute in");
        assert_eq!(slot_secs(&options, 3), 1_800.0);
    }

    #[test]
    fn slotted_sorties_launch_at_their_slots_and_the_file_keeps_them() {
        let mut a = input(&one("NATO strike", true), 0, 1);
        a.runs = 2;
        a.slots = vec![0, 6];
        a.weight = 7;
        let mut b = input(&one("NATO strike", true), 1, 1);
        b.slots = vec![0];
        let options = AirOptions::default().for_generate();
        let group = link_air_task(&[a.clone(), b], &options).unwrap();
        // Two in the first slot: 1:00 and 30 s later; the second run at 1 h.
        let mut marks: Vec<f64> = (1..=3)
            .map(|k| {
                only(&group, &format!("Mark {k}"))
                    .property("Time")
                    .unwrap()
                    .parse()
                    .unwrap()
            })
            .collect();
        marks.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(marks, vec![60.0, 90.0, 3_600.0]);
        let starts = many(&group, "Plan 1 Start");
        assert!(
            starts[0].property("Desc").unwrap().contains("slots=0,6"),
            "{:?}",
            starts[0].property("Desc")
        );
        // Slots and Preference come back from the file.
        let sortie = group
            .children
            .iter()
            .find(|c| {
                c.block_type == "Group"
                    && starts[0].targets.iter().any(|t| {
                        let mut hit = false;
                        c.for_each(&mut |e| hit |= e.index == Some(*t));
                        hit
                    })
            })
            .unwrap();
        assert_eq!(recall_sortie_slots(&group, sortie), Some(vec![0, 6]));
        assert_eq!(recall_sortie_pref(&group, sortie), Some(7));
    }

    #[test]
    fn a_slot_can_launch_fewer_than_it_holds() {
        let mut a = input(&one("NATO strike", true), 0, 1);
        a.slots = vec![0];
        a.weight = 2;
        let mut b = input(&one("NATO strike", true), 1, 1);
        b.slots = vec![0];
        b.weight = 8;
        let mut options = AirOptions::default().for_generate();
        // All launch by default: two marks, 30 s apart.
        let group = link_air_task(&[a.clone(), b.clone()], &options).unwrap();
        assert_eq!(many(&group, "Mark 2").len(), 1);
        // One from slot 0: one shared mark and a draw between the two.
        options.set_launches_in_slot(0, 1);
        let group = link_air_task(&[a, b], &options).unwrap();
        assert!(many(&group, "Mark 2").is_empty());
        assert_eq!(only(&group, "Mark 1").property("Time"), Some("60"));
        assert!(!many(&group, "Draw").is_empty() || !many(&group, "Draw 1").is_empty());
        // The file keeps the slot's number.
        let desc = options_desc(&options);
        assert!(desc.contains("caps=0:1"), "{desc}");
        let back = options_from_desc(desc.trim_matches('"')).unwrap();
        assert_eq!(back.launches_in_slot(0), 1);
        assert_eq!(back.launches_in_slot(3), 0);
        // Strictly one package at a time: the single launch lock.
        let strict = AirOptions {
            one_at_a_time: true,
            ..AirOptions::default()
        };
        assert!(!strict.for_generate().launch_while_active);
        let group = link_air_task(&[input(&one("NATO strike", true), 0, 1)], &strict.for_generate()).unwrap();
        assert_eq!(many(&group, "Hold Launches").len(), 1);
        let back = options_from_desc(options_desc(&strict).trim_matches('"')).unwrap();
        assert!(back.one_at_a_time);
        assert!(AirOptions::default().for_generate().launch_while_active);
    }

    #[test]
    fn scrambles_get_the_slots_between_timed_launches() {
        // One launch at 1 h that is back at 1 h 40; scramble holds 15 min.
        let open = scramble_open_windows(&[(3_600.0, 6_000.0)], 900.0, 600.0, 10_800.0);
        // Closed from the 40 min slot edge (60 - 15 - 0.5 min, floored) to 1 h 40.
        assert_eq!(open, vec![(0.0, 2_400.0), (6_000.0, 10_800.0)]);
    }

    #[test]
    fn a_sortie_takes_dots_by_its_distribution() {
        let dots = [0.0, 10.0, 20.0, 30.0, 40.0, 50.0];
        assert_eq!(pick_dots(&dots, 2, AirSpread::Front), vec![0.0, 10.0]);
        assert_eq!(pick_dots(&dots, 2, AirSpread::End), vec![40.0, 50.0]);
        assert_eq!(pick_dots(&dots, 2, AirSpread::Middle), vec![20.0, 30.0]);
        assert_eq!(pick_dots(&dots, 3, AirSpread::Even), vec![0.0, 30.0, 50.0]);
        assert_eq!(pick_dots(&dots, 9, AirSpread::Even), dots.to_vec());
    }

    #[test]
    fn two_sorties_on_the_same_minute_launch_a_gap_apart() {
        let group = linked(2, &AirOptions::default());
        // Both ask for minute 1. The second waits LAUNCH_GAP_S, and both fly.
        assert_eq!(only(&group, "Mark 1").property("Time"), Some("60"));
        assert_eq!(only(&group, "Mark 2").property("Time"), Some("90"));
        assert!(many(&group, "Mark 3").is_empty());
        assert!(many(&group, "Draw").is_empty());
        let first = names_of(&group, &only(&group, "Zone Chance 1").targets);
        assert!(first.iter().any(|n| n == "Plan 1 Gate"), "{first:?}");
        let second = names_of(&group, &only(&group, "Zone Chance 2").targets);
        assert!(second.iter().any(|n| n == "Plan 2 Gate"), "{second:?}");
        assert_template_begin_is_silent(&group);
        assert_eq!(many(&group, "Translator Mission Begin").len(), 2);
    }

    #[test]
    fn each_sortie_keeps_its_own_start_and_the_file_remembers_it() {
        let mut a = input(&one("NATO strike", true), 0, 1);
        a.start_min = Some(5);
        let mut b = input(&one("DPRK strike", false), 1, 1);
        b.start_min = Some(12);
        // A dot every minute, so each start is a dot of its own.
        let every_minute = AirOptions {
            period_min: 1,
            ..AirOptions::default()
        };
        let group = link_air_task(&[a.clone(), b.clone()], &every_minute).unwrap();
        assert_eq!(only(&group, "Mark 1").property("Time"), Some("300"));
        assert_eq!(only(&group, "Mark 2").property("Time"), Some("720"));
        // The test inputs carry Preference 1, so it is written too.
        assert_eq!(
            only(&group, "Plan 1 Start").property("Desc"),
            Some("\"start=5 pref=1\"")
        );
        let sorties: Vec<&Il2Entity> = group
            .children
            .iter()
            .filter(|child| child.name() != Some(LOGIC_GROUP))
            .collect();
        assert_eq!(recall_sortie_start(&group, sorties[0]), Some(5));
        assert_eq!(recall_sortie_start(&group, sorties[1]), Some(12));
    }

    #[test]
    fn stagger_pushes_only_marks_that_are_too_close() {
        let gap = LAUNCH_GAP_S;
        // Three sorties on minute 1, one at 5:10, and one 10 s after that.
        let out = stagger_marks(&[
            vec![60.0, 1260.0],
            vec![60.0],
            vec![60.0],
            vec![310.0],
            vec![320.0],
        ]);
        assert_eq!(out[0], vec![60.0, 1260.0]);
        assert_eq!(out[1], vec![60.0 + gap]);
        assert_eq!(out[2], vec![60.0 + 2.0 * gap]);
        assert_eq!(out[3], vec![310.0]);
        assert_eq!(out[4], vec![310.0 + gap]);
        // Nothing to move.
        assert_eq!(
            stagger_marks(&[vec![0.0, 600.0], vec![300.0]]),
            vec![vec![0.0, 600.0], vec![300.0]]
        );
    }

    #[test]
    fn a_sortie_read_out_of_a_package_drops_links_into_it() {
        // Two sorties and their logic, as Generate writes them.
        let plans = [
            input(&one("NATO strike", true), 0, 1),
            input(&one("DPRK strike", false), 1, 1),
        ];
        let pack = link_air_task(&plans, &AirOptions::default()).unwrap();
        let logic = pack.find_by_name(LOGIC_GROUP).unwrap();
        let restore = logic.children.iter().find_map(|e| e.index).unwrap();
        let mut sortie = pack.children[0].clone();
        let other = pack.children[1].clone();
        let other_end = end_timer_id(&other).unwrap();
        // A stale end timer that also fires the other sortie, and a stale kill hook.
        let end = end_timer_id(&sortie).unwrap();
        find_mut(&mut sortie, end).unwrap().append_target(other_end);
        find_mut(&mut sortie, end).unwrap().append_target(restore);
        let mut plane = None;
        sortie.for_each(&mut |e| {
            if plane.is_none() && e.block_type == "Plane" {
                plane = e.index;
            }
        });
        find_mut(&mut sortie, end)
            .unwrap()
            .append_target(plane.unwrap());
        let own_targets = find_ref(&pack.children[0], end).unwrap().targets.clone();
        let mut hooked = None;
        sortie.for_each_mut(&mut |e| {
            if hooked.is_none() && e.block_type == "MCU_TR_Entity" {
                let mut events = Il2Entity::new("OnEvents");
                let mut event = Il2Entity::new("OnEvent");
                event.set_property("Type", "13");
                event.set_property("TarId", other_end.to_string());
                events.children.push(event);
                e.children.push(events);
                hooked = e.index;
            }
        });
        let dropped = detach_from_pack(&mut sortie);
        assert!(dropped >= 4, "{dropped}");
        let own = index_set(&sortie);
        let end_targets = &find_ref(&sortie, end).unwrap().targets;
        assert!(
            end_targets.iter().all(|id| own.contains(id)),
            "{end_targets:?}"
        );
        assert!(
            !end_targets.contains(&plane.unwrap()),
            "an end timer cannot target a Plane"
        );
        // Links inside the sortie stay.
        let kept: Vec<i32> = own_targets
            .into_iter()
            .filter(|id| own.contains(id))
            .collect();
        assert_eq!(end_targets, &kept);
        let mut stale = 0;
        sortie.for_each(&mut |e| {
            if e.block_type == "OnEvent"
                && e.property("TarId").and_then(|v| v.parse::<i32>().ok()) == Some(other_end)
            {
                stale += 1;
            }
        });
        assert_eq!(stale, 0);
    }

    #[test]
    fn times_in_the_order_builds_one_flight_per_firing() {
        let mut plan = input(&one("NATO strike", true), 0, 1);
        plan.runs = 3;
        plan.spread = AirSpread::Even;
        let mut options = AirOptions::default();
        options.window_min = 60;
        options.period_min = 10;
        options.first_delay_min = 0;
        let group = link_air_task(std::slice::from_ref(&plan), &options).unwrap();
        assert_eq!(many(&group, "MISSION END").len(), 3);
        assert_eq!(only(&group, "Mark 1").property("Time"), Some("0"));
        // Three of the six dots (0, 10, … 50 min), spread evenly.
        assert_eq!(only(&group, "Mark 2").property("Time"), Some("1800"));
        assert_eq!(only(&group, "Mark 3").property("Time"), Some("3000"));
        assert!(many(&group, "Mark 4").is_empty());
        assert!(many(&group, "Draw").is_empty());
        assert_template_begin_is_silent(&group);
        let mark = names_of(&group, &only(&group, "Mark 2").targets);
        assert_eq!(mark, vec!["Launch 2".to_string()]);
        let chance = names_of(&group, &only(&group, "Zone Chance 2").targets);
        assert!(chance.iter().any(|name| name == "Plan 2 Gate"));
    }

    #[test]
    fn launch_settings_come_back_from_the_file() {
        let mut options = AirOptions::default();
        options.window_min = 90;
        options.first_delay_min = 10;
        options.period_min = 15;
        options.quiet_pct = 25;
        options.zone_chance_pct = 80;
        options.launch_while_active = true;
        let mut plan = input(&one("NATO strike", true), 0, 1);
        plan.runs = 12;
        let group = link_air_task(std::slice::from_ref(&plan), &options).unwrap();
        let group = parse_group_file(&serialize_group(&group)).expect("round trip");
        assert_eq!(recall_air_options(&group), Some(options.clone()));

        let mut older = group;
        older
            .find_by_name_mut(LOGIC_GROUP)
            .unwrap()
            .set_property("Desc", "\"\"");
        let got = recall_air_options(&older).unwrap();
        assert_eq!(got.trigger, AirTrigger::Clock);
        assert_eq!(got.window_min, 90);
        assert_eq!(got.first_delay_min, 10);
        assert_eq!(got.period_min, 15);
        assert_eq!(got.quiet_pct, 25);
        assert_eq!(got.zone_chance_pct, 80);
        assert!(got.launch_while_active);

        options.trigger = AirTrigger::Zone;
        options.launch_while_active = false;
        options.budget = 3;
        options.extension_min = 4;
        options.zone_open_min = 2;
        options.first_delay_min = 5;
        options.period_min = 10;
        options.window_min = 60;
        let zone = linked(1, &options);
        let zone = parse_group_file(&serialize_group(&zone)).expect("zone round trip");
        assert_eq!(recall_air_options(&zone), Some(options.clone()));
        let mut older = zone;
        older
            .find_by_name_mut(LOGIC_GROUP)
            .unwrap()
            .set_property("Desc", "\"\"");
        let got = recall_air_options(&older).unwrap();
        assert_eq!(got.trigger, AirTrigger::Zone);
        assert_eq!(got.window_min, 60);
        assert_eq!(got.first_delay_min, 5);
        assert_eq!(got.period_min, 10);
        assert_eq!(got.budget, 3);
        assert_eq!(got.extension_min, 4);
        assert_eq!(got.zone_open_min, 2);
    }
}

/// A small model of the IL-2 MCU logic, for checking the generated chains
/// without the game: Timers count `Time` and then fire their targets
/// (`Random` 0 never fires), Activate / Deactivate act at once on their
/// Targets and Objects, a deactivated MCU ignores pulses, and a second pulse
/// restarts a running timer. What Deactivate does to a running timer, and in
/// which order pulses due at the same instant run, are left open: tests run
/// every combination.
#[cfg(test)]
mod stray_kill_tests {
    use super::*;

    fn group(name: &str, children: Vec<Il2Entity>) -> Il2Entity {
        let mut g = Il2Entity::new("Group");
        g.set_name(name);
        g.children = children;
        g
    }

    fn node(block: &str, index: i32) -> Il2Entity {
        let mut e = Il2Entity::new(block);
        e.index = Some(index);
        e
    }

    fn plane_entity(index: i32, events: &[(i32, i32)]) -> Il2Entity {
        let mut e = node("MCU_TR_Entity", index);
        let mut list = Il2Entity::new("OnEvents");
        for (kind, target) in events {
            let mut event = Il2Entity::new("OnEvent");
            event.set_property("Type", kind.to_string());
            event.set_property("TarId", target.to_string());
            list.children.push(event);
        }
        e.children.push(list);
        e
    }

    fn kills(root: &Il2Entity, index: i32) -> Vec<i32> {
        let mut out = Vec::new();
        root.for_each(&mut |e| {
            if e.index == Some(index) {
                for list in &e.children {
                    for event in &list.children {
                        out.push(event.property("TarId").unwrap().parse().unwrap());
                    }
                }
            }
        });
        out
    }

    /// Iron Canopy and HomeBy, as written before 2026-12-14.
    #[test]
    fn a_kill_stays_in_its_own_sortie_or_reaches_an_objective() {
        let raid = |base: i32, events: &[(i32, i32)]| {
            group(
                "B29",
                vec![
                    plane_entity(base, events),
                    node("MCU_Counter", base + 1),
                    node("MCU_Waypoint", base + 2),
                ],
            )
        };
        let mut root = group(
            "Korea Base Map",
            vec![
                group(
                    PACKAGE_GROUP,
                    vec![
                        // Own counter, own waypoint, one of the other raid,
                        // the objective, its end warning, an Index that is gone.
                        raid(
                            10,
                            &[(13, 11), (13, 12), (13, 22), (13, 41), (13, 42), (13, 999), (9, 22)],
                        ),
                        raid(20, &[(13, 21)]),
                    ],
                ),
                group(
                    "Eastern Fighters",
                    vec![plane_entity(30, &[(13, 21), (13, 31), (13, 41)]), node("MCU_Counter", 31)],
                ),
                group(
                    OBJECTIVES_GROUP,
                    vec![node("MCU_Counter", 41), node("MCU_Timer", 42)],
                ),
            ],
        );
        assert_eq!(drop_stray_kills(&mut root), 5);
        assert_eq!(kills(&root, 10), vec![11, 41, 22], "only kills are judged");
        assert_eq!(kills(&root, 20), vec![21]);
        assert_eq!(kills(&root, 30), vec![31, 41]);
        assert_eq!(drop_stray_kills(&mut root), 0);
    }
}

#[cfg(test)]
pub(crate) mod logic_sim {
    use std::collections::HashMap;

    use crate::ast::Il2Entity;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Off {
        /// The countdown is held and continues when activated again
        /// (reported on the IL-2 forum).
        Pause,
        /// The countdown is dropped.
        Cancel,
    }

    pub struct Sim {
        kind: HashMap<i32, String>,
        name: HashMap<i32, String>,
        time: HashMap<i32, f64>,
        random: HashMap<i32, i32>,
        targets: HashMap<i32, Vec<i32>>,
        objects: HashMap<i32, Vec<i32>>,
        /// (pulses needed, starts over afterwards) and the pulses so far.
        count: HashMap<i32, (u32, bool)>,
        seen: HashMap<i32, u32>,
        enabled: HashMap<i32, bool>,
        due: Vec<(f64, u64, i32)>,
        held: HashMap<i32, f64>,
        seq: u64,
        now: f64,
        off: Off,
        newest_first: bool,
        /// (time, Index) of every timer that fired and every pulse that left
        /// the modelled group.
        pub log: Vec<(f64, i32)>,
    }

    impl Sim {
        pub fn new(root: &Il2Entity, off: Off, newest_first: bool) -> Self {
            let mut sim = Sim {
                kind: HashMap::new(),
                name: HashMap::new(),
                time: HashMap::new(),
                random: HashMap::new(),
                targets: HashMap::new(),
                objects: HashMap::new(),
                count: HashMap::new(),
                seen: HashMap::new(),
                enabled: HashMap::new(),
                due: Vec::new(),
                held: HashMap::new(),
                seq: 0,
                now: 0.0,
                off,
                newest_first,
                log: Vec::new(),
            };
            root.for_each(&mut |e| {
                let Some(i) = e.index else { return };
                if !e.block_type.starts_with("MCU_") {
                    return;
                }
                sim.kind.insert(i, e.block_type.clone());
                sim.name.insert(i, e.name().unwrap_or("").to_string());
                let num = |k: &str| e.property(k).and_then(|v| v.trim().parse::<f64>().ok());
                sim.time.insert(i, num("Time").unwrap_or(0.0));
                sim.random.insert(i, num("Random").unwrap_or(100.0) as i32);
                sim.targets.insert(i, e.targets.clone());
                sim.objects.insert(i, e.objects.clone());
                if e.block_type == "MCU_Counter" {
                    let need = num("Counter").unwrap_or(1.0).max(1.0) as u32;
                    sim.count.insert(i, (need, num("Dropcount") == Some(1.0)));
                }
                sim.enabled
                    .insert(i, e.property("Enabled").map(str::trim) != Some("0"));
            });
            sim
        }

        pub fn id(&self, name: &str) -> i32 {
            let mut ids: Vec<i32> = self
                .name
                .iter()
                .filter(|(_, n)| n.as_str() == name)
                .map(|(i, _)| *i)
                .collect();
            assert_eq!(ids.len(), 1, "{name}");
            ids.pop().unwrap()
        }

        /// True when `id` is an MCU of the modelled group.
        pub fn id_known(&self, id: i32) -> bool {
            self.kind.contains_key(&id)
        }

        pub fn is_on(&self, id: i32) -> bool {
            self.enabled.get(&id).copied().unwrap_or(false)
        }

        /// How often the MCU called `name` fired.
        pub fn fired(&self, name: &str) -> usize {
            let id = self.id(name);
            self.log.iter().filter(|(_, i)| *i == id).count()
        }

        pub fn pulse(&mut self, id: i32) {
            let Some(kind) = self.kind.get(&id).cloned() else {
                self.log.push((self.now, id));
                return;
            };
            if !self.is_on(id) {
                return;
            }
            match kind.as_str() {
                "MCU_Timer" => {
                    if self.random[&id] <= 0 {
                        return;
                    }
                    self.due.retain(|d| d.2 != id);
                    self.held.remove(&id);
                    self.seq += 1;
                    self.due.push((self.now + self.time[&id], self.seq, id));
                }
                "MCU_Activate" | "MCU_Deactivate" => {
                    let on = kind == "MCU_Activate";
                    let mut hit = self.targets[&id].clone();
                    hit.extend(self.objects[&id].iter().copied());
                    for t in hit {
                        self.switch(t, on);
                    }
                }
                "MCU_Counter" => {
                    let (need, again) = self.count[&id];
                    let seen = self.seen.entry(id).or_insert(0);
                    *seen += 1;
                    if *seen != need {
                        return;
                    }
                    if again {
                        *seen = 0;
                    }
                    self.log.push((self.now, id));
                    for t in self.targets[&id].clone() {
                        self.pulse(t);
                    }
                }
                _ => {
                    self.log.push((self.now, id));
                    for t in self.targets[&id].clone() {
                        self.pulse(t);
                    }
                }
            }
        }

        fn switch(&mut self, id: i32, on: bool) {
            let was = self.is_on(id);
            self.enabled.insert(id, on);
            if on && !was {
                if let Some(left) = self.held.remove(&id) {
                    self.seq += 1;
                    self.due.push((self.now + left, self.seq, id));
                }
            } else if !on
                && was
                && let Some(at) = self.due.iter().position(|d| d.2 == id)
            {
                let (when, _, _) = self.due.remove(at);
                if self.off == Off::Pause {
                    self.held.insert(id, (when - self.now).max(0.0));
                }
            }
        }

        /// Run every countdown that ends at or before `until`.
        pub fn run(&mut self, until: f64) {
            loop {
                let newest = self.newest_first;
                let pick = self
                    .due
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| d.0 <= until + 1e-9)
                    .min_by(|a, b| {
                        a.1.0.partial_cmp(&b.1.0).unwrap().then(if newest {
                            b.1.1.cmp(&a.1.1)
                        } else {
                            a.1.1.cmp(&b.1.1)
                        })
                    })
                    .map(|(i, _)| i);
                let Some(at) = pick else { break };
                let (when, _, id) = self.due.remove(at);
                self.now = when;
                self.log.push((when, id));
                for t in self.targets[&id].clone() {
                    self.pulse(t);
                }
            }
            self.now = until;
        }
    }
}

#[cfg(test)]
mod chain_tests {
    use super::logic_sim::{Off, Sim};
    use super::*;

    const WAYS: [(Off, bool); 4] = [
        (Off::Pause, false),
        (Off::Pause, true),
        (Off::Cancel, false),
        (Off::Cancel, true),
    ];

    fn nato_package(n: usize, active: u32) -> Il2Entity {
        let plans: Vec<AirTaskInput> = (0..n)
            .map(|i| {
                let def = SortieDef {
                    id: "test",
                    name: "NATO strike",
                    side: "NATO",
                    script_part: "f80c10",
                    ships: 1,
                    boxes: 1,
                    country: 601,
                    skill: 2,
                    nato: true,
                };
                let root = build_sortie(&def, default_target(i)).expect("sortie");
                AirTaskInput {
                    label: format!("NATO {}", i + 1),
                    root,
                    weight: 5,
                    duration_s: 0.0,
                    runs: 1,
                    spread: AirSpread::Even,
                    start_min: Some(1),
                    slots: Vec::new(),
                }
            })
            .collect();
        let options = AirOptions {
            nato_active: active,
            launch_while_active: true,
            ..AirOptions::default()
        };
        link_air_task(&plans, &options).unwrap()
    }

    fn started(root: &Il2Entity, off: Off, newest: bool, until: f64) -> Sim {
        let mut sim = Sim::new(root, off, newest);
        let begin = sim.id(BEGIN_NAME);
        sim.pulse(begin);
        sim.run(until);
        sim
    }

    #[test]
    fn two_nato_sorties_a_gap_apart_both_launch() {
        // TheNightShift: B-29 at 1:00, F-86 at 1:30, NATO Active at Once 2.
        let root = nato_package(2, 2);
        for (off, newest) in WAYS {
            let sim = started(&root, off, newest, 300.0);
            assert_eq!(sim.fired("Plan 1 Start"), 1, "{off:?} newest={newest}");
            assert_eq!(sim.fired("Plan 2 Start"), 1, "{off:?} newest={newest}");
            // One launch spends one credit.
            assert_eq!(sim.fired("NATO Launch 1"), 1, "{off:?} newest={newest}");
            assert_eq!(sim.fired("NATO Launch 2"), 1, "{off:?} newest={newest}");
        }
    }

    #[test]
    fn a_full_cap_keeps_the_next_sortie_on_the_ground() {
        let root = nato_package(3, 2);
        for (off, newest) in WAYS {
            let sim = started(&root, off, newest, 300.0);
            assert_eq!(sim.fired("Plan 1 Start"), 1);
            assert_eq!(sim.fired("Plan 2 Start"), 1);
            assert_eq!(sim.fired("Plan 3 Start"), 0, "{off:?} newest={newest}");
        }
    }

    #[test]
    fn a_sortie_that_ends_gives_back_one_credit() {
        let root = nato_package(2, 2);
        for (off, newest) in WAYS {
            let mut sim = started(&root, off, newest, 300.0);
            let credits = [sim.id("NATO Credit 1"), sim.id("NATO Credit 2")];
            assert!(credits.iter().all(|c| !sim.is_on(*c)), "both spent");
            // The first sortie's MISSION END pulses the restore chain.
            let end = end_timer_id(&root.children[0]).unwrap();
            let entry: Vec<i32> = find_ref(&root, end)
                .unwrap()
                .targets
                .iter()
                .copied()
                .filter(|t| sim.id_known(*t))
                .collect();
            for t in entry {
                sim.pulse(t);
            }
            sim.run(320.0);
            let free = credits.iter().filter(|c| sim.is_on(**c)).count();
            assert_eq!(free, 1, "{off:?} newest={newest}");
        }
    }

    /// The flights arrive nowhere by themselves; the test says when they end.
    fn parked(mut root: Il2Entity) -> Il2Entity {
        root.for_each_mut(&mut |e| {
            if e.block_type == "MCU_Waypoint" || e.block_type == "MCU_Proximity" {
                e.set_targets(Vec::new());
            }
        });
        root
    }

    fn free(sim: &Sim, slots: usize) -> usize {
        (1..=slots)
            .filter(|n| sim.is_on(sim.id(&format!("NATO Credit {n}"))))
            .count()
    }

    #[test]
    fn two_sorties_that_end_together_give_back_two_credits() {
        let root = parked(nato_package(3, 2));
        let ends: Vec<i32> = (0..2)
            .map(|k| end_timer_id(&root.children[k]).unwrap())
            .collect();
        for (off, newest) in WAYS {
            for gap in [0.0, 0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.5, 2.0] {
                let mut sim = started(&root, off, newest, 300.0);
                assert_eq!(free(&sim, 2), 0);
                sim.pulse(ends[0]);
                sim.run(300.0 + gap);
                sim.pulse(ends[1]);
                sim.run(320.0);
                assert_eq!(free(&sim, 2), 2, "{off:?} newest={newest} gap={gap}");
            }
        }
    }

    #[test]
    fn a_strike_shot_down_on_the_way_home_ends_once() {
        let mut root = parked(nato_package(2, 1));
        // The second flight starts well after the first is lost.
        root.for_each_mut(&mut |e| {
            if e.name() == Some("Mark 2") {
                e.set_property("Time", "400");
            }
        });
        let own = |name: &str| root.children[0].find_by_name(name).and_then(|e| e.index).unwrap();
        for (off, newest) in WAYS {
            let mut sim = started(&root, off, newest, 200.0);
            sim.pulse(own("Goto WP 2"));
            sim.run(300.0);
            sim.pulse(own(crate::template::ALL_DESTROYED));
            sim.run(500.0);
            assert_eq!(sim.fired("Plan 2 Start"), 1, "{off:?}");
            assert_eq!(free(&sim, 1), 0, "the second flight holds the credit");
            sim.run(1_500.0);
            let ended = |id: i32| sim.log.iter().filter(|(_, i)| *i == id).count();
            assert_eq!(ended(own("FAILSAFE WP2")), 1, "the long failsafe still runs out");
            assert_eq!(ended(own("MISSION END")), 1, "{off:?} newest={newest}");
            let second = end_timer_id(&root.children[1]).unwrap();
            assert_eq!(free(&sim, 1), ended(second), "{off:?}: and gives no second credit");
        }
    }

    #[test]
    fn a_cap_shift_starts_however_the_cap_is_launched() {
        let def = builtin_library()
            .iter()
            .find(|d| d.nato && !d.strike_only())
            .unwrap();
        let mut cap = build_cap(def, default_target(0)).unwrap();
        crate::template::ensure_cap_shift(&mut cap, 20);
        crate::template::ensure_cap_shift(&mut cap, 20);
        for trigger in AirTrigger::ALL {
            let plan = AirTaskInput {
                label: "CAP".into(),
                root: cap.clone(),
                weight: 1,
                duration_s: 1_200.0,
                runs: 1,
                spread: AirSpread::Even,
                start_min: None,
                slots: Vec::new(),
            };
            let options = AirOptions {
                trigger,
                ..AirOptions::default()
            };
            let root = link_air_task(&[plan], &options).unwrap();
            let shift = root.find_by_name("CAP Shift").unwrap().index.unwrap();
            let mut from = Vec::new();
            root.for_each(&mut |e| {
                let links = e.targets.iter().filter(|id| **id == shift).count();
                from.extend(vec![e.name().unwrap_or("").to_string(); links]);
            });
            assert_eq!(from, ["MISSION BEGIN"], "{trigger:?}");
            let begin = root.find_by_name("MISSION BEGIN").unwrap().index.unwrap();
            let zone = root.find_by_name("Zone IN").unwrap();
            assert_eq!(zone.targets.contains(&begin), trigger == AirTrigger::Zone);
        }
    }

    #[test]
    fn a_cap_with_a_shift_loads_into_the_builder_with_its_aborts() {
        let def = builtin_library()
            .iter()
            .find(|d| d.nato && !d.strike_only())
            .unwrap();
        let cap = build_cap(def, default_target(0)).unwrap();
        let mut shifted = cap.clone();
        crate::template::ensure_cap_shift(&mut shifted, 20);
        let load = |g: &Il2Entity| {
            crate::template::load_template(g, &crate::template::bundled_catalog()).unwrap()
        };
        let (plain, back) = (load(&cap), load(&shifted));
        assert_eq!(back.warnings, plain.warnings);
        for (a, b) in plain.options.seats.iter().zip(&back.options.seats) {
            assert!(a.events.len() > 1);
            assert_eq!(format!("{:?}", a.events), format!("{:?}", b.events));
            assert_eq!(a.orders.len(), b.orders.len());
        }
    }
}
