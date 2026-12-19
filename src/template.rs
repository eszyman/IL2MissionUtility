//! template.rs — Template Builder core
//!
//! Builds one proximity-triggered unit group from `TemplateOptions`:
//! `Logic` (Zone IN / Zone Out checkzones, `ENABLE / PULSE IN` pulse,
//! Activate or Spawn bring-up with optional `DeathCount` → `COOLDOWN`
//! repeat, and the `MISSION END` cleanup hub — `Force Complete - High`,
//! optional `RTB DELAY` → `RTB East/West n`, then deactivate; Spawn also
//! deletes the unit entities),
//! `Units` (cloned object + `MCU_TR_Entity` pairs, wingmen target-linked
//! to their lead), `Orders` (command MCUs), and `Waypoints` (`WP n` path
//! hops). Owns the seat model and its bookkeeping — catalog loading
//! (`bundled_catalog` from `assets/Models.Group` + user groups), order
//! chain normalization and index remapping, Goto WP insertion,
//! attack-area suggestions from `weapon_range`, and the order tree layout
//! the GUI draws. It does NOT write `NodeGates` (fighter packs are linked
//! by `pack.rs`), does not own payload/mod data (the seat only holds
//! `payload_id` / `mod_mask` — `payloads.rs` owns the catalog). A `WP n`
//! hop sits on the +X line unless that Goto stores an offset
//! (`wp_north_m` / `wp_east_m`) or a loop (`loop_to`). Mission packages
//! (`apply_mission_package`) fill those for a CAP diamond or a strike
//! (`light_strike_orders`: Pairs, IP, a waypoint on the target that starts
//! a 3 km AttackArea and the time on target, out of bombs or ammo, Force
//! Complete, home at high priority, Mission Complete, with both legs
//! bounded by `OrderSpec::leg_failsafes`). A B-29 lead gets the heavy
//! raid instead (`heavy_strike_orders`): Combat box (26) at 8000 m, IP at
//! least 10 km out, bomb-run WP over the target (Area 10 km) → 1 km
//! AttackArea 10 min medium, Time on Target from `Bombs Away` (a Complex
//! Trigger filtered to the flight's country and bomber script, plus each
//! bomber's BingoBombs and FAILSAFE TARGET), and optional abort on losses
//! (`TemplateSeat::abort_losses`, `wire_abort`). `sync_strike_flights`
//! keeps strike wingmen at the lead's height with its ALL DESTROYED hook.
//! Any Goto → AttackArea → Time on Target → Goto home route
//! (`is_attack_route_lead`) can also leave early when the flight is out of
//! bombs (`OrderSpec::bingo_exit`, `wire_bingo_exit`) and abort on kills
//! only / while an enemy is near the lead (`abort_on_damage`,
//! `abort_enemy_m`), as the developers' IL-10 raid does. Activate /
//! Deactivate reach MCUs through Targets and only entities and Complex
//! Triggers through Objects, as the developers' files do. Leave early can
//! count gun ammunition instead of bombs (`bingo_guns`, `Out of Ammo`), and
//! a strike lead can engage enemy aircraft (`engage_enemy_m`, `wire_engage`:
//! `Engage Near` proximity → break, scrub, an Attack Air area around the
//! target for `engage_s`, then home); `is_engage_area` keeps that area out
//! of the strike-aiming helpers. `engage_dump` drops the ordnance on the
//! break (and switches an out-of-bombs exit off), `engage_route_only` ends
//! the watch when the attack starts and names the area `Engage Air Route`,
//! sized to the farthest route point (`route_reach`, re-sized by
//! `place_strike_at`).
//!
//! ## Public API
//! * `struct TemplateOptions` + `fn generate_template` — the build.
//! * `fn load_template` / `struct TemplateLoad` — fill the builder from a
//!   `.Group` (native Template Builder files round-trip; other layouts are
//!   rebuilt from units + orders, with warnings for anything dropped).
//! * Seats: `TemplateSeat`, `CatalogUnit`, `FlightRole`, `PlaneStart`,
//!   `append_seat`, `replace_seat_unit`, `copy_seat_attributes`,
//!   `move_seat`, `apply_formation_numbers`, `last_lead_index`,
//!   `apply_plane_start` / `AIR_START_ALTITUDE_M` (airstart defaults to
//!   1500 m for every aircraft),
//!   `remap_seat_index` / `remap_index_vec` / `remap_event_then`.
//! * Orders / events: `OrderSpec` (`for_kind` / `for_unit`), `OrderKind`,
//!   `EntityEvent`, `EventHook` / `EventThen`, `normalize_order_chain`,
//!   `insert_goto_waypoint_after`, `set_report_following`,
//!   `used_waypoint_count` / `next_waypoint_number`,
//!   `MissionPackage` / `apply_mission_package`,
//!   `waypoint_offset_m` / `offset_label`,
//!   `order_tree_columns` / `order_tree_layout`, `event_triggers_order`.
//! * Zones: `ZoneCoalition`, `ZoneMix`, `zone_defaults`, `visual_range_m`,
//!   `near_visual_range`, `zone_mix_for_seats`, AIR/GROUND/TRAIN zone
//!   constants.
//! * Placement / formations: `PlaceLayout`, `place_offset`,
//!   `finger_four_offset`, `PLACEMENT_SPACING`, `AIR_FORMATIONS` /
//!   `GROUND_FORMATIONS`, `formation_label` / `formation_density`.
//! * Waypoint / attack helpers: `waypoint_area_m`,
//!   `path_waypoint_display_m`, `waypoint_display_altitude`,
//!   `waypoint_display_priority`,
//!   `DEFAULT_TIME_ON_TARGET_S`, `DEFAULT_TIMER_S`, `apply_suggested_attack_area`,
//!   `priority_label`, `order_chip_detail`, `AttackAreaTarget`,
//!   `refresh_attack_areas_for_seat`, `attack_area_range_limit`,
//!   `DEFAULT_ATTACK_AREA_M`.
//! * Catalog: `bundled_catalog`, `builtin_plane_catalog`, `load_catalog`,
//!   `load_catalog_as_user_added`, `merge_catalog`,
//!   `catalog_carriage_scripts`, `carriage_label`.
//! * Load for edit: `load_template` / `TemplateLoad` /
//!   `looks_like_generated_template`.
//!
//! ## Used by
//! * ui.rs (Template mode) — the whole builder (catalog, seats, order
//!   tree, zones, waypoints). Load group → `load_template`; Generate →
//!   `serialize_group`.
//! * bombers.rs (Exclusive mode) — `inspect_plan` / cleanup validation
//!   reads the generated `MISSION END` cleanup graph.

use std::collections::{HashMap, HashSet};

use crate::aircraft::{
    AIRCRAFT_TYPES, AircraftType, callsign_for, encode_tcode, encode_tcode_color, flight_color,
    flight_number, plane_display_name,
};
use crate::ast::Il2Entity;
use crate::duplicate::duplicate_template;
use crate::parser::parse_il2_document;
use crate::payloads;
use crate::weapon_range;

const ORIGIN_X: f64 = 40_000.0;
const ORIGIN_Z: f64 = 40_000.0;
const MCU_GAP: f64 = 150.0;
const BRANCH_GAP: f64 = 300.0;
const BAKED_ORDER_DELAY: f64 = 0.5;
const BRING_UP_DELAY: f64 = 0.5;
const AFTER_BRING_UP_DELAY: f64 = 0.5;
const MISSION_END_TIME: f64 = 0.1;
/// Counter beside flight cleanup. Each All destroyed event ticks it once.
pub const ALL_DESTROYED: &str = "ALL DESTROYED";
/// One-shot gate in front of a Goto that several abort events share.
const GO_HOME_ONCE_PREFIX: &str = "Go Home Once ";
const MISSION_END_ORDERS_TIME: f64 = 0.05;
const RTB_DELAY: f64 = 0.5;
const DELAYED_END_TIME: f64 = 2.0;
const RTB_DEACTIVATE_DELAY: f64 = 60.0;
const DELETE_WAIT: f64 = 0.5;
pub const DEFAULT_TIME_ON_TARGET_S: f32 = 180.0;
/// Configurable pause (`MCU_Timer`) between sequential orders.
pub const DEFAULT_TIMER_S: f32 = 5.0;
/// World spacing between seats in a placement group. Not a UI control.
pub const PLACEMENT_SPACING: f32 = 150.0;
/// Default path spacing along +X (north) when a Goto WP has no offset.
pub const WAYPOINT_SPACING_M: f32 = 4_000.0;
/// Veteran AttackArea time. Plain 7 min, Low 5, Normal 4, Veteran 2, Ace 1.
pub const STRIKE_ATTACK_S: f32 = 120.0;
/// Time on Target for every strike skill. Long enough for another pass.
pub const STRIKE_TOT_S: f32 = 480.0;

/// AttackArea duration for a strike lead, from `AILevel` 0–4.
pub fn strike_window_s(skill: i32) -> f32 {
    match skill.clamp(0, 4) {
        0 => 420.0,
        1 => 300.0,
        2 => 240.0,
        3 => STRIKE_ATTACK_S,
        _ => 60.0,
    }
}

fn skill_label(skill: i32) -> &'static str {
    match skill.clamp(0, 4) {
        0 => "Plain",
        1 => "Low",
        2 => "Normal",
        3 => "Veteran",
        _ => "Ace",
    }
}
/// Initial point, metres from the target. Long enough for the attack run to line up.
pub const STRIKE_IP_M: f32 = 8_000.0;
/// How far the IP sits off the inbound radial, in degrees. Yields a turn past 30°.
pub const STRIKE_IP_OFFSET_DEG: f32 = 35.0;
/// Start / home standoff when the AO edge is not known, in metres.
pub const STRIKE_START_M: f32 = 20_000.0;
/// Heavy bomber (B-29) strike height for the whole flight.
pub const HEAVY_STRIKE_ALTITUDE_M: f32 = 8_000.0;
/// Heavy bomber IP: never closer to the target than this.
pub const HEAVY_STRIKE_IP_M: f32 = 10_000.0;
/// MCU_Waypoint Area of the heavy IP (the developers' route hops use 1000).
pub const HEAVY_IP_AREA_M: f32 = 1_000.0;
/// Bomb-run waypoint over the target. Its Area completes it 10 km out,
/// which starts the AttackArea on a straight run (as in the developers' raid).
pub const HEAVY_BOMB_RUN_AREA_M: f32 = 10_000.0;
/// Heavy strike home (WP 2) Area. A 16-ship combat box turns too wide to
/// pass within the 300 m default, so its lead circled WP 2 until FAILSAFE
/// WP2. 5 km (the developers' IL-10 raid home hop) still left the last box
/// circling in a test, so twice that.
pub const HEAVY_HOME_AREA_M: f32 = 10_000.0;
/// Heavy AttackArea radius and time, medium priority (developers' raid).
pub const HEAVY_ATTACK_AREA_M: f32 = 1_000.0;
pub const HEAVY_ATTACK_S: f32 = 600.0;
/// Time on Target after the first bombs fall, before the turn for home.
pub const HEAVY_BOMBS_AWAY_DELAY_S: f32 = 3.0;
/// After Time on Target: Force Complete ends the 10 min AttackArea, then this
/// pause before the box re-forms and is sent home. A Goto alone while the
/// AttackArea still runs left the bombers circling the target, and a Goto in
/// the same pulse as Force Complete is cancelled by it.
pub const HEAVY_BREAK_S: f32 = 3.0;
/// Bombs Away Complex Trigger radius around the target. The trigger sees
/// the aircraft where it releases, and a bomber at 8 km releases a few
/// kilometres short of the aim point, so this is wider than the attack area.
pub const BOMBS_AWAY_RADIUS_M: f64 = 5_000.0;
/// Bombs Away fails safe this long after the AttackArea time runs out.
pub const BOMBS_AWAY_FAILSAFE_SLACK_S: f32 = 60.0;
/// Abort counting: per-aircraft stagger (the developers use 25 ms; the file
/// keeps two decimals) so losses in the same moment all count.
const ABORT_STAGGER_S: f64 = 0.05;
/// Abort: the emergency drop runs first, then the flight is sent home.
pub const ABORT_RTB_DELAY_S: f32 = 3.0;

/// Light strike (everything but a B-29): the recipe of the F-51D, Yak-9P and
/// IL-10 packages. MCU_Waypoint Area of the IP and of home.
pub const LIGHT_WP_AREA_M: f32 = 1_000.0;
/// The waypoint on the target. Arriving inside this Area starts the attack
/// and the Time on Target together.
pub const LIGHT_RUN_AREA_M: f32 = 5_000.0;
/// The AttackArea runs until Force Complete, at medium priority.
pub const LIGHT_ATTACK_S: f32 = 59_940.0;
/// Longest time over the target with bombs or rockets. A guns-only flight
/// stays [`STRIKE_TOT_S`].
pub const LIGHT_TOT_S: f32 = 600.0;
/// Pause after Force Complete, before the flight re-forms (the developers'
/// IL-10 raid).
pub const LIGHT_BREAK_S: f32 = 6.0;

/// The B-29 (flyable or AI `simpleb29`). Heavy strikes fly the bomb run,
/// height, formation and IP standoff of the developers' B-29 raid.
pub fn is_heavy_bomber(script: &str) -> bool {
    matches!(
        crate::model_spec::script_id(script).as_str(),
        "b29" | "simpleb29"
    )
}
pub const DEFAULT_ATTACK_AREA_M: f32 = 3000.0;
/// MCU_Waypoint Area for aircraft path hops.
pub const PLANE_WAYPOINT_AREA_M: &str = "300";
/// MCU_Waypoint Area for ground / ship / train path hops.
pub const GROUND_WAYPOINT_AREA_M: &str = "100";

/// Airborne Zone IN / visual-range combat bubble (metres).
pub const AIR_ZONE_IN_M: f32 = 16_000.0;
pub const AIR_ZONE_OUT_M: f32 = 35_000.0;
/// Ground (vehicle / ship / fixed) Zone IN / visual-range combat bubble.
pub const GROUND_ZONE_IN_M: f32 = 10_000.0;
pub const GROUND_ZONE_OUT_M: f32 = 19_000.0;
/// Train-only (or primarily train) Zone IN / visual-range combat bubble.
pub const TRAIN_ZONE_IN_M: f32 = 19_000.0;
pub const TRAIN_ZONE_OUT_M: f32 = 30_000.0;
/// Slider / schematic slack for the visual-range flag.
pub const VISUAL_RANGE_SLACK_M: f32 = 800.0;

/// Which Zone IN / Out pair the current seat mix should use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneMix {
    Air,
    Ground,
    Train,
}

/// Default Zone IN and Zone Out for a mix. Empty seats keep the last pair.
pub fn zone_defaults(mix: ZoneMix) -> (f32, f32) {
    match mix {
        ZoneMix::Air => (AIR_ZONE_IN_M, AIR_ZONE_OUT_M),
        ZoneMix::Ground => (GROUND_ZONE_IN_M, GROUND_ZONE_OUT_M),
        ZoneMix::Train => (TRAIN_ZONE_IN_M, TRAIN_ZONE_OUT_M),
    }
}

/// Recommended visual-range radius for the mix (same as that mix’s Zone IN).
pub fn visual_range_m(mix: ZoneMix) -> f32 {
    zone_defaults(mix).0
}

pub fn near_visual_range(value: f32, visual: f32) -> bool {
    (value - visual).abs() <= VISUAL_RANGE_SLACK_M
}

/// Air wins if any plane is present. Otherwise trains win when they are at
/// least half the seats. Empty mix is `None` so user edits stay put.
pub fn zone_mix_for_seats(seats: &[TemplateSeat]) -> Option<ZoneMix> {
    if seats.is_empty() {
        return None;
    }
    if seats.iter().any(|s| s.unit.is_air()) {
        return Some(ZoneMix::Air);
    }
    let trains = seats.iter().filter(|s| s.unit.is_train()).count();
    if trains > 0 && trains * 2 >= seats.len() {
        Some(ZoneMix::Train)
    } else {
        Some(ZoneMix::Ground)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitKind {
    Plane,
    Vehicle,
    Infantry,
    Train,
    Ship,
    Fixed,
    UserAdded,
}

impl UnitKind {
    pub const ALL: [UnitKind; 7] = [
        UnitKind::Plane,
        UnitKind::Vehicle,
        UnitKind::Infantry,
        UnitKind::Train,
        UnitKind::Ship,
        UnitKind::Fixed,
        UnitKind::UserAdded,
    ];

    pub fn label(self) -> &'static str {
        match self {
            UnitKind::Plane => "Planes",
            UnitKind::Vehicle => "Vehicles",
            UnitKind::Infantry => "Infantry",
            UnitKind::Train => "Trains",
            UnitKind::Ship => "Ships",
            UnitKind::Fixed => "Fixed Units",
            UnitKind::UserAdded => "User Added",
        }
    }

    fn object_type(self) -> &'static str {
        match self {
            UnitKind::Plane => "Plane",
            UnitKind::Vehicle | UnitKind::Infantry | UnitKind::Fixed | UnitKind::UserAdded => {
                "Vehicle"
            }
            UnitKind::Train => "Train",
            UnitKind::Ship => "Ship",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderKind {
    Attack,
    AttackArea,
    Behaviour,
    Cover,
    Effect,
    Flare,
    ForceComplete,
    Formation,
    GotoWaypoint,
    TimeOnTarget,
    Timer,
    MissionComplete,
    Land,
    TakeOff,
    RtbOnZoneOut,
    OnSpawned,
    OnTargetAttacked,
    OnAreaAttacked,
    OnTookOff,
    OnLanded,
}

const AIR_ORDERS: &[OrderKind] = &[
    OrderKind::Attack,
    OrderKind::AttackArea,
    OrderKind::Behaviour,
    OrderKind::Cover,
    OrderKind::Effect,
    OrderKind::Flare,
    OrderKind::ForceComplete,
    OrderKind::Formation,
    OrderKind::GotoWaypoint,
    OrderKind::TimeOnTarget,
    OrderKind::Timer,
    OrderKind::MissionComplete,
    OrderKind::Land,
    OrderKind::TakeOff,
    OrderKind::OnSpawned,
    OrderKind::OnTargetAttacked,
    OrderKind::OnAreaAttacked,
    OrderKind::OnTookOff,
    OrderKind::OnLanded,
];

const GROUND_ORDERS: &[OrderKind] = &[
    OrderKind::Attack,
    OrderKind::AttackArea,
    OrderKind::Behaviour,
    OrderKind::Effect,
    OrderKind::Flare,
    OrderKind::ForceComplete,
    OrderKind::Formation,
    OrderKind::GotoWaypoint,
    OrderKind::TimeOnTarget,
    OrderKind::Timer,
    OrderKind::MissionComplete,
    OrderKind::OnSpawned,
    OrderKind::OnTargetAttacked,
    OrderKind::OnAreaAttacked,
];

impl OrderKind {
    pub fn label(self) -> &'static str {
        match self {
            OrderKind::Attack => "Attack",
            OrderKind::AttackArea => "AttackArea",
            OrderKind::Behaviour => "Behavior",
            OrderKind::Cover => "Cover",
            OrderKind::Effect => "Effect",
            OrderKind::Flare => "Flare",
            OrderKind::ForceComplete => "Force Complete",
            OrderKind::Formation => "Formation",
            OrderKind::GotoWaypoint => "Goto WP",
            OrderKind::TimeOnTarget => "Time on Target",
            OrderKind::Timer => "Timer",
            OrderKind::MissionComplete => "Mission Complete",
            OrderKind::Land => "Land",
            OrderKind::TakeOff => "Take Off",
            OrderKind::RtbOnZoneOut => "RTB on Zone Out",
            OrderKind::OnSpawned => "OnSpawned",
            OrderKind::OnTargetAttacked => "OnTargetAttacked",
            OrderKind::OnAreaAttacked => "OnAreaAttacked",
            OrderKind::OnTookOff => "OnTookOff",
            OrderKind::OnLanded => "OnLanded",
        }
    }

    fn from_label(label: &str) -> Option<Self> {
        [
            Self::Attack,
            Self::AttackArea,
            Self::Behaviour,
            Self::Cover,
            Self::Effect,
            Self::Flare,
            Self::ForceComplete,
            Self::Formation,
            Self::GotoWaypoint,
            Self::TimeOnTarget,
            Self::Timer,
            Self::MissionComplete,
            Self::Land,
            Self::TakeOff,
            Self::RtbOnZoneOut,
            Self::OnSpawned,
            Self::OnTargetAttacked,
            Self::OnAreaAttacked,
            Self::OnTookOff,
            Self::OnLanded,
        ]
        .into_iter()
        .find(|k| k.label().eq_ignore_ascii_case(label))
    }

    fn from_block_type(block: &str) -> Option<Self> {
        match block {
            "MCU_CMD_AttackTarget" => Some(Self::Attack),
            "MCU_CMD_AttackArea" => Some(Self::AttackArea),
            "MCU_CMD_Behaviour" => Some(Self::Behaviour),
            "MCU_CMD_Cover" => Some(Self::Cover),
            "MCU_CMD_Effect" => Some(Self::Effect),
            "MCU_CMD_Flare" => Some(Self::Flare),
            "MCU_CMD_ForceComplete" => Some(Self::ForceComplete),
            "MCU_CMD_Formation" => Some(Self::Formation),
            "MCU_CMD_Land" => Some(Self::Land),
            "MCU_CMD_TakeOff" => Some(Self::TakeOff),
            _ => None,
        }
    }

    pub fn is_report(self) -> bool {
        matches!(
            self,
            OrderKind::OnSpawned
                | OrderKind::OnTargetAttacked
                | OrderKind::OnAreaAttacked
                | OrderKind::OnTookOff
                | OrderKind::OnLanded
        )
    }

    /// Timers / RTB that are not command MCUs: Time on Target, Timer, Mission
    /// Complete, RTB on Zone Out.
    pub fn is_special(self) -> bool {
        matches!(
            self,
            OrderKind::TimeOnTarget
                | OrderKind::Timer
                | OrderKind::MissionComplete
                | OrderKind::RtbOnZoneOut
        )
    }

    pub fn has_priority(self) -> bool {
        matches!(
            self,
            OrderKind::Attack
                | OrderKind::AttackArea
                | OrderKind::Cover
                | OrderKind::ForceComplete
                | OrderKind::Land
                | OrderKind::GotoWaypoint
        )
    }

    pub fn is_command(self) -> bool {
        !self.is_report() && !self.is_special()
    }

    pub fn commands(kind: UnitKind) -> impl Iterator<Item = OrderKind> {
        Self::available(kind)
            .iter()
            .copied()
            .filter(|k| k.is_command())
    }

    pub fn reports(kind: UnitKind) -> impl Iterator<Item = OrderKind> {
        Self::available(kind)
            .iter()
            .copied()
            .filter(|k| k.is_report())
    }

    pub fn specials(kind: UnitKind) -> impl Iterator<Item = OrderKind> {
        Self::available(kind)
            .iter()
            .copied()
            .filter(|k| k.is_special())
    }

    /// OnReport Type. CmdId is the spawner or the matching command MCU.
    pub fn report_type(self) -> Option<i32> {
        match self {
            OrderKind::OnSpawned => Some(0),
            OrderKind::OnTargetAttacked => Some(1),
            OrderKind::OnAreaAttacked => Some(2),
            OrderKind::OnTookOff => Some(3),
            OrderKind::OnLanded => Some(4),
            _ => None,
        }
    }

    /// Command this report waits on. OnSpawned uses the spawner, not a command.
    pub fn report_follows(self) -> Option<OrderKind> {
        match self {
            OrderKind::OnTargetAttacked => Some(OrderKind::Attack),
            OrderKind::OnAreaAttacked => Some(OrderKind::AttackArea),
            OrderKind::OnTookOff => Some(OrderKind::TakeOff),
            OrderKind::OnLanded => Some(OrderKind::Land),
            _ => None,
        }
    }

    /// Orders the editor actually accepts for this unit kind. Land, cover,
    /// takeoff, OnTookOff, and OnLanded are aircraft-only.
    pub fn available(kind: UnitKind) -> &'static [OrderKind] {
        match kind {
            UnitKind::Plane => AIR_ORDERS,
            _ => GROUND_ORDERS,
        }
    }

    /// Commands that can follow a report in the chain.
    pub fn following(kind: UnitKind) -> impl Iterator<Item = OrderKind> {
        Self::available(kind)
            .iter()
            .copied()
            .filter(|k| !k.is_report() && *k != OrderKind::RtbOnZoneOut)
    }

    pub fn has_command_mcu(self) -> bool {
        self.block_type().is_some()
    }

    /// Attack / Time on Target start together from the waypoint, not in series.
    pub fn is_wp_parallel(self) -> bool {
        matches!(
            self,
            OrderKind::Attack | OrderKind::AttackArea | OrderKind::TimeOnTarget
        )
    }

    fn block_type(self) -> Option<&'static str> {
        match self {
            OrderKind::Attack => Some("MCU_CMD_AttackTarget"),
            OrderKind::AttackArea => Some("MCU_CMD_AttackArea"),
            OrderKind::Behaviour => Some("MCU_CMD_Behaviour"),
            OrderKind::Cover => Some("MCU_CMD_Cover"),
            OrderKind::Effect => Some("MCU_CMD_Effect"),
            OrderKind::Flare => Some("MCU_CMD_Flare"),
            OrderKind::ForceComplete => Some("MCU_CMD_ForceComplete"),
            OrderKind::Formation => Some("MCU_CMD_Formation"),
            OrderKind::GotoWaypoint
            | OrderKind::TimeOnTarget
            | OrderKind::Timer
            | OrderKind::MissionComplete
            | OrderKind::RtbOnZoneOut => None,
            OrderKind::Land => Some("MCU_CMD_Land"),
            OrderKind::TakeOff => Some("MCU_CMD_TakeOff"),
            OrderKind::OnSpawned
            | OrderKind::OnTargetAttacked
            | OrderKind::OnAreaAttacked
            | OrderKind::OnTookOff
            | OrderKind::OnLanded => None,
        }
    }
}

/// Entity OnEvent Type IDs. Trailer IDs sit between BingoCargo (79) and
/// radar (85, confirmed on K49 radar vehicles).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityEvent {
    OnPilotKilled,
    OnPilotWounded,
    OnPlaneCrashed,
    OnPlaneCriticalDamage,
    OnPlaneDestroyed,
    OnPlaneLanded,
    OnPlaneTookOff,
    OnPlaneBingoFuel,
    OnPlaneBingoMainMG,
    OnPlaneBingoBombs,
    OnPlaneBingoTurrets,
    OnPlaneGunnersKilled,
    OnDamaged,
    OnKilled,
    OnMovedTo,
    OnPlaneBingoCargo,
    OnSpottingStarted,
    OnTrailerKilled,
    OnTrailerDamaged,
    OnTrailerAttached,
    OnTrailerDetached,
    OnRadarRequestAirSupport,
}

const AIR_EVENTS: &[EntityEvent] = &[
    EntityEvent::OnPilotKilled,
    EntityEvent::OnPilotWounded,
    EntityEvent::OnPlaneCrashed,
    EntityEvent::OnPlaneCriticalDamage,
    EntityEvent::OnPlaneDestroyed,
    EntityEvent::OnPlaneLanded,
    EntityEvent::OnPlaneTookOff,
    EntityEvent::OnPlaneBingoFuel,
    EntityEvent::OnPlaneBingoMainMG,
    EntityEvent::OnPlaneBingoBombs,
    EntityEvent::OnPlaneBingoTurrets,
    EntityEvent::OnPlaneGunnersKilled,
    EntityEvent::OnDamaged,
    EntityEvent::OnKilled,
    EntityEvent::OnMovedTo,
    EntityEvent::OnPlaneBingoCargo,
];

const GROUND_EVENTS: &[EntityEvent] = &[
    EntityEvent::OnDamaged,
    EntityEvent::OnKilled,
    EntityEvent::OnMovedTo,
    EntityEvent::OnSpottingStarted,
    EntityEvent::OnTrailerKilled,
    EntityEvent::OnTrailerDamaged,
    EntityEvent::OnTrailerAttached,
    EntityEvent::OnTrailerDetached,
    EntityEvent::OnRadarRequestAirSupport,
];

impl EntityEvent {
    pub fn label(self) -> &'static str {
        match self {
            EntityEvent::OnPilotKilled => "OnPilotKilled",
            EntityEvent::OnPilotWounded => "OnPilotWounded",
            EntityEvent::OnPlaneCrashed => "OnPlaneCrashed",
            EntityEvent::OnPlaneCriticalDamage => "OnPlaneCriticalDamage",
            EntityEvent::OnPlaneDestroyed => "OnPlaneDestroyed",
            EntityEvent::OnPlaneLanded => "OnPlaneLanded",
            EntityEvent::OnPlaneTookOff => "OnPlaneTookOff",
            EntityEvent::OnPlaneBingoFuel => "OnBingoFuel",
            EntityEvent::OnPlaneBingoMainMG => "OnBingoMainMG",
            EntityEvent::OnPlaneBingoBombs => "OnBingoBombs",
            EntityEvent::OnPlaneBingoTurrets => "OnBingoTurrets",
            EntityEvent::OnPlaneGunnersKilled => "OnPlaneGunnersKilled",
            EntityEvent::OnDamaged => "OnDamaged",
            EntityEvent::OnKilled => "OnKilled",
            EntityEvent::OnMovedTo => "OnMovedTo",
            EntityEvent::OnPlaneBingoCargo => "OnBingoCargo",
            EntityEvent::OnSpottingStarted => "OnSpottingStarted",
            EntityEvent::OnTrailerKilled => "OnTrailerKilled",
            EntityEvent::OnTrailerDamaged => "OnTrailerDamaged",
            EntityEvent::OnTrailerAttached => "OnTrailerAttached",
            EntityEvent::OnTrailerDetached => "OnTrailerDetached",
            EntityEvent::OnRadarRequestAirSupport => "OnRadarRequestAirSupport",
        }
    }

    pub fn type_id(self) -> i32 {
        match self {
            EntityEvent::OnPilotKilled => 0,
            EntityEvent::OnPilotWounded => 1,
            EntityEvent::OnPlaneCrashed => 2,
            EntityEvent::OnPlaneCriticalDamage => 3,
            EntityEvent::OnPlaneDestroyed => 4,
            EntityEvent::OnPlaneLanded => 5,
            EntityEvent::OnPlaneTookOff => 6,
            EntityEvent::OnPlaneBingoFuel => 7,
            EntityEvent::OnPlaneBingoMainMG => 8,
            EntityEvent::OnPlaneBingoBombs => 9,
            EntityEvent::OnPlaneBingoTurrets => 10,
            EntityEvent::OnPlaneGunnersKilled => 11,
            EntityEvent::OnDamaged => 12,
            EntityEvent::OnKilled => 13,
            EntityEvent::OnMovedTo => 15,
            EntityEvent::OnPlaneBingoCargo => 79,
            EntityEvent::OnSpottingStarted => 74,
            EntityEvent::OnTrailerAttached => 80,
            EntityEvent::OnTrailerDetached => 81,
            EntityEvent::OnTrailerDamaged => 82,
            EntityEvent::OnTrailerKilled => 83,
            EntityEvent::OnRadarRequestAirSupport => 85,
        }
    }

    fn from_type_id(id: i32) -> Option<Self> {
        AIR_EVENTS
            .iter()
            .chain(GROUND_EVENTS)
            .copied()
            .find(|e| e.type_id() == id)
    }

    pub fn available(kind: UnitKind) -> &'static [EntityEvent] {
        match kind {
            UnitKind::Plane => AIR_EVENTS,
            _ => GROUND_EVENTS,
        }
    }

    /// Korea raises `OnKilled` (13) when an aircraft dies. `OnPlaneDestroyed`
    /// (4) stays in the event list, but the game does not fire it.
    pub fn default_for(_kind: UnitKind) -> Self {
        EntityEvent::OnKilled
    }
}

/// Bring units in by enabling parked entities, or by spawning them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BringUp {
    Activate,
    Spawn,
}

impl BringUp {
    pub fn label(self) -> &'static str {
        match self {
            BringUp::Activate => "Activate Units",
            BringUp::Spawn => "Spawn Units",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FormationPreset {
    pub id: i32,
    pub label: &'static str,
    pub density: i32,
}

const fn form(id: i32, label: &'static str) -> FormationPreset {
    FormationPreset {
        id,
        label,
        density: 0,
    }
}

/// Korea editor `FormationDensity`. This file has called 0 Dense since the
/// Korea dropdown was recorded. The editor's three steps are that order —
/// Dense, Safe, Loose — so 0, 1, and 2. Safe and Loose are not named on a
/// saved command; 1 and 2 are the other integers editor groups already
/// store (a two-way road column is 1).
pub const FORMATION_DENSE: i32 = 0;
pub const FORMATION_SAFE: i32 = 1;
pub const FORMATION_LOOSE: i32 = 2;

/// Korea Formation Advanced aircraft list, 1-based. The dropdown starts at
/// V-Form. `FormationType` 0 crashes this editor; a solo export of a real
/// formation is 1. `TemplateExamples/FormationTypes.Group` is the Great
/// Battles set (Pairs 19, Wedge 20, …) and is not this list.
///
/// Plane Column - Pairs is 4, the same integer as a vehicle's on-road
/// one-way column. The lists are selected by unit kind. A plane formation
/// is never rewritten onto the vehicle command.
pub const AIR_V_FORM: i32 = 1;
pub const AIR_COLUMN_PAIRS: i32 = 4;
pub const AIR_FLIGHTS_WEDGE: i32 = 5;
pub const AIR_HEAVY_WEDGE: i32 = 8;
/// Heavy - Combat box. The developers' B-29 raid writes 26, and that is the
/// id the game flies as a combat box. Files that stored the old dropdown
/// index 11 load as 26.
pub const AIR_COMBAT_BOX: i32 = 26;
/// Pairs: the Great Battles id 19, which the developers' IL-10 raid writes
/// (`TemplateExamples/FormationTypes.Group` lists it as Command Formation -
/// Pairs). It was "Reserved - 15" on this list.
pub const AIR_PAIRS: i32 = 19;

pub const AIR_FORMATIONS: &[FormationPreset] = &[
    form(AIR_V_FORM, "V-Form"),
    form(2, "Left Edge Form"),
    form(3, "Right Edge Form"),
    form(AIR_COLUMN_PAIRS, "Column - Pairs"),
    form(AIR_FLIGHTS_WEDGE, "Column - Flights wedge"),
    form(6, "Column - Flights right"),
    form(7, "Column - Flights left"),
    form(AIR_HEAVY_WEDGE, "Heavy - Wedge"),
    form(9, "Heavy - Echelon right"),
    form(10, "Heavy - Echelon left"),
    form(AIR_COMBAT_BOX, "Heavy - Combat box"),
    form(12, "Heavy - User formation"),
    form(13, "Reserved - 9"),
    form(14, "Reserved - 10"),
    form(15, "Reserved - 11"),
    form(16, "Reserved - 12"),
    form(17, "Reserved - 13"),
    form(18, "Reserved - 14"),
    form(AIR_PAIRS, "Pairs"),
];

/// Vehicle formation commands. On-road columns use the ids the editor writes
/// (4 and 18). The rest follow the Korea combo after the aircraft block.
pub const GROUND_FORMATIONS: &[FormationPreset] = &[
    // Editor-saved values, not the aircraft dropdown. `VehicleFormationTypes.Group`
    // and `DPRK Truck Run.Group` write one-way as 4; the two-way column
    // writes 18 with FormationDensity 1 (Safe). Aircraft Column - Pairs is
    // also 4, and aircraft Reserved - 14 is also 18. Those stay on the
    // plane list. 19 and 20 were the old vehicle combo stand-ins, so a
    // convoy still holding them is rewritten to 4 and 18.
    form(4, "On Road Column one-way"),
    FormationPreset {
        id: 18,
        label: "On Road Column two-way",
        density: 1,
    },
    form(21, "Off Road Column"),
    form(22, "Off Road User Formation"),
    form(23, "Forward"),
    form(24, "Backward"),
    form(25, "Stop"),
    form(26, "Panic Stop"),
    form(27, "Continue Moving"),
    form(28, "Set Direction and Stop"),
    form(29, "Reset Off Road User Formation"),
    form(30, "User Formation Line Left"),
    form(31, "User Formation Line Right"),
    form(32, "User Formation Line Center"),
    form(33, "User Formation Line Back"),
];

/// Korea flare dialog: Red, Green, White, in that order.
pub const FLARE_COLORS: &[(i32, &str)] = &[(0, "Red"), (1, "Green"), (2, "White")];

pub fn flare_label(color: i32) -> String {
    FLARE_COLORS
        .iter()
        .find(|(id, _)| *id == color)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| format!("Color {color}"))
}

pub fn formations_for(kind: UnitKind) -> &'static [FormationPreset] {
    match kind {
        UnitKind::Plane => AIR_FORMATIONS,
        _ => GROUND_FORMATIONS,
    }
}

pub fn formation_label(id: i32, kind: UnitKind) -> String {
    formations_for(kind)
        .iter()
        .find(|f| f.id == id)
        .map(|f| f.label.to_string())
        .unwrap_or_else(|| format!("Type {id}"))
}

pub fn formation_density(id: i32, kind: UnitKind) -> i32 {
    formations_for(kind)
        .iter()
        .find(|f| f.id == id)
        .map(|f| f.density)
        .unwrap_or(0)
}

/// `19` and `20` were the combo-row stand-ins for the two on-road columns.
/// The editor stores those columns as 4 and 18. A ground formation still
/// holding 19 or 20 is rewritten on export so the column stays on the road.
fn editor_ground_formation(id: i32) -> i32 {
    match id {
        19 => 4,
        20 => 18,
        other => other,
    }
}

/// Korea aircraft `FormationType` written to the file. Never returns 0.
///
/// 1–19 are the dropdown (V-Form is 1) and pass through, including 4
/// (Column - Pairs) and 18 (Reserved - 14). Those integers are also
/// vehicle on-road columns; this function is not used for vehicles.
/// A stored 0 is the 2026-09-28 combo index for V-Form. It crashes the
/// editor, so it is rewritten to [`AIR_V_FORM`].
///
/// 20–27 are the Great Battles ids from `FormationTypes.Group`. Wedge
/// (20) becomes Column - Flights wedge; Heavy Wedge (23) becomes
/// Heavy - Wedge. Great Battles Pairs is 19, which is Reserved - 15 on
/// this list, so 19 is left alone (now labelled Pairs, the id the
/// developers' IL-10 raid writes). Combat box is written as 26, the id the
/// developers' B-29 raid uses; the old dropdown index 11 becomes 26.
fn editor_air_formation(id: i32) -> i32 {
    match id {
        0 => AIR_V_FORM,
        11 | 26 => AIR_COMBAT_BOX,
        20 => AIR_FLIGHTS_WEDGE,
        21 => 6,
        22 => 7,
        23 => AIR_HEAVY_WEDGE,
        24 => 9,
        27 => 12,
        1..=19 => id,
        _ => AIR_V_FORM,
    }
}

/// Formation shape for this aircraft. Fighters (and fighter-bombers) use
/// Column - Pairs. Attack aircraft use Column - Flights wedge. Bombers
/// use Heavy - Wedge. Anything else keeps that heavy default.
pub fn air_formation_id(script: &str) -> i32 {
    if is_heavy_bomber(script) {
        return AIR_COMBAT_BOX;
    }
    match crate::model_spec::class_for(script) {
        crate::model_spec::ModelClass::Fighter | crate::model_spec::ModelClass::FighterBomber => {
            AIR_COLUMN_PAIRS
        }
        crate::model_spec::ModelClass::Attack => AIR_FLIGHTS_WEDGE,
        _ => AIR_HEAVY_WEDGE,
    }
}

/// Loose for a fighter flight, safe for attack aircraft and for the B-29
/// combat box (the developers' Black Thursday raid writes 1), dense for
/// other bombers (and for a transport or an unknown plane, which use the
/// heavy default). See [`FORMATION_DENSE`].
pub fn air_formation_density(script: &str) -> i32 {
    if is_heavy_bomber(script) {
        return FORMATION_SAFE;
    }
    match crate::model_spec::class_for(script) {
        crate::model_spec::ModelClass::Fighter | crate::model_spec::ModelClass::FighterBomber => {
            FORMATION_LOOSE
        }
        crate::model_spec::ModelClass::Attack => FORMATION_SAFE,
        _ => FORMATION_DENSE,
    }
}

#[derive(Clone, Debug)]
pub struct CatalogUnit {
    pub kind: UnitKind,
    pub name: String,
    pub script: String,
    display: String,
    object: Il2Entity,
    entity: Il2Entity,
}

impl CatalogUnit {
    pub fn label(&self) -> &str {
        &self.display
    }

    pub fn is_air(&self) -> bool {
        self.kind == UnitKind::Plane || self.object.block_type.eq_ignore_ascii_case("Plane")
    }

    pub fn is_train(&self) -> bool {
        self.kind == UnitKind::Train
    }

    /// Country written on the prototype (`Country = 501`, …). Defaults to USSR.
    pub fn country(&self) -> i32 {
        prop_i32(&self.object, "Country", 501)
    }

    /// Carriage scripts listed on this prototype (catalog order).
    pub fn prototype_carriages(&self) -> Vec<String> {
        train_carriages(&self.object)
    }

    /// Tender for this locomotive, if the prototype lists one.
    pub fn default_carriages(&self) -> Vec<String> {
        default_train_carriages(&self.object)
    }
}

/// Unique carriage scripts from every Train in `catalog`, first-seen order.
pub fn catalog_carriage_scripts(catalog: &[CatalogUnit]) -> Vec<String> {
    let mut out = Vec::new();
    for unit in catalog.iter().filter(|u| u.is_train()) {
        for script in unit.prototype_carriages() {
            if !out.iter().any(|s: &String| s.eq_ignore_ascii_case(&script)) {
                out.push(script);
            }
        }
    }
    out
}

/// Short label for a carriage script path.
pub fn carriage_label(script: &str) -> String {
    let id = script_type_id(script);
    match id {
        "type475-1-tender" => "Tender (type475-1)".into(),
        "usatc-s160-tender" => "Tender (USATC S160)".into(),
        "carbox" => "Box car".into(),
        "cargondola" => "Gondola".into(),
        "carmail" => "Mail car".into(),
        "carpassenger" => "Passenger car".into(),
        "carplatform" => "Flatcar".into(),
        "carplatformaa" => "AA flatcar".into(),
        "carplatformaa-61k" => "AA flatcar (61-K)".into(),
        "carplatformaa-boforsl60" => "AA flatcar (Bofors L60)".into(),
        "carplatformaa-dshk" => "AA flatcar (DShK)".into(),
        "carplatformaa-m1919" => "AA flatcar (M1919)".into(),
        "carplatformaa-m2" => "AA flatcar (M2)".into(),
        "carplatformaa-sg" => "AA flatcar (SG)".into(),
        "carplatformaa-zpuvz53" => "AA flatcar (ZPU / VZ-53)".into(),
        "cartank" => "Tank car".into(),
        other => other.replace('-', " "),
    }
}

fn train_carriages(object: &Il2Entity) -> Vec<String> {
    object
        .children
        .iter()
        .find(|c| c.block_type == "Carriages")
        .map(|c| {
            c.properties
                .iter()
                .filter(|(k, _)| k.is_empty())
                .map(|(_, v)| v.trim_matches('"').to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn default_train_carriages(object: &Il2Entity) -> Vec<String> {
    train_carriages(object)
        .into_iter()
        .filter(|s| script_type_id(s).to_ascii_lowercase().contains("tender"))
        .collect()
}

fn set_train_carriages(object: &mut Il2Entity, cars: &[String]) {
    let items: Vec<(String, String)> = cars
        .iter()
        .map(|s| {
            let body = s.trim_matches('"');
            (String::new(), format!("\"{body}\""))
        })
        .collect();
    if let Some(child) = object
        .children
        .iter_mut()
        .find(|c| c.block_type == "Carriages")
    {
        child.properties.retain(|(k, _)| !k.is_empty());
        child.properties.extend(items);
        return;
    }
    let mut child = Il2Entity::new("Carriages");
    child.properties = items;
    object.children.push(child);
}

/// Who Zone IN / Zone Out watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneCoalition {
    Eastern,
    Western,
    Both,
}

impl ZoneCoalition {
    pub const ALL: [ZoneCoalition; 3] = [
        ZoneCoalition::Eastern,
        ZoneCoalition::Western,
        ZoneCoalition::Both,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ZoneCoalition::Eastern => "DPRK [1]",
            ZoneCoalition::Western => "NATO [2]",
            ZoneCoalition::Both => "Both [1, 2]",
        }
    }

    fn plane_coalitions(self) -> &'static str {
        match self {
            ZoneCoalition::Eastern => "[1]",
            ZoneCoalition::Western => "[2]",
            ZoneCoalition::Both => "[1, 2]",
        }
    }
}

#[derive(Clone, Debug)]
pub struct OrderSpec {
    pub kind: OrderKind,
    pub delay_s: f32,
    pub attack_area: f32,
    pub attack_air: bool,
    pub attack_ground: bool,
    pub attack_g_targets: bool,
    pub time_s: f32,
    pub priority: i32,
    pub formation_type: i32,
    pub behaviour_filter: i32,
    pub flare_color: i32,
    pub effect_start: bool,
    pub cover_lead: Option<usize>,
    pub attack_seat: Option<usize>,
    pub attack_group: bool,
    pub waypoint: u32,
    /// Altitude for this Goto WP hop. 0 = use the template waypoint altitude.
    pub altitude: f32,
    /// Other seats that receive this same command MCU (Objects). Empty = this unit only.
    pub shared_with: Vec<usize>,
    /// Metres north (+X) of the group origin. With `wp_east_m`, this hop is not
    /// placed on the default north line.
    pub wp_north_m: Option<f32>,
    /// Metres east (+Z) of the group origin.
    pub wp_east_m: Option<f32>,
    /// On arrival, this waypoint targets that earlier WP MCU so the pattern repeats.
    pub loop_to: Option<u32>,
    /// Strike Time on Target. A proximity over the target starts it, not the IP.
    pub proximity_start: bool,
    /// Heavy strike Time on Target. A Bombs Away Complex Trigger over the
    /// target (the flight's country and bomber type dropping bombs) starts
    /// it. Any bomber's BingoBombs and FAILSAFE TARGET start it too.
    pub bombs_start: bool,
    /// MCU_Waypoint Area for this Goto hop. None = the template default.
    pub wp_area_m: Option<f32>,
    /// MCU_Waypoint Speed (km/h) for this Goto hop. None = the template's
    /// waypoint speed. A large formation's lead flies slower so wingmen
    /// that fell behind can close up.
    pub wp_speed_kmh: Option<f32>,
    /// Time on Target: leave early once every aircraft in the flight is out
    /// of bombs (OnPlaneBingoBombs) or killed, as the developers' IL-10 raid
    /// does. The timer stays the longest time over the target.
    pub bingo_exit: bool,
    /// Force Complete: `EmergencyOrdnanceDrop = 1` (drop what is left).
    pub emergency_drop: bool,
    /// With `bingo_exit`: leave when the flight is out of gun ammunition
    /// (OnPlaneBingoMainMG) instead of bombs, for a guns-only strike.
    pub bingo_guns: bool,
    /// With `bingo_exit`: how many aircraft must be out (or lost) to leave.
    /// 0 = the whole flight.
    pub bingo_count: u32,
    /// Time on Target started by a waypoint: bound both legs with FAILSAFE IP
    /// (until the attack starts) and FAILSAFE WP2, so a flight that misses a
    /// waypoint still goes home and the sortie still ends. A proximity or
    /// Bombs Away start always has them.
    pub leg_failsafes: bool,
    /// Bombs Away Complex Trigger radius around the target.
    pub bombs_radius_m: f32,
    /// FAILSAFE TARGET fires this long after the AttackArea time runs out.
    pub bombs_failsafe_s: f32,
}

impl Default for OrderSpec {
    fn default() -> Self {
        Self {
            kind: OrderKind::AttackArea,
            delay_s: BAKED_ORDER_DELAY as f32,
            attack_area: DEFAULT_ATTACK_AREA_M,
            attack_air: true,
            attack_ground: false,
            attack_g_targets: false,
            time_s: 600.0,
            priority: 1,
            formation_type: AIR_HEAVY_WEDGE,
            behaviour_filter: 8,
            flare_color: 0,
            effect_start: true,
            cover_lead: None,
            attack_seat: None,
            attack_group: true,
            waypoint: 1,
            altitude: 0.0,
            shared_with: Vec::new(),
            wp_north_m: None,
            wp_east_m: None,
            loop_to: None,
            proximity_start: false,
            bombs_start: false,
            wp_area_m: None,
            wp_speed_kmh: None,
            bingo_exit: false,
            emergency_drop: false,
            bingo_guns: false,
            bingo_count: 0,
            leg_failsafes: false,
            bombs_radius_m: BOMBS_AWAY_RADIUS_M as f32,
            bombs_failsafe_s: BOMBS_AWAY_FAILSAFE_SLACK_S,
        }
    }
}

impl OrderSpec {
    pub fn for_kind(kind: UnitKind) -> Self {
        let mut order = Self::default();
        match kind {
            UnitKind::Plane => {
                order.kind = OrderKind::Formation;
                order.formation_type = AIR_HEAVY_WEDGE;
            }
            _ => {
                order.kind = OrderKind::AttackArea;
                order.formation_type = 4;
                order.attack_air = false;
                order.attack_ground = true;
            }
        }
        order
    }

    /// Ground AttackArea radius follows the unit's known system range (capped at 3 km).
    pub fn for_unit(unit: &CatalogUnit) -> Self {
        let mut order = Self::for_kind(unit.kind);
        if unit.is_air() {
            order.formation_type = air_formation_id(&unit.script);
        }
        if order.kind == OrderKind::AttackArea {
            order.attack_area =
                weapon_range::attack_area_radius_m(&unit.script, DEFAULT_ATTACK_AREA_M);
        }
        order
    }

    pub fn attack_area_target(&self) -> AttackAreaTarget {
        if self.attack_g_targets {
            AttackAreaTarget::GroundTargets
        } else if self.attack_ground {
            AttackAreaTarget::Ground
        } else {
            AttackAreaTarget::Air
        }
    }

    pub fn set_attack_area_target(&mut self, target: AttackAreaTarget) {
        self.attack_air = target == AttackAreaTarget::Air;
        self.attack_ground = target == AttackAreaTarget::Ground;
        self.attack_g_targets = target == AttackAreaTarget::GroundTargets;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttackAreaTarget {
    Air,
    Ground,
    GroundTargets,
}

impl AttackAreaTarget {
    pub const ALL: [AttackAreaTarget; 3] = [
        AttackAreaTarget::Air,
        AttackAreaTarget::Ground,
        AttackAreaTarget::GroundTargets,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AttackAreaTarget::Air => "Attack Air Targets",
            AttackAreaTarget::Ground => "Attack Ground",
            AttackAreaTarget::GroundTargets => "Attack Ground Targets",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            AttackAreaTarget::Air => "Air",
            AttackAreaTarget::Ground => "Ground",
            AttackAreaTarget::GroundTargets => "Gnd tgt",
        }
    }
}

pub fn priority_label(priority: i32) -> &'static str {
    match priority {
        0 => "Low",
        2 => "High",
        _ => "Medium",
    }
}

/// Timer name for a Goto hop. The hop that closes a patrol is still "Goto WP N".
/// Arrival at that waypoint pulses a separate "Return to WP" timer.
pub fn goto_timer_name(order: &OrderSpec) -> String {
    format!("Goto WP {}", order.waypoint.max(1))
}

/// Second line for a colored order chip: enough to check the tree at a glance.
pub fn order_chip_detail(order: &OrderSpec, unit_kind: UnitKind) -> String {
    let pri = || priority_label(order.priority);
    let time = |s: f32| {
        if s >= 60.0 && (s % 60.0).abs() < 0.05 {
            format!("{}m", (s / 60.0).round() as i32)
        } else if (s.fract()).abs() < 0.05 {
            format!("{}s", s.round() as i32)
        } else {
            format!("{s:.1}s")
        }
    };
    let area = |m: f32| {
        if m >= 1000.0 {
            format!("{:.0}km", m / 1000.0)
        } else {
            format!("{:.0}m", m)
        }
    };
    match order.kind {
        OrderKind::Attack => {
            let tgt = order
                .attack_seat
                .map(|i| format!("S{}", i + 1))
                .unwrap_or_else(|| "no tgt".into());
            format!("{tgt} · {}", pri())
        }
        OrderKind::AttackArea => {
            format!(
                "{} · {} · {} · {}",
                order.attack_area_target().short(),
                area(order.attack_area),
                time(order.time_s),
                pri()
            )
        }
        OrderKind::Cover => {
            let tgt = order
                .cover_lead
                .map(|i| format!("S{}", i + 1))
                .unwrap_or_else(|| "no tgt".into());
            format!("{tgt} · {}", pri())
        }
        OrderKind::ForceComplete if order.emergency_drop => format!("drop ordnance · {}", pri()),
        OrderKind::ForceComplete | OrderKind::Land => pri().to_string(),
        OrderKind::GotoWaypoint => {
            let looped = if order.loop_to.is_some() {
                " · loop"
            } else {
                ""
            };
            let looped = match order.wp_area_m {
                Some(a) => format!(" · area {}{looped}", area(a)),
                None => looped.to_string(),
            };
            let looped = match order.wp_speed_kmh {
                Some(v) => format!(" · {v:.0} km/h{looped}"),
                None => looped,
            };
            if order.altitude > 0.0 {
                format!(
                    "WP {} · {:.0}m · {}{looped}",
                    order.waypoint.max(1),
                    order.altitude,
                    pri()
                )
            } else {
                format!("WP {} · {}{looped}", order.waypoint.max(1), pri())
            }
        }
        OrderKind::Formation => formation_label(order.formation_type, unit_kind),
        OrderKind::TimeOnTarget | OrderKind::Timer => time(order.time_s),
        OrderKind::Behaviour => format!("F{}", order.behaviour_filter),
        OrderKind::Flare => format!("C{}", order.flare_color),
        OrderKind::Effect => {
            if order.effect_start {
                "Start".into()
            } else {
                "Stop".into()
            }
        }
        OrderKind::TakeOff => String::new(),
        OrderKind::MissionComplete => "END".into(),
        OrderKind::RtbOnZoneOut => "Zone Out".into(),
        OrderKind::OnSpawned
        | OrderKind::OnTargetAttacked
        | OrderKind::OnAreaAttacked
        | OrderKind::OnTookOff
        | OrderKind::OnLanded => {
            if order.delay_s > 0.05 {
                time(order.delay_s)
            } else {
                String::new()
            }
        }
    }
}

/// Highest WP number referenced by a Goto WP order (0 if none).
pub fn used_waypoint_count(seats: &[TemplateSeat]) -> u32 {
    seats
        .iter()
        .flat_map(|s| s.orders.iter())
        .filter(|o| o.kind == OrderKind::GotoWaypoint)
        .map(|o| o.waypoint.max(1))
        .max()
        .unwrap_or(0)
}

pub fn next_waypoint_number(seats: &[TemplateSeat]) -> u32 {
    used_waypoint_count(seats) + 1
}

/// Insert a Goto WP order after `after`. The new hop is numbered one past the
/// current highest WP. Events pointing at later orders are shifted, the
/// wingmen's too. Returns the new order index after chain normalize.
pub fn insert_goto_waypoint_after(seats: &mut [TemplateSeat], seat: usize, after: usize) -> usize {
    let n = next_waypoint_number(seats);
    let mut spec = OrderSpec::default();
    spec.kind = OrderKind::GotoWaypoint;
    spec.waypoint = n;
    with_flight_events(seats, seat, |orders, events| {
        let idx = (after + 1).min(orders.len());
        orders.insert(idx, spec);
        for hook in events.iter_mut() {
            if let EventThen::Order(i) = &mut hook.then
                && *i >= idx
            {
                *i += 1;
            }
        }
        normalize_order_chain(orders, events, idx)
    })
}

/// Edit `seat`'s orders with its own events and its wingmen's in one list.
///
/// A wingman takes no orders: its events (`EventThen::Order(i)`) point into
/// its lead's order list. Inserting, removing or reordering the lead's orders
/// has to move those indexes too. Before 2026-12-15 only the lead's own
/// events moved, so adding a Formation at the top of a CAP left the three
/// F-86 wingmen's Go Home on Goto WP 4 instead of WP 5, and WP 3 lost its
/// link to Goto WP 4 (the patrol stopped after WP 3).
pub fn with_flight_events<R>(
    seats: &mut [TemplateSeat],
    seat: usize,
    edit: impl FnOnce(&mut Vec<OrderSpec>, &mut [EventHook]) -> R,
) -> R {
    let mut members = vec![seat];
    if seats.get(seat).is_some_and(|s| s.role == FlightRole::Lead) {
        for (i, other) in seats.iter().enumerate() {
            if i != seat && other.role == FlightRole::Follows(seat) {
                members.push(i);
            }
        }
    }
    let mut events = Vec::new();
    let mut counts = Vec::with_capacity(members.len());
    for &i in &members {
        counts.push(seats[i].events.len());
        events.append(&mut seats[i].events);
    }
    let mut orders = std::mem::take(&mut seats[seat].orders);
    let out = edit(&mut orders, &mut events);
    seats[seat].orders = orders;
    let mut rest = events.into_iter();
    for (&i, &n) in members.iter().zip(&counts) {
        seats[i].events = rest.by_ref().take(n).collect();
    }
    out
}

/// North (+X) and east (+Z) metres from the group origin for waypoint `wp_n`.
/// An explicit hop offset wins; otherwise the hop sits on the north line.
pub fn waypoint_offset_m(seats: &[TemplateSeat], wp_n: u32, spacing_m: f32) -> (f32, f32) {
    let n = wp_n.max(1);
    for seat in seats {
        for order in &seat.orders {
            if order.kind == OrderKind::GotoWaypoint
                && order.waypoint.max(1) == n
                && let (Some(north), Some(east)) = (order.wp_north_m, order.wp_east_m)
            {
                return (north, east);
            }
        }
    }
    (n as f32 * spacing_m, 0.0)
}

fn waypoint_world_xz(seats: &[TemplateSeat], wp_n: u32, spacing_m: f32) -> (f64, f64) {
    let (north, east) = waypoint_offset_m(seats, wp_n, spacing_m);
    (ORIGIN_X + f64::from(north), ORIGIN_Z + f64::from(east))
}

/// "4000 m north" / "2000 m west" / "4000 m north, 2000 m east".
pub fn offset_label(north: f32, east: f32) -> String {
    fn axis(v: f32, pos: &str, neg: &str) -> Option<String> {
        if v.abs() < 1.0 {
            None
        } else if v > 0.0 {
            Some(format!("{v:.0} m {pos}"))
        } else {
            Some(format!("{:.0} m {neg}", -v))
        }
    }
    match (axis(north, "north", "south"), axis(east, "east", "west")) {
        (Some(a), Some(b)) => format!("{a}, {b}"),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => "at the origin".into(),
    }
}

/// Segments of each lead's Goto chain, in formation-view metres (north, east).
/// The first hop leaves the origin. An event-owned Goto is a point, not the
/// next leg. A `loop_to` hop draws back to that waypoint.
pub fn mission_path_segments(
    seats: &[TemplateSeat],
    spacing_m: f32,
) -> Vec<((f32, f32), (f32, f32))> {
    let mut out = Vec::new();
    for (si, seat) in seats.iter().enumerate() {
        if !receives_orders(seats, si) {
            continue;
        }
        let mut prev: Option<(f32, f32)> = None;
        for (oi, order) in seat.orders.iter().enumerate() {
            if order.kind != OrderKind::GotoWaypoint {
                continue;
            }
            let here = waypoint_offset_m(seats, order.waypoint, spacing_m);
            if !event_triggers_order(&seat.events, oi) {
                if let Some(p) = prev {
                    out.push((p, here));
                } else {
                    out.push(((0.0, 0.0), here));
                }
                prev = Some(here);
            }
            if let Some(back) = order.loop_to {
                let there = waypoint_offset_m(seats, back, spacing_m);
                out.push((here, there));
            }
        }
    }
    out
}

/// Aircraft mission filled in by **+ Mission**.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissionPackage {
    Cap,
    Strike,
}

impl MissionPackage {
    pub fn label(self) -> &'static str {
        match self {
            MissionPackage::Cap => "CAP",
            MissionPackage::Strike => "Strike",
        }
    }
}

/// What `apply_mission_package` changed, for the status line.
#[derive(Debug)]
pub struct AppliedMission {
    pub label: &'static str,
    pub detail: String,
    /// Strike stays up when the other side never shows. The UI clears Zone Out.
    pub disable_zone_out: bool,
}

/// Metres north (+X) and east (+Z) of the target for a strike start and its IP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrikeGeometry {
    pub start_north: f32,
    pub start_east: f32,
    pub ip_north: f32,
    pub ip_east: f32,
}

/// DPRK starts due north of the target. NATO starts to the south-east.
/// The IP sits [`STRIKE_IP_M`] off that inbound radial by [`STRIKE_IP_OFFSET_DEG`].
pub fn strike_geometry(western: bool, start_m: f32) -> StrikeGeometry {
    strike_geometry_ip(western, start_m, STRIKE_IP_M)
}

/// [`strike_geometry`] with the IP `ip_m` from the target
/// ([`HEAVY_STRIKE_IP_M`] for a heavy strike).
pub fn strike_geometry_ip(western: bool, start_m: f32, ip_m: f32) -> StrikeGeometry {
    let ip_m = ip_m.max(STRIKE_IP_M);
    let start_m = start_m.max(ip_m + 2_000.0);
    let (start_north, start_east) = if western {
        let s = std::f32::consts::FRAC_1_SQRT_2;
        (-start_m * s, start_m * s)
    } else {
        (start_m, 0.0)
    };
    let inbound = start_east.atan2(start_north);
    let ip = inbound + STRIKE_IP_OFFSET_DEG.to_radians();
    StrikeGeometry {
        start_north,
        start_east,
        ip_north: ip_m * ip.cos(),
        ip_east: ip_m * ip.sin(),
    }
}

/// Closest the IP may sit to the target for this strike group:
/// [`HEAVY_STRIKE_IP_M`] when it flies a heavy bomber, else [`STRIKE_IP_M`].
pub fn strike_ip_min_m(group: &Il2Entity) -> f32 {
    let mut heavy = false;
    group.for_each(&mut |e| {
        if !heavy && e.block_type == "Plane" {
            heavy = e.property("Script").is_some_and(is_heavy_bomber);
        }
    });
    if heavy {
        HEAVY_STRIKE_IP_M
    } else {
        STRIKE_IP_M
    }
}

/// Push `ip` out along its bearing from the target until it is `min_m` away.
pub fn ip_clear_of_target(ip: (f64, f64), target: (f64, f64), min_m: f32) -> (f64, f64) {
    let min_m = f64::from(min_m);
    let (dx, dz) = (ip.0 - target.0, ip.1 - target.1);
    let dist = dx.hypot(dz);
    if dist >= min_m - 0.5 {
        return ip;
    }
    let (ux, uz) = if dist < 1.0 {
        (1.0, 0.0)
    } else {
        (dx / dist, dz / dist)
    };
    (target.0 + ux * min_m, target.1 + uz * min_m)
}

/// Degrees from north (+X) toward east (+Z), from `from` to `to`.
pub fn heading_toward(from_x: f64, from_z: f64, to_x: f64, to_z: f64) -> f64 {
    let north = to_x - from_x;
    let east = to_z - from_z;
    east.atan2(north).to_degrees().rem_euclid(360.0)
}

/// Rotate a north/east offset so a formation that was facing north faces `heading_deg`.
fn rotate_ne(north: f64, east: f64, heading_deg: f64) -> (f64, f64) {
    let r = heading_deg.to_radians();
    let (s, c) = (r.sin(), r.cos());
    (north * c - east * s, north * s + east * c)
}

/// IP 8 km from the target, 35° off the line from the target back to `start`.
#[cfg(test)]
pub fn strike_ip_toward(start_x: f64, start_z: f64, target_x: f64, target_z: f64) -> (f64, f64) {
    strike_ip_toward_m(start_x, start_z, target_x, target_z, STRIKE_IP_M)
}

/// [`strike_ip_toward`] with the IP `ip_m` from the target.
pub fn strike_ip_toward_m(
    start_x: f64,
    start_z: f64,
    target_x: f64,
    target_z: f64,
    ip_m: f32,
) -> (f64, f64) {
    let north = start_x - target_x;
    let east = start_z - target_z;
    let inbound = if north.hypot(east) < 1.0 {
        0.0
    } else {
        east.atan2(north)
    };
    let ip = inbound + f64::from(STRIKE_IP_OFFSET_DEG).to_radians();
    let ip_m = f64::from(ip_m.max(STRIKE_IP_M));
    (target_x + ip_m * ip.cos(), target_z + ip_m * ip.sin())
}

/// Where a click-placed strike sits. The click is the aircraft. The target lies
/// `standoff_m` along the package inbound (south of a DPRK flight, north-west
/// of a NATO flight). The IP stays 8 km off that inbound.
pub fn strike_pose_from_start(
    western: bool,
    start_x: f64,
    start_z: f64,
    standoff_m: f32,
) -> StrikePose {
    let standoff = standoff_m.max(STRIKE_IP_M + 2_000.0);
    let (dn, de) = if western {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        (f64::from(standoff) * s, -f64::from(standoff) * s)
    } else {
        (-f64::from(standoff), 0.0)
    };
    let target_x = start_x + dn;
    let target_z = start_z + de;
    let geo = strike_geometry(western, standoff);
    StrikePose {
        target_x,
        target_z,
        start_x,
        start_z,
        ip_x: target_x + f64::from(geo.ip_north),
        ip_z: target_z + f64::from(geo.ip_east),
    }
}

/// Target, aircraft start (also the last waypoint), and the initial point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrikePose {
    pub target_x: f64,
    pub target_z: f64,
    pub start_x: f64,
    pub start_z: f64,
    pub ip_x: f64,
    pub ip_z: f64,
}

impl StrikePose {
    pub fn heading_deg(self) -> f64 {
        heading_toward(self.start_x, self.start_z, self.ip_x, self.ip_z)
    }
}

/// Heading change at the IP, degrees, from start → IP → target (the origin).
pub fn strike_turn_deg(geo: StrikeGeometry) -> f32 {
    let in_n = geo.ip_north - geo.start_north;
    let in_e = geo.ip_east - geo.start_east;
    let out_n = -geo.ip_north;
    let out_e = -geo.ip_east;
    let dot = in_n * out_n + in_e * out_e;
    let mag = in_n.hypot(in_e) * out_n.hypot(out_e);
    if mag < 1.0 {
        return 0.0;
    }
    (dot / mag).clamp(-1.0, 1.0).acos().to_degrees()
}

/// Metres from a target to the AO edge along the strike inbound.
/// A miss, or a start inside 1 km, falls back to [`STRIKE_START_M`].
pub fn ao_edge_distance_m(
    x_min: f64,
    x_max: f64,
    z_min: f64,
    z_max: f64,
    x: f64,
    z: f64,
    western: bool,
) -> f32 {
    let (dx, dz) = if western {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        (-s, s)
    } else {
        (1.0, 0.0)
    };
    let along = |d: f64, min: f64, max: f64, p: f64| {
        if d > 1e-9 {
            (max - p) / d
        } else if d < -1e-9 {
            (min - p) / d
        } else {
            f64::INFINITY
        }
    };
    let t = along(dx, x_min, x_max, x).min(along(dz, z_min, z_max, z));
    if t.is_finite() && t >= 1_000.0 {
        t as f32
    } else {
        STRIKE_START_M
    }
}

/// Opposite-coalition ground a strike can be aimed at, in the order the
/// Map Missions list stores them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrikeTargetClass {
    Bridges,
    Dams,
    Airbases,
    Ships,
    Tanks,
    TruckRoutes,
}

impl StrikeTargetClass {
    pub const ALL: [StrikeTargetClass; 6] = [
        StrikeTargetClass::Tanks,
        StrikeTargetClass::TruckRoutes,
        StrikeTargetClass::Ships,
        StrikeTargetClass::Airbases,
        StrikeTargetClass::Bridges,
        StrikeTargetClass::Dams,
    ];
}

pub fn default_strike_priority() -> Vec<StrikeTargetClass> {
    StrikeTargetClass::ALL.to_vec()
}

/// First class in `priority` that has a point `inside` the AO. Among that
/// class, the point nearest `center`.
pub fn pick_strike_target(
    priority: &[StrikeTargetClass],
    candidates: &[(StrikeTargetClass, f64, f64)],
    center: (f64, f64),
    mut inside: impl FnMut(f64, f64) -> bool,
) -> Option<(StrikeTargetClass, f64, f64)> {
    for class in priority {
        let mut best: Option<(f64, f64, f64)> = None;
        for (kind, x, z) in candidates {
            if kind != class || !inside(*x, *z) {
                continue;
            }
            let d = (x - center.0).hypot(z - center.1);
            let nearer = best.is_none_or(|(_, _, bd)| d < bd);
            if nearer {
                best = Some((*x, *z, d));
            }
        }
        if let Some((x, z, _)) = best {
            return Some((*class, x, z));
        }
    }
    None
}

/// `Some(western)` when this group is a strike: a plane, an AttackArea, and a
/// Mission Complete timer. A ground unit with an AttackArea is not a strike.
pub fn strike_side(root: &Il2Entity) -> Option<bool> {
    let mut attack = false;
    let mut done = false;
    let mut plane = false;
    let mut country = None;
    root.for_each(&mut |e| {
        if e.block_type == "MCU_CMD_AttackArea" && !is_engage_area(e) {
            attack = true;
        }
        if e.name().is_some_and(|n| n.starts_with("Mission Complete")) {
            done = true;
        }
        if e.block_type == "Plane" {
            plane = true;
            if country.is_none() {
                country = e.property("Country").and_then(|s| s.parse().ok());
            }
        }
    });
    if plane && attack && done {
        Some(western_country(country.unwrap_or(501)))
    } else {
        None
    }
}

/// Strike plans pulled out of one base-map child, instead of an army pack.
pub struct ImportedStrikes {
    /// The file wrapped the plans in Exclusive Activation, so each name has
    /// a trailing ` [n]` from that export.
    pub packed: bool,
    pub groups: Vec<Il2Entity>,
}

/// Planes, an AttackArea, and Mission Complete make a strike. An Exclusive
/// Activation group yields each plan. A ground pack is returned unchanged.
fn is_air_mission(entity: &Il2Entity) -> bool {
    strike_side(entity).is_some() || is_cap_group(entity)
}

pub fn take_strike_missions(mut entity: Il2Entity) -> Result<ImportedStrikes, Il2Entity> {
    let child_hits = entity.children.iter().filter(|c| is_air_mission(c)).count();
    let named_pack = matches!(
        entity.name(),
        Some("Exclusive Activation") | Some("Air Tasking")
    );
    let packed = child_hits >= 2 || (child_hits >= 1 && named_pack);
    if packed {
        let kids = std::mem::take(&mut entity.children);
        return Ok(ImportedStrikes {
            packed: true,
            groups: kids.into_iter().filter(is_air_mission).collect(),
        });
    }
    if is_air_mission(&entity) {
        return Ok(ImportedStrikes {
            packed: false,
            groups: vec![entity],
        });
    }
    Err(entity)
}

/// Where a placed strike sits: Zone In is the target, the lead is the start,
/// WP 1 is the IP. Later AttackAreas are the extra flight aims.
pub struct StrikeLayout {
    pub name: String,
    pub western: bool,
    pub target: (f64, f64),
    pub start: (f64, f64),
    pub ip: (f64, f64),
    pub attacks: Vec<(usize, String, f64, f64)>,
}

pub fn strike_layout(group: &Il2Entity, packed: bool) -> Option<StrikeLayout> {
    let western = strike_side(group)?;
    let mut areas = Vec::new();
    let mut lead = None;
    let mut fallback = None;
    group.for_each(&mut |e| {
        if e.block_type == "MCU_CMD_AttackArea" && !is_engage_area(e) {
            areas.push(e.pos_xz());
        }
        if e.block_type != "Plane" {
            return;
        }
        let Some(p) = e.pos_xz() else {
            return;
        };
        if fallback.is_none() {
            fallback = Some(p);
        }
        if e.property("NumberInFormation")
            .and_then(|s| s.parse::<f64>().ok())
            .is_some_and(|n| n.abs() < 0.5)
        {
            lead = Some(p);
        }
    });
    let target = group
        .find_by_name("Zone IN")
        .and_then(|z| z.pos_xz())
        .or_else(|| areas.iter().find_map(|p| *p))
        .or(lead)
        .or(fallback)?;
    let start = lead
        .or(fallback)
        .or_else(|| group.find_by_name("WP 2").and_then(|w| w.pos_xz()))
        .unwrap_or(target);
    let ip = group
        .find_by_name("WP 1")
        .and_then(|w| w.pos_xz())
        .unwrap_or(start);
    let attacks = separable_flight_attacks(group)
        .into_iter()
        .filter_map(|slot| {
            let (x, z) = areas.get(slot.ordinal).copied().flatten()?;
            Some((slot.ordinal, slot.lead_name, x, z))
        })
        .collect();
    Some(StrikeLayout {
        name: strike_display_name(group.name().unwrap_or("Strike"), packed),
        western,
        target,
        start,
        ip,
        attacks,
    })
}

fn strike_display_name(name: &str, packed: bool) -> String {
    let name = name.trim();
    if !packed {
        return name.to_string();
    }
    let Some(open) = name.rfind(" [") else {
        return name.to_string();
    };
    let digits = &name[open + 2..];
    if digits.ends_with(']')
        && digits.len() > 1
        && digits[..digits.len() - 1]
            .chars()
            .all(|c| c.is_ascii_digit())
    {
        let bare = name[..open].trim();
        if bare.is_empty() {
            "Strike".to_string()
        } else {
            bare.to_string()
        }
    } else {
        name.to_string()
    }
}

/// Move a strike so Zone In and the attack sit on `target`. Planes and the
/// last waypoint go to the start (AO edge, or the baked standoff). The IP
/// stays 8 km out with a turn of at least 30°. The formation faces the IP.
pub fn retarget_strike_group(
    group: &mut Il2Entity,
    target_x: f64,
    target_z: f64,
    western: bool,
    start_m: f32,
) -> bool {
    let geo = strike_geometry_ip(western, start_m, strike_ip_min_m(group));
    place_strike_at(
        group,
        StrikePose {
            target_x,
            target_z,
            start_x: target_x + f64::from(geo.start_north),
            start_z: target_z + f64::from(geo.start_east),
            ip_x: target_x + f64::from(geo.ip_north),
            ip_z: target_z + f64::from(geo.ip_east),
        },
    )
}

/// Put Zone In and the attack on the target, the aircraft and WP 2 on the
/// start, and WP 1 on the IP. The parked formation turns to face the IP.
/// Offsets between aircraft stay, rotated from the lead's current nose.
pub fn place_strike_at(group: &mut Il2Entity, pose: StrikePose) -> bool {
    if strike_side(group).is_none() {
        return false;
    }
    let Some((zx, zz)) = group.find_by_name("Zone IN").and_then(|z| z.pos_xz()) else {
        return false;
    };
    group.translate_xz(pose.target_x - zx, pose.target_z - zz);
    // Other strike flights' routes, read before anything moves.
    let boxes = box_routes(group, (pose.target_x, pose.target_z));
    let heading = pose.heading_deg();
    let mut lead = None;
    let mut fallback = None;
    let mut lead_yori = 0.0;
    group.for_each(&mut |e| {
        if e.block_type != "Plane" {
            return;
        }
        let Some(p) = e.pos_xz() else {
            return;
        };
        if fallback.is_none() {
            fallback = Some(p);
        }
        if e.property("NumberInFormation")
            .and_then(|s| s.parse::<f64>().ok())
            .is_some_and(|n| n.abs() < 0.5)
        {
            lead = Some(p);
            lead_yori = e
                .property("YOri")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.0);
        }
    });
    if let Some((lx, lz)) = lead.or(fallback) {
        let dx = pose.start_x - lx;
        let dz = pose.start_z - lz;
        let delta = heading - lead_yori;
        group.for_each_mut(&mut |e| {
            if e.block_type != "Plane" && e.block_type != "MCU_TR_Entity" {
                return;
            }
            // Fake marks are not planes. The target mark stays on the attack
            // point. The WP 2 mark is snapped onto the home waypoint below.
            if e.name().is_some_and(|n| n.starts_with("Fake Object")) {
                return;
            }
            if let Some((x, z)) = e.pos_xz() {
                let sx = x + dx;
                let sz = z + dz;
                let (rx, rz) = if delta.abs() < 0.05 {
                    (sx, sz)
                } else {
                    let (n, eoff) = rotate_ne(sx - pose.start_x, sz - pose.start_z, delta);
                    (pose.start_x + n, pose.start_z + eoff)
                };
                e.set_property("XPos", format!("{rx:.3}"));
                e.set_property("ZPos", format!("{rz:.3}"));
            }
            if e.block_type == "Plane" || e.property("YOri").is_some() {
                e.set_property("YOri", format!("{heading:.3}"));
            }
        });
    }
    // A heavy strike keeps its IP at least 10 km out, wherever it was put.
    let ip = ip_clear_of_target(
        (pose.ip_x, pose.ip_z),
        (pose.target_x, pose.target_z),
        strike_ip_min_m(group),
    );
    let start = (pose.start_x, pose.start_z);
    group.for_each_mut(&mut |e| {
        if e.block_type != "MCU_Waypoint" {
            return;
        }
        let at = match e.name() {
            Some("WP 1") => Some(ip),
            Some("WP 2") => Some(start),
            _ => None,
        };
        if let Some((x, z)) = at {
            e.set_property("XPos", format!("{x:.3}"));
            e.set_property("ZPos", format!("{z:.3}"));
        }
    });
    // A way-in fight area reaches past the moved IP and home.
    let target = (pose.target_x, pose.target_z);
    let need = horiz_m(ip, target).max(horiz_m(start, target)) + ENGAGE_ROUTE_MARGIN_M;
    group.for_each_mut(&mut |e| {
        if !is_engage_area(e) || !e.name().is_some_and(|n| n.starts_with(ENGAGE_AIR_ROUTE)) {
            return;
        }
        let r: f64 = e
            .property("AttackArea")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        if r < need {
            e.set_property("AttackArea", format!("{need:.0}"));
        }
    });
    // WP 2 Prox and its same-side mark sit on the home waypoint. Placement
    // rewrites WP 2 after the group translate, so they follow that point.
    group.for_each_mut(&mut |e| {
        let Some(name) = e.name() else {
            return;
        };
        if name.starts_with(WP2_PROX) || name.starts_with(WP2_FAKE) {
            e.set_property("XPos", format!("{:.3}", start.0));
            e.set_property("ZPos", format!("{:.3}", start.1));
        }
    });
    if let Some(boxes) = boxes {
        let delta = heading - lead_yori;
        place_box_routes(group, &boxes, ip, start, delta);
    }
    retime_strike_failsafes(group);
    true
}

/// The route of a strike flight after the first, relative to the first
/// flight's IP (WP 1) and home (WP 2), so placement can move it with them.
struct BoxRoute {
    /// (waypoint index, offset north, offset east, true = home anchor).
    hops: Vec<(i32, f64, f64, bool)>,
    /// Home proximity, its mark (Vehicle and entity), all put on the home hop.
    home_marks: Vec<i32>,
    home_wp: i32,
}

fn pos_by_index(group: &Il2Entity, id: i32) -> Option<(f64, f64)> {
    let mut at = None;
    group.for_each(&mut |e| {
        if at.is_none() && e.index == Some(id) {
            at = e.pos_xz();
        }
    });
    at
}

/// Every strike flight except the one WP 1 commands: its home proximity
/// names the lead, the lead's waypoint nearest that proximity is its home,
/// a waypoint nearer the target than the IP is its bomb run (it stays on
/// the target), and the rest hang off the IP. `None` with one flight.
fn box_routes(group: &Il2Entity, target: (f64, f64)) -> Option<Vec<BoxRoute>> {
    let wp1 = group.find_by_name("WP 1")?;
    let ip0 = wp1.pos_xz()?;
    let home0 = group.find_by_name("WP 2").and_then(|w| w.pos_xz())?;
    let primary = wp1.objects.clone();
    let mut proxes: Vec<(Vec<i32>, (f64, f64), i32)> = Vec::new();
    group.for_each(&mut |e| {
        if e.block_type == "MCU_Proximity"
            && e.name().is_some_and(|n| n.starts_with(WP2_PROX))
            && let (Some(p), Some(id)) = (e.pos_xz(), e.index)
        {
            proxes.push((e.objects.clone(), p, id));
        }
    });
    let mut waypoints: Vec<(i32, Vec<i32>, (f64, f64))> = Vec::new();
    let mut attacks: Vec<(Vec<i32>, (f64, f64))> = Vec::new();
    group.for_each(&mut |e| {
        if e.block_type == "MCU_Waypoint"
            && let (Some(id), Some(p)) = (e.index, e.pos_xz())
        {
            waypoints.push((id, e.objects.clone(), p));
        }
        if e.block_type == "MCU_CMD_AttackArea"
            && !is_engage_area(e)
            && let Some(p) = e.pos_xz()
        {
            attacks.push((e.objects.clone(), p));
        }
    });
    let mut routes = Vec::new();
    for (objects, prox_at, prox_id) in &proxes {
        let Some(&lead) = objects.iter().find(|o| {
            waypoints
                .iter()
                .any(|(_, wo, _)| wo.contains(o) && !primary.contains(o))
        }) else {
            continue;
        };
        if primary.contains(&lead) {
            continue;
        }
        let mine: Vec<&(i32, Vec<i32>, (f64, f64))> = waypoints
            .iter()
            .filter(|(_, wo, _)| wo.contains(&lead))
            .collect();
        let Some(home) = mine
            .iter()
            .min_by(|a, b| horiz_m(a.2, *prox_at).total_cmp(&horiz_m(b.2, *prox_at)))
            .map(|w| w.0)
        else {
            continue;
        };
        // A hop on this flight's own aim point (its bomb run, moved with the
        // aim by `place_flight_attack_areas`) stays where it is.
        let aims: Vec<(f64, f64)> = attacks
            .iter()
            .filter(|(o, _)| o.contains(&lead))
            .map(|(_, p)| *p)
            .collect();
        let mut hops = Vec::new();
        for (id, _, at) in &mine {
            if *id == home {
                hops.push((*id, at.0 - home0.0, at.1 - home0.1, true));
            } else if aims.iter().any(|p| horiz_m(*p, *at) < 100.0) {
                continue;
            } else if horiz_m(*at, target) >= horiz_m(*at, ip0) {
                hops.push((*id, at.0 - ip0.0, at.1 - ip0.1, false));
            }
        }
        let mut home_marks = vec![*prox_id];
        for &o in objects {
            if o == lead {
                continue;
            }
            home_marks.push(o);
            group.for_each(&mut |e| {
                if e.property("LinkTrId").and_then(|v| v.parse::<i32>().ok()) == Some(o)
                    && let Some(id) = e.index
                {
                    home_marks.push(id);
                }
            });
        }
        routes.push(BoxRoute {
            hops,
            home_marks,
            home_wp: home,
        });
    }
    if routes.is_empty() { None } else { Some(routes) }
}

/// Put each later flight's hops back on its offsets from the placed IP and
/// home, turned with the formation, and its home proximity on its home hop.
fn place_box_routes(
    group: &mut Il2Entity,
    boxes: &[BoxRoute],
    ip: (f64, f64),
    home: (f64, f64),
    delta: f64,
) {
    for route in boxes {
        for &(id, n, e, at_home) in &route.hops {
            let (rn, re) = if delta.abs() < 0.05 {
                (n, e)
            } else {
                rotate_ne(n, e, delta)
            };
            let anchor = if at_home { home } else { ip };
            let (x, z) = (anchor.0 + rn, anchor.1 + re);
            group.for_each_mut(&mut |w| {
                if w.index == Some(id) {
                    w.set_property("XPos", format!("{x:.3}"));
                    w.set_property("ZPos", format!("{z:.3}"));
                }
            });
        }
        let Some((hx, hz)) = pos_by_index(group, route.home_wp) else {
            continue;
        };
        group.for_each_mut(&mut |e| {
            if e.index.is_some_and(|id| route.home_marks.contains(&id)) {
                e.set_property("XPos", format!("{hx:.3}"));
                e.set_property("ZPos", format!("{hz:.3}"));
            }
        });
    }
}

/// Center and radius of the attack circle around `points`. One point stays
/// at 3 km. Extra points push the radius out until the farthest sits inside,
/// plus a 500 m margin, and never past 40 km.
pub fn attack_cover(points: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    if points.is_empty() {
        return None;
    }
    let n = points.len() as f64;
    let cx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let cz = points.iter().map(|p| p.1).sum::<f64>() / n;
    let reach = points
        .iter()
        .map(|p| (p.0 - cx).hypot(p.1 - cz))
        .fold(0.0_f64, f64::max);
    let radius = (reach + 500.0)
        .max(f64::from(DEFAULT_ATTACK_AREA_M))
        .min(40_000.0);
    Some((cx, cz, radius))
}

/// Move the first AttackArea onto that circle. Later flights keep their own aim.
pub fn cover_attack_area(group: &mut Il2Entity, points: &[(f64, f64)]) {
    let Some((cx, cz, radius)) = attack_cover(points) else {
        return;
    };
    let mut written = false;
    group.for_each_mut(&mut |entity| {
        if written || (entity.block_type != "MCU_CMD_AttackArea" || is_engage_area(entity)) {
            return;
        }
        entity.set_property("XPos", format!("{cx:.3}"));
        entity.set_property("ZPos", format!("{cz:.3}"));
        entity.set_property("AttackArea", format!("{radius:.0}"));
        written = true;
    });
}

/// A CAP patrol: four low-priority corners and a high-priority RTB, looped
/// by Return to WP 1. A strike has no fourth waypoint.
pub fn is_cap_group(group: &Il2Entity) -> bool {
    group.find_by_name("WP 4").is_some()
        && group.find_by_name("WP 5").is_some()
        && group.find_by_name("Return to WP 1").is_some()
}

/// Orders the home waypoint half a second after the patrol is stopped.
const CAP_HEAD_HOME: &str = "CAP Head Home";

/// The patrol heads home when this timer fires. Goto WP 5 also runs Force
/// Complete, and that pair in one pulse cancels the home waypoint, so the
/// diamond keeps looping. The shift drops the current leg, turns the patrol
/// off (Return to WP 1 and every patrol Goto), and orders WP 5 half a second
/// later. An abort (`Go Home Once …`, bingo fuel, damage, wounded) takes the
/// same three steps instead of Goto WP 5. Reaching WP 5 runs MISSION END, so
/// the flight is removed at home and its launch credit comes back.
///
/// IL-2 reads a Timer's `Random` as the percent chance that it fires. Until
/// 2026-12-15 both timers were written with 0, so the shift never ended and
/// a CAP stayed out until the package window removed it or its fuel ran out.
pub fn ensure_cap_shift(group: &mut Il2Entity, minutes: u32) -> bool {
    if !is_cap_group(group) {
        return false;
    }
    let Some(wp5) = group
        .find_by_name("WP 5")
        .filter(|node| node.block_type == "MCU_Waypoint")
        .and_then(|node| node.index)
    else {
        return false;
    };
    let force = group
        .find_by_name("Force Complete - High")
        .and_then(|node| node.index);
    let loop_id = group
        .find_by_name("Return to WP 1")
        .and_then(|node| node.index);
    let (x, z) = group
        .find_by_name("Zone IN")
        .and_then(|zone| zone.pos_xz())
        .unwrap_or((0.0, 0.0));
    let minutes = minutes.clamp(1, 180);
    let secs = f64::from(minutes) * 60.0;
    let mut next = group.max_index().saturating_add(1);

    let head_id = if let Some(head) = group.find_by_name_mut(CAP_HEAD_HOME) {
        head.set_property("Time", format_time(BAKED_ORDER_DELAY));
        head.set_property("Random", "100");
        head.set_targets(vec![wp5]);
        head.index.unwrap_or(0)
    } else {
        let mut head = timer(CAP_HEAD_HOME, BAKED_ORDER_DELAY, &mut next, x, z + 20.0);
        head.set_targets(vec![wp5]);
        let id = head.index.unwrap_or(0);
        group.children.push(head);
        id
    };

    // The patrol: the loop and the Goto timers of WP 1 to WP 4.
    let mut patrol: Vec<i32> = loop_id.into_iter().collect();
    for n in 1..=4 {
        if let Some(id) = group
            .find_by_name(&format!("Goto WP {n}"))
            .filter(|node| node.block_type == "MCU_Timer")
            .and_then(|node| node.index)
        {
            patrol.push(id);
        }
    }
    let mut shift_targets = Vec::new();
    if !patrol.is_empty() {
        let stop_id = if let Some(stop) = group.find_by_name_mut("Stop Patrol") {
            stop.set_objects(patrol.clone());
            stop.set_targets(patrol.clone());
            stop.index.unwrap_or(0)
        } else {
            let mut stop = mcu("MCU_Deactivate", "Stop Patrol", &mut next, x, z + 40.0);
            stop.set_objects(patrol.clone());
            stop.set_targets(patrol.clone());
            let id = stop.index.unwrap_or(0);
            group.children.push(stop);
            id
        };
        shift_targets.push(stop_id);
    }
    if let Some(force) = force {
        shift_targets.push(force);
    }
    shift_targets.push(head_id);

    // Aborts go home the same way as the end of the shift.
    let goto_home = group
        .find_by_name("Goto WP 5")
        .filter(|node| node.block_type == "MCU_Timer")
        .and_then(|node| node.index);
    if let Some(goto_home) = goto_home {
        group.for_each_mut(&mut |node| {
            if node.block_type == "MCU_Counter"
                && node.name().is_some_and(|n| n.starts_with("Go Home Once"))
                && node.targets.contains(&goto_home)
            {
                let mut targets: Vec<i32> = node
                    .targets
                    .iter()
                    .copied()
                    .filter(|t| *t != goto_home)
                    .collect();
                targets.extend(shift_targets.iter().copied());
                node.set_targets(targets);
            }
        });
    }
    // Home: the flight is removed there, and the side gets its credit back.
    if let Some(end) = group
        .find_by_name("MISSION END")
        .filter(|node| node.block_type == "MCU_Timer")
        .and_then(|node| node.index)
        && let Some(home) = group.find_by_name_mut("WP 5")
        && !home.targets.contains(&end)
    {
        home.append_target(end);
    }

    let shift_id = if let Some(shift) = group.find_by_name_mut("CAP Shift") {
        shift.set_property("Time", format_time(secs));
        shift.set_property("Random", "100");
        shift.set_targets(shift_targets);
        shift.index
    } else {
        let mut shift = timer("CAP Shift", secs, &mut next, x, z);
        shift.set_targets(shift_targets);
        let id = shift.index;
        group.children.push(shift);
        id
    };
    // The bring-up timer starts the shift, whatever brings the flight up: a
    // mark, or a player in the check zone.
    if let Some(shift_id) = shift_id {
        group.for_each_mut(&mut |node| {
            if node.block_type == "MCU_Timer"
                && matches!(node.name(), Some("MISSION BEGIN") | Some("SPAWN UNITS"))
            {
                node.append_target(shift_id);
            }
        });
    }
    true
}

/// Minutes stored on CAP Shift, when the group has one.
pub fn cap_shift_minutes(group: &Il2Entity) -> Option<u32> {
    let secs = group
        .find_by_name("CAP Shift")
        .and_then(|node| node.property("Time"))
        .and_then(|text| text.parse::<f64>().ok())?;
    Some((secs / 60.0).round().clamp(1.0, 180.0) as u32)
}

/// Slide the whole patrol so Zone IN sits on `x`, `z`. Waypoints keep their
/// offsets from that point.
pub fn center_cap_on(group: &mut Il2Entity, x: f64, z: f64) -> bool {
    let Some((zx, zz)) = group.find_by_name("Zone IN").and_then(|zone| zone.pos_xz()) else {
        return false;
    };
    group.translate_xz(x - zx, z - zz);
    true
}

pub fn waypoint_xz(group: &Il2Entity, number: u32) -> Option<(f64, f64)> {
    group
        .find_by_name(&format!("WP {number}"))
        .filter(|wp| wp.block_type == "MCU_Waypoint")
        .and_then(|wp| wp.pos_xz())
}

pub fn set_waypoint_xz(group: &mut Il2Entity, number: u32, x: f64, z: f64) -> bool {
    let Some(wp) = group.find_by_name_mut(&format!("WP {number}")) else {
        return false;
    };
    if wp.block_type != "MCU_Waypoint" {
        return false;
    }
    wp.set_property("XPos", format!("{x:.3}"));
    wp.set_property("ZPos", format!("{z:.3}"));
    true
}

/// Lead aircraft, or the first plane in the group.
pub fn flight_anchor(group: &Il2Entity) -> Option<(f64, f64)> {
    let mut fallback = None;
    let mut lead = None;
    group.for_each(&mut |entity| {
        if entity.block_type != "Plane" {
            return;
        }
        let Some(pos) = entity.pos_xz() else {
            return;
        };
        if fallback.is_none() {
            fallback = Some(pos);
        }
        if entity
            .property("NumberInFormation")
            .and_then(|s| s.parse::<f64>().ok())
            .is_some_and(|n| n.abs() < 0.5)
        {
            lead = Some(pos);
        }
    });
    lead.or(fallback)
}

/// Move the aircraft and their entities. Waypoints and check zones stay.
pub fn shift_flight(group: &mut Il2Entity, dx: f64, dz: f64) {
    if dx.abs() < 0.01 && dz.abs() < 0.01 {
        return;
    }
    group.for_each_mut(&mut |entity| {
        if entity.block_type != "Plane" && entity.block_type != "MCU_TR_Entity" {
            return;
        }
        if entity.name().is_some_and(|n| n.starts_with("Fake Object")) {
            return;
        }
        if let Some((x, z)) = entity.pos_xz() {
            entity.set_property("XPos", format!("{:.3}", x + dx));
            entity.set_property("ZPos", format!("{:.3}", z + dz));
        }
    });
}

/// One lap of the four patrol corners, in metres.
pub fn cap_circuit_m(group: &Il2Entity) -> Option<f64> {
    let mut points = Vec::with_capacity(4);
    for number in 1..=4 {
        points.push(waypoint_xz(group, number)?);
    }
    let mut sum = 0.0;
    for index in 0..4 {
        let a = points[index];
        let b = points[(index + 1) % 4];
        sum += (a.0 - b.0).hypot(a.1 - b.1);
    }
    Some(sum)
}

const FAILSAFE_IP: &str = "FAILSAFE IP";
const FAILSAFE_WP2: &str = "FAILSAFE WP2";
const TOT_PROX: &str = "Time on Target Prox";
/// Heavy strike Time on Target start: a Complex Trigger over the target.
const BOMBS_AWAY: &str = "Bombs Away";
/// One-shot gate the Bombs Away trigger, BingoBombs and FAILSAFE TARGET share.
const BOMBS_AWAY_ONCE: &str = "Bombs Away Once";
const FAILSAFE_TARGET: &str = "FAILSAFE TARGET";
/// Abort on losses: per-aircraft one-shot counters and stagger timers feed
/// `Abort Losses`, which pulses `ABORT`.
const ABORT: &str = "ABORT";
const ABORT_LOSSES: &str = "Abort Losses";
const ABORT_LOSS: &str = "Abort Loss ";
const ABORT_TICK: &str = "Abort Tick ";
const ABORT_DROP: &str = "Emergency Ordnance Drop";
const ABORT_SCRUB: &str = "Scrub Route";
const ABORT_RTB: &str = "Abort RTB";
/// Leave-early counter: the whole flight out of bombs or lost.
const OUT_OF_BOMBS: &str = "Out of Bombs";
/// Leave-early counter of a guns-only flight: out of gun ammunition or lost.
const OUT_OF_AMMO: &str = "Out of Ammo";
/// Engage enemy aircraft: proximity, break, air fight, time, home.
const ENGAGE_NEAR: &str = "Engage Near";
const ENGAGE: &str = "ENGAGE";
const ENGAGE_BREAK: &str = "Engage Break";
const ENGAGE_SCRUB: &str = "Engage Scrub";
/// The Attack Air area of the fight. AttackArea helpers that aim the strike
/// skip it ([`is_engage_area`]).
const ENGAGE_AIR: &str = "Engage Air";
const ENGAGE_TIME: &str = "Engage Time";
/// The Attack Air area of an engage that only watches the way in. Still an
/// engage area (same prefix); placement stretches it over the route.
const ENGAGE_AIR_ROUTE: &str = "Engage Air Route";
/// How far past the farthest route point a way-in fight area reaches.
const ENGAGE_ROUTE_MARGIN_M: f64 = 3_000.0;
/// Default air combat time and Attack Air radius. The developers' fighter
/// patrols use 18–25 km Attack Air areas at low priority.
pub const DEFAULT_ENGAGE_S: f32 = 180.0;
pub const DEFAULT_ENGAGE_AREA_M: f32 = 15_000.0;
pub const DEFAULT_ENGAGE_ENEMY_M: f32 = 3_000.0;

/// The Attack Air area an engage wires for the air fight. Not the strike
/// target: aiming, covering and arming helpers skip it.
pub fn is_engage_area(e: &Il2Entity) -> bool {
    e.block_type == "MCU_CMD_AttackArea" && e.name().is_some_and(|n| n.starts_with(ENGAGE_AIR))
}
/// Complex Trigger event filters, in the editor's order.
const COMPLEX_TRIGGER_FILTERS: &[&str] = &[
    "EventsFilterSpawned",
    "EventsFilterEnteredSimple",
    "EventsFilterEnteredAlive",
    "EventsFilterLeftSimple",
    "EventsFilterLeftAlive",
    "EventsFilterFinishedSimple",
    "EventsFilterFinishedAlive",
    "EventsFilterStationaryAndAlive",
    "EventsFilterFinishedStationaryAndAlive",
    "EventsFilterTookOff",
    "EventsFilterDamaged",
    "EventsFilterCriticallyDamaged",
    "EventsFilterRepaired",
    "EventsFilterKilled",
    "EventsFilterDropedBombs",
    "EventsFilterFiredFlare",
    "EventsFilterFiredRockets",
    "EventsFilterDroppedCargoContainers",
    "EventsFilterDeliveredCargo",
    "EventsFilterParatrooperJumped",
    "EventsFilterParatrooperLandedAlive",
];
/// Complex Trigger OnEvent type for EventsFilterDropedBombs.
const CT_EVENT_DROPPED_BOMBS: i32 = 71;
/// Several strike flights in one package: each flight's own `Flight Done`
/// one-shot (home, its FAILSAFE WP2, or every aircraft lost) ticks
/// `FLIGHTS HOME`, which pulses MISSION END once the last flight is done.
/// Without it the first flight home ended the mission for every flight.
pub const FLIGHTS_HOME: &str = "FLIGHTS HOME";
const FLIGHT_DONE: &str = "Flight Done";
const FLIGHT_LOST: &str = "Flight Lost";
/// A flight that is done leaves at once: Force Complete on its lead, then its
/// aircraft are deactivated, as MISSION END does for a single flight. The
/// first box home no longer circles WP 2 until the last one gets there.
const FLIGHT_FORCE: &str = "Flight Force Complete";
const FLIGHT_CLEANUP: &str = "Flight Cleanup";
const FLIGHT_DEACTIVATE: &str = "Deactivate Flight";
/// Home-arrival proximity. Armed by the Goto WP 2 delay, not by PULSE OUT.
const WP2_PROX: &str = "WP 2 Prox";
/// Same-side mark for [`WP2_PROX`]. The `Fake Object ` prefix is the load skip.
const WP2_FAKE: &str = "Fake Object WP2";

/// Seconds to fly `distance_m` at `speed_kmh`, times `factor`.
fn failsafe_seconds(distance_m: f64, speed_kmh: f64, factor: f64) -> f64 {
    let speed = if speed_kmh < 1.0 { 100.0 } else { speed_kmh };
    let seconds = distance_m / (speed * 1000.0 / 3600.0);
    (seconds * factor).max(1.0)
}

fn horiz_m(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Rewrite FAILSAFE IP and FAILSAFE WP2 from the placed WP 1, WP 2, and
/// AttackArea. Map placement moves those points after the template is built.
pub fn retime_strike_failsafes(group: &mut Il2Entity) {
    let Some(ip) = group.find_by_name("WP 1").and_then(|w| w.pos_xz()) else {
        return;
    };
    let Some(home) = group.find_by_name("WP 2").and_then(|w| w.pos_xz()) else {
        return;
    };
    let speed = group
        .find_by_name("WP 1")
        .and_then(|w| w.property("Speed"))
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(100.0);
    let mut attack = None;
    group.for_each(&mut |e| {
        if attack.is_none() && e.block_type == "MCU_CMD_AttackArea" && !is_engage_area(e) {
            attack = e.pos_xz();
        }
    });
    // With bounded legs FAILSAFE IP runs until the waypoint on the target.
    let mut to_target = false;
    if let Some(off) = group
        .find_by_name(&format!("Deactivate {FAILSAFE_IP}"))
        .and_then(|e| e.index)
    {
        group.for_each(&mut |e| {
            to_target |= e.block_type == "MCU_Waypoint"
                && e.name().is_some_and(|n| n != "WP 1")
                && e.targets.contains(&off);
        });
    }
    let run_leg = attack
        .filter(|_| to_target)
        .map_or(0.0, |at| horiz_m(ip, at));
    let ip_s = failsafe_seconds(horiz_m(home, ip) + run_leg, speed, 2.0);
    let home_leg = match attack {
        Some(at) => horiz_m(at, home).max(horiz_m(ip, home)),
        None => horiz_m(ip, home),
    };
    let wp2_s = failsafe_seconds(home_leg, speed, 3.0);
    set_failsafe_time(group, FAILSAFE_IP, ip_s);
    set_failsafe_time(group, FAILSAFE_WP2, wp2_s);
}

/// Give each flight that was sent to its own target the time for its own
/// route. [`retime_strike_failsafes`] works from the first flight's route and
/// writes it to every flight. A time is only ever made longer.
fn lengthen_flight_failsafes(group: &mut Il2Entity) {
    struct Node {
        block: String,
        name: String,
        at: Option<(f64, f64)>,
        speed: f64,
        engage: bool,
        targets: Vec<i32>,
        objects: Vec<i32>,
    }
    let mut nodes: HashMap<i32, Node> = HashMap::new();
    group.for_each(&mut |e| {
        if let Some(id) = e.index {
            nodes.insert(
                id,
                Node {
                    block: e.block_type.clone(),
                    name: e.name().unwrap_or("").to_string(),
                    at: e.pos_xz(),
                    speed: e
                        .property("Speed")
                        .and_then(|s| s.trim().parse().ok())
                        .unwrap_or(100.0),
                    engage: is_engage_area(e),
                    targets: e.targets.clone(),
                    objects: e.objects.clone(),
                },
            );
        }
    });
    // The Goto timer that starts a failsafe also orders the waypoint it guards.
    let waypoint_of = |failsafe: i32| {
        nodes
            .values()
            .filter(|n| n.block == "MCU_Timer" && n.targets.contains(&failsafe))
            .flat_map(|n| n.targets.iter())
            .find_map(|id| nodes.get(id).filter(|n| n.block == "MCU_Waypoint"))
    };
    let mut times: HashMap<i32, f64> = HashMap::new();
    for (&ip_failsafe, timer) in &nodes {
        let Some(suffix) = timer.name.strip_prefix(FAILSAFE_IP) else {
            continue;
        };
        let home_name = format!("{FAILSAFE_WP2}{suffix}");
        let off_name = format!("Deactivate {FAILSAFE_IP}{suffix}");
        let id_of = |name: &str| nodes.iter().find(|(_, n)| n.name == name).map(|(id, _)| *id);
        let (Some(ip), Some(home_failsafe)) = (waypoint_of(ip_failsafe), id_of(&home_name)) else {
            continue;
        };
        let Some(home) = waypoint_of(home_failsafe) else {
            continue;
        };
        let attack = nodes.values().find(|n| {
            n.block == "MCU_CMD_AttackArea"
                && !n.engage
                && n.objects.iter().any(|lead| ip.objects.contains(lead))
        });
        let (Some(ip_at), Some(home_at), Some(target)) =
            (ip.at, home.at, attack.and_then(|n| n.at))
        else {
            continue;
        };
        // With bounded legs the failsafe runs until the waypoint on the target.
        let to_target = id_of(&off_name).is_some_and(|off| {
            nodes
                .values()
                .any(|n| n.block == "MCU_Waypoint" && n.at != ip.at && n.targets.contains(&off))
        });
        let run = if to_target { horiz_m(ip_at, target) } else { 0.0 };
        times.insert(
            ip_failsafe,
            failsafe_seconds(horiz_m(home_at, ip_at) + run, ip.speed, 2.0),
        );
        let back = horiz_m(target, home_at).max(horiz_m(ip_at, home_at));
        times.insert(home_failsafe, failsafe_seconds(back, ip.speed, 3.0));
    }
    group.for_each_mut(&mut |e| {
        let Some(seconds) = e.index.and_then(|id| times.get(&id)).copied() else {
            return;
        };
        let now: f64 = e
            .property("Time")
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0.0);
        if seconds > now + 0.05 {
            e.set_property("Time", format_time(seconds));
        }
    });
}

fn set_failsafe_time(group: &mut Il2Entity, name: &str, seconds: f64) {
    let prefix = format!("{name} ");
    group.for_each_mut(&mut |e| {
        if e.block_type != "MCU_Timer" {
            return;
        }
        let Some(n) = e.name() else {
            return;
        };
        if n == name || n.starts_with(&prefix) {
            e.set_property("Time", format_time(seconds));
        }
    });
}

/// One AttackArea after the first, when a group has several flights and
/// several AttackAreas. The first area stays the mission target. These can
/// sit on their own points; the waypoints stay one plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlightAttack {
    /// Index among `MCU_CMD_AttackArea` nodes in tree order.
    pub ordinal: usize,
    /// Flight lead this area commands, or "Flight N" when that is not one lead.
    pub lead_name: String,
}

/// Written in `Desc` where the user ticked AI RTB. On an aircraft it stands
/// alone; on an airfield or air start it is followed by the positions in the
/// plane list (`AI RTB 1,3`), because list entries have no `Desc`.
const RTB_CHOSEN: &str = "AI RTB";

/// Write the AI RTB choice on an aircraft. The mark is what tells a choice
/// from the `AiRTBDecision 1` that older files and the game's own groups carry
/// on every aircraft.
pub fn set_ai_rtb(plane: &mut Il2Entity, on: bool) {
    plane.set_existing_property("AiRTBDecision", i32::from(on).to_string());
    if on && plane.property("AiRTBDecision").is_some() {
        plane.set_property("Desc", format!("\"{RTB_CHOSEN}\""));
    } else if ai_rtb_chosen(plane) {
        plane.set_property("Desc", "\"\"");
    }
}

/// True when the user ticked AI RTB for this aircraft.
pub fn ai_rtb_chosen(plane: &Il2Entity) -> bool {
    desc_text(plane) == RTB_CHOSEN && plane.property("AiRTBDecision").map(str::trim) == Some("1")
}

/// Write which entries of an airfield's plane list have AI RTB ticked.
pub fn mark_field_rtb(field: &mut Il2Entity, chosen: &[bool]) {
    let list: Vec<String> = chosen
        .iter()
        .enumerate()
        .filter(|(_, on)| **on)
        .map(|(i, _)| (i + 1).to_string())
        .collect();
    if !list.is_empty() {
        field.set_property("Desc", format!("\"{RTB_CHOSEN} {}\"", list.join(",")));
    } else if desc_text(field).starts_with(RTB_CHOSEN) {
        field.set_property("Desc", "\"\"");
    }
}

/// True when entry `index` of this airfield's plane list has AI RTB ticked.
pub fn field_rtb_chosen(field: &Il2Entity, index: usize) -> bool {
    desc_text(field)
        .strip_prefix(RTB_CHOSEN)
        .is_some_and(|rest| {
            rest.split(',')
                .any(|n| n.trim().parse::<usize>() == Ok(index + 1))
        })
}

fn desc_text(entity: &Il2Entity) -> &str {
    entity.property("Desc").unwrap_or("").trim().trim_matches('"')
}

/// Re-forms for home that wait for wingmen, in sorties saved with older
/// logic: a Formation command reached through timers (at most four hops)
/// from a timer that also gives a Force Complete. They are written with
/// `WaitForWingmen 0`, as [`is_return_formation`] writes new ones. Returns
/// how many changed.
pub fn no_wait_going_home(root: &mut Il2Entity) -> usize {
    use std::collections::{HashMap, HashSet};
    let mut kind: HashMap<i32, String> = HashMap::new();
    let mut targets: HashMap<i32, Vec<i32>> = HashMap::new();
    root.for_each(&mut |e| {
        if let Some(i) = e.index {
            kind.insert(i, e.block_type.clone());
            targets.insert(i, e.targets.clone());
        }
    });
    let is = |i: &i32, k: &str| kind.get(i).is_some_and(|b| b == k);
    let mut hit: HashSet<i32> = HashSet::new();
    for (id, out) in &targets {
        if !is(id, "MCU_Timer") || !out.iter().any(|t| is(t, "MCU_CMD_ForceComplete")) {
            continue;
        }
        let mut frontier: Vec<i32> = out.clone();
        let mut seen: HashSet<i32> = HashSet::new();
        for _ in 0..4 {
            let mut next = Vec::new();
            for t in frontier {
                if !seen.insert(t) {
                    continue;
                }
                if is(&t, "MCU_CMD_Formation") {
                    hit.insert(t);
                } else if is(&t, "MCU_Timer") {
                    next.extend(targets.get(&t).into_iter().flatten().copied());
                }
            }
            frontier = next;
        }
    }
    let mut changed = 0;
    root.for_each_mut(&mut |e| {
        if e.index.is_some_and(|i| hit.contains(&i))
            && e.property("WaitForWingmen").map(str::trim) != Some("0")
        {
            e.set_property("WaitForWingmen", "0");
            changed += 1;
        }
    });
    changed
}

/// Turn AI RTB off on every aircraft under `root` that the user did not tick
/// it for. With it on, an aircraft that is damaged, or out of fuel or
/// ammunition, leaves its orders and lands at the nearest runway of either
/// side: DPRK strike flights sent at Seoul landed there, and Yaks at Kimpo
/// before that. The mission logic brings every flight home, so nothing needs
/// it. Returns (turned off, left on because it was ticked).
pub fn ground_ai_rtb(root: &mut Il2Entity) -> (usize, usize) {
    let (mut off, mut kept) = (0usize, 0usize);
    let on = |e: &Il2Entity, key: &str| e.property(key).is_some_and(|v| v.trim() != "0");
    root.for_each_mut(&mut |e| {
        if e.block_type == "Plane" && on(e, "AiRTBDecision") {
            if ai_rtb_chosen(e) {
                kept += 1;
            } else {
                e.set_property("AiRTBDecision", "0");
                off += 1;
            }
        }
        if e.block_type != "Airfield" {
            return;
        }
        let mut chosen = Vec::new();
        for list in e.children.iter().filter(|c| c.block_type == "Planes") {
            for _ in &list.children {
                chosen.push(field_rtb_chosen(e, chosen.len()));
            }
        }
        let entries = e
            .children
            .iter_mut()
            .filter(|c| c.block_type == "Planes")
            .flat_map(|list| list.children.iter_mut());
        for (entry, chosen) in entries.zip(chosen) {
            if !on(entry, "AIRTBDecision") {
                continue;
            }
            if chosen {
                kept += 1;
            } else {
                entry.set_property("AIRTBDecision", "0");
                off += 1;
            }
        }
    });
    (off, kept)
}

/// Switches a strike's `MISSION END` off once it has fired, and on again when
/// the flight is brought up.
const END_ONCE_OFF: &str = "End Once Off";
const END_ONCE_ON: &str = "End Once On";

/// Let the sortie of a single strike flight end once. `ALL DESTROYED`, the home
/// waypoint, `WP 2 Prox` and `FAILSAFE WP2` all pulse `MISSION END`, and the
/// long failsafe kept running after the flight was shot down: it ended the
/// sortie again minutes later and gave back a second launch credit. Now
/// `MISSION END` switches itself off and the bring-up timer switches it on.
/// Several flights already end once, through `FLIGHTS HOME`. Saved sorties
/// keep their logic, so this runs on them too. Returns how many changed.
pub fn end_strikes_once(root: &mut Il2Entity) -> usize {
    fn direct<'a>(group: &'a Il2Entity, name: &str) -> Option<&'a Il2Entity> {
        let found = group.find_by_name(name)?;
        (found.block_type == "MCU_Timer").then_some(found)
    }
    fn walk(group: &mut Il2Entity, next: &mut i32) -> usize {
        let mut changed = 0;
        for child in group.children.iter_mut().filter(|c| c.block_type == "Group") {
            changed += walk(child, next);
        }
        if changed > 0
            || group.find_by_name(END_ONCE_OFF).is_some()
            || group.find_by_name(FLIGHTS_HOME).is_some()
            || direct(group, FAILSAFE_WP2).is_none()
        {
            return changed;
        }
        let Some(end) = direct(group, "MISSION END").and_then(|e| e.index) else {
            return 0;
        };
        let Some(bring_up) = direct(group, "MISSION BEGIN")
            .or_else(|| direct(group, "SPAWN UNITS"))
            .and_then(|e| e.index)
        else {
            return 0;
        };
        let (x, z) = direct(group, "MISSION END")
            .and_then(|e| e.pos_xz())
            .unwrap_or((0.0, 0.0));
        let mut off = mcu("MCU_Deactivate", END_ONCE_OFF, next, x, z + MCU_GAP);
        off.set_targets(vec![end]);
        off.set_objects(vec![end]);
        let mut on = mcu("MCU_Activate", END_ONCE_ON, next, x, z + MCU_GAP * 2.0);
        on.set_targets(vec![end]);
        on.set_objects(vec![end]);
        let (off_id, on_id) = (off.index.unwrap_or(0), on.index.unwrap_or(0));
        let mut holder = None;
        for (i, child) in group.children.iter().enumerate() {
            if child.block_type == "Group" && child.find_by_name("MISSION END").is_some() {
                holder = Some(i);
            }
        }
        let home = match holder {
            Some(i) => &mut group.children[i],
            None => &mut *group,
        };
        home.children.extend([off, on]);
        group.for_each_mut(&mut |e| {
            if e.index == Some(end) {
                e.append_target(off_id);
            } else if e.index == Some(bring_up) {
                e.append_target(on_id);
            }
        });
        1
    }
    let mut next = root.max_index().saturating_add(1);
    walk(root, &mut next)
}

/// The waypoint Area each [`WP2_PROX`] goes with, by the proximity's index.
/// The home order arms the proximity and gives the waypoint: same timer.
fn home_prox_areas(root: &Il2Entity) -> HashMap<i32, f64> {
    let mut area: HashMap<i32, f64> = HashMap::new();
    root.for_each(&mut |e| {
        if e.block_type == "MCU_Waypoint"
            && let (Some(id), Some(bubble)) = (e.index, waypoint_bubble_m(e))
        {
            area.insert(id, bubble);
        }
    });
    let mut bubble: HashMap<i32, f64> = HashMap::new();
    root.for_each(&mut |e| {
        if e.block_type == "MCU_Timer"
            && let Some(reach) = e.targets.iter().find_map(|id| area.get(id))
        {
            bubble.extend(e.targets.iter().map(|id| (*id, *reach)));
        }
    });
    bubble
}

/// Lowest height [`set_strike_altitude`] puts a strike at, metres.
pub const STRIKE_MIN_ALTITUDE_M: f64 = 300.0;

fn ypos(e: &Il2Entity) -> Option<f64> {
    e.property("YPos").and_then(|v| v.trim().parse::<f64>().ok())
}

fn plane_starts_in_air(e: &Il2Entity) -> bool {
    e.property("StartType")
        .and_then(|v| v.trim().parse::<i32>().ok())
        .is_none_or(|v| PlaneStart::from_i32(v) == PlaneStart::Air)
}

/// The height a strike package flies at: its first airborne aircraft, or,
/// when every aircraft starts on the ground, its first waypoint.
pub fn strike_altitude_m(root: &Il2Entity) -> Option<f64> {
    let mut plane = None;
    let mut waypoint = None;
    root.for_each(&mut |e| {
        if plane.is_none() && e.block_type == "Plane" && plane_starts_in_air(e) {
            plane = ypos(e);
        }
        if waypoint.is_none() && e.block_type == "MCU_Waypoint" {
            waypoint = ypos(e);
        }
    });
    plane.or(waypoint)
}

/// Move a strike package up or down so it flies at `altitude_m`. Everything
/// airborne moves by the same amount, so escorts and stacked boxes keep
/// their spacing: air-started aircraft (never above their ceiling), the
/// waypoints, and the [`WP2_PROX`] above home, whose reach is worked out
/// again for the new height. Aircraft on the ground and the marks stay.
/// Returns false when nothing moved.
pub fn set_strike_altitude(root: &mut Il2Entity, altitude_m: f64) -> bool {
    let Some(now) = strike_altitude_m(root) else {
        return false;
    };
    let delta = altitude_m.max(STRIKE_MIN_ALTITUDE_M) - now;
    if delta.abs() < 0.5 {
        return false;
    }
    let moved = |y: f64| (y + delta).max(STRIKE_MIN_ALTITUDE_M);
    root.for_each_mut(&mut |e| {
        let Some(y) = ypos(e) else {
            return;
        };
        let to = match e.block_type.as_str() {
            "Plane" if plane_starts_in_air(e) => {
                let ceiling = e
                    .property("Script")
                    .map(|s| f64::from(crate::model_spec::ceiling_m(s.trim().trim_matches('"'))))
                    .unwrap_or(f64::MAX);
                moved(y).min(ceiling)
            }
            "MCU_Waypoint" => moved(y),
            "MCU_Proximity" if e.name().is_some_and(|n| n.starts_with(WP2_PROX)) => moved(y),
            _ => return,
        };
        e.set_property("YPos", format!("{to:.3}"));
    });
    let areas = home_prox_areas(root);
    root.for_each_mut(&mut |e| {
        if e.block_type != "MCU_Proximity" || !e.name().is_some_and(|n| n.starts_with(WP2_PROX)) {
            return;
        }
        let (Some(height), Some(area)) = (ypos(e), e.index.and_then(|id| areas.get(&id))) else {
            return;
        };
        e.set_property("Distance", format!("{:.0}", (area + 100.0).hypot(height)));
    });
    true
}

/// Put right every [`WP2_PROX`] in a saved group. Until 2026-12-16 it also
/// carried `PlaneCoalitions`, and any friendly aircraft near the lead ended
/// the strike and took its aircraft away. The distance was the waypoint's area
/// without the flight's height, so the mark on the ground was out of reach or
/// the circle around it too small. Returns how many changed.
pub fn repair_home_prox(root: &mut Il2Entity) -> usize {
    let mut fixed = 0usize;
    let bubble = home_prox_areas(root);
    root.for_each_mut(&mut |e| {
        if e.block_type != "MCU_Proximity"
            || e.objects.len() < 2
            || !e.name().is_some_and(|n| n.starts_with(WP2_PROX))
        {
            return;
        }
        let before = e.properties.len();
        e.properties.retain(|(key, _)| key != "PlaneCoalitions");
        let mut changed = e.properties.len() != before;
        let number = |key: &str| e.property(key).and_then(|v| v.trim().parse::<f64>().ok());
        if let (Some(reach), Some(height)) = (number("Distance"), number("YPos")) {
            let need = e
                .index
                .and_then(|id| bubble.get(&id))
                .map(|area| (area + 100.0).hypot(height));
            let wide = match need {
                Some(need) if reach < need - 1.0 => Some(need),
                None if reach < height => Some(reach.hypot(height)),
                _ => None,
            };
            if let Some(wide) = wide {
                e.set_property("Distance", format!("{wide:.0}"));
                changed = true;
            }
        }
        fixed += usize::from(changed);
    });
    fixed
}

struct PlaneSeat {
    index: i32,
    entity: Option<i32>,
    name: String,
    formation: i32,
    x: f64,
    z: f64,
    has_pos: bool,
}

/// Attack areas after the first, when there is more than one flight and more
/// than one AttackArea. Otherwise the group keeps a single target.
pub fn separable_flight_attacks(root: &Il2Entity) -> Vec<FlightAttack> {
    let planes = plane_seats(root);
    let flights = planes.iter().filter(|p| p.formation == 0).count();
    let mut areas = Vec::new();
    root.for_each(&mut |e| {
        if e.block_type == "MCU_CMD_AttackArea" && !is_engage_area(e) {
            areas.push(e.objects.clone());
        }
    });
    if flights < 2 || areas.len() < 2 {
        return Vec::new();
    }
    areas
        .into_iter()
        .enumerate()
        .skip(1)
        .map(|(ordinal, objects)| FlightAttack {
            ordinal,
            lead_name: attack_lead_name(&objects, &planes, ordinal),
        })
        .collect()
}

/// Move the listed AttackAreas (by tree-order ordinal) onto their own points.
/// Each is that flight's aim point: what the flight has on the old attack
/// point moves with it — its bomb-run waypoint, the Bombs Away trigger that
/// waypoint arms, and a Time on Target proximity with its mark. Otherwise a
/// heavy box flew its bomb run to the first target, bombed the aim point,
/// and its Bombs Away trigger never saw the bombs. The rest of the plan,
/// including the first AttackArea, stays where it is.
pub fn place_flight_attack_areas(group: &mut Il2Entity, aims: &[(usize, f64, f64)]) {
    if aims.is_empty() {
        return;
    }
    struct Node {
        block: String,
        objects: Vec<i32>,
        targets: Vec<i32>,
        at: Option<(f64, f64)>,
        link: Option<i32>,
    }
    let mut nodes: HashMap<i32, Node> = HashMap::new();
    let mut areas: Vec<i32> = Vec::new();
    group.for_each(&mut |e| {
        let Some(id) = e.index else {
            return;
        };
        if e.block_type == "MCU_CMD_AttackArea" && !is_engage_area(e) {
            areas.push(id);
        }
        nodes.insert(
            id,
            Node {
                block: e.block_type.clone(),
                objects: e.objects.clone(),
                targets: e.targets.clone(),
                at: e.pos_xz(),
                link: e.property("LinkTrId").and_then(|v| v.parse().ok()),
            },
        );
    });
    const SAME_POINT_M: f64 = 100.0;
    let mut moves: HashMap<i32, (f64, f64)> = HashMap::new();
    for &(ordinal, x, z) in aims {
        let Some(&area) = areas.get(ordinal) else {
            continue;
        };
        moves.insert(area, (x, z));
        let (Some(old), leads) = (nodes[&area].at, nodes[&area].objects.clone()) else {
            continue;
        };
        if leads.is_empty() {
            continue;
        }
        let near = |n: &Node| n.at.is_some_and(|p| horiz_m(p, old) < SAME_POINT_M);
        for (&id, n) in &nodes {
            if !near(n) || !n.objects.iter().any(|o| leads.contains(o)) {
                continue;
            }
            match n.block.as_str() {
                "MCU_Waypoint" => {
                    moves.insert(id, (x, z));
                    for t in &n.targets {
                        let Some(arm) = nodes.get(t).filter(|a| a.block == "MCU_Activate") else {
                            continue;
                        };
                        for o in &arm.objects {
                            if nodes
                                .get(o)
                                .is_some_and(|c| c.block == "MCU_TR_ComplexTrigger" && near(c))
                            {
                                moves.insert(*o, (x, z));
                            }
                        }
                    }
                }
                "MCU_Proximity" => {
                    moves.insert(id, (x, z));
                    for o in n.objects.iter().filter(|o| !leads.contains(o)) {
                        moves.insert(*o, (x, z));
                        for (&vid, v) in &nodes {
                            if v.link == Some(*o) {
                                moves.insert(vid, (x, z));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    group.for_each_mut(&mut |e| {
        if let Some((x, z)) = e.index.and_then(|id| moves.get(&id)) {
            e.set_property("XPos", format!("{x:.3}"));
            e.set_property("ZPos", format!("{z:.3}"));
        }
    });
    lengthen_flight_failsafes(group);
}

fn plane_seats(root: &Il2Entity) -> Vec<PlaneSeat> {
    let mut planes = Vec::new();
    root.for_each(&mut |e| {
        if e.block_type != "Plane" {
            return;
        }
        let Some(index) = e.index else {
            return;
        };
        let (x, z, has_pos) = match e.pos_xz() {
            Some((x, z)) => (x, z, true),
            None => (0.0, 0.0, false),
        };
        planes.push(PlaneSeat {
            index,
            entity: e.property("LinkTrId").and_then(|s| s.parse().ok()),
            name: e.name().unwrap_or("").to_string(),
            formation: e
                .property("NumberInFormation")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
            x,
            z,
            has_pos,
        });
    });
    planes
}

fn attack_lead_name(objects: &[i32], planes: &[PlaneSeat], ordinal: usize) -> String {
    let fallback = format!("Flight {}", ordinal + 1);
    let mut names = Vec::new();
    for id in objects {
        let Some(plane_i) = planes
            .iter()
            .position(|p| p.entity == Some(*id) || p.index == *id)
        else {
            continue;
        };
        let lead = lead_seat(planes, plane_i);
        let name = planes[lead].name.trim();
        if !name.is_empty() && !names.iter().any(|n: &String| n == name) {
            names.push(name.to_string());
        }
    }
    match names.as_slice() {
        [one] => one.clone(),
        _ => fallback,
    }
}

fn lead_seat(planes: &[PlaneSeat], plane_i: usize) -> usize {
    if planes[plane_i].formation == 0 {
        return plane_i;
    }
    let leads: Vec<usize> = planes
        .iter()
        .enumerate()
        .filter(|(_, p)| p.formation == 0)
        .map(|(i, _)| i)
        .collect();
    if leads.is_empty() {
        return plane_i;
    }
    if planes[plane_i].has_pos {
        let (x, z) = (planes[plane_i].x, planes[plane_i].z);
        leads
            .iter()
            .copied()
            .min_by(|&a, &b| {
                let da = (planes[a].x - x).hypot(planes[a].z - z);
                let db = (planes[b].x - x).hypot(planes[b].z - z);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(leads[0])
    } else {
        leads
            .iter()
            .copied()
            .filter(|&i| i < plane_i)
            .next_back()
            .unwrap_or(leads[0])
    }
}

const CAP_ABORTS: &[EntityEvent] = &[
    EntityEvent::OnPlaneBingoMainMG,
    EntityEvent::OnPlaneBingoFuel,
    EntityEvent::OnPlaneCriticalDamage,
    EntityEvent::OnPilotWounded,
];

/// Replace this aircraft lead's orders with a CAP diamond or a strike.
/// Wingmen of the lead get the same abort events. Strike also sets a bomb
/// or rocket payload on each aircraft in the flight that has one.
pub fn apply_mission_package(
    seats: &mut [TemplateSeat],
    seat: usize,
    package: MissionPackage,
    spacing_m: f32,
) -> Result<AppliedMission, String> {
    if seat >= seats.len() {
        return Err("select a unit.".into());
    }
    if !seats[seat].unit.is_air() {
        return Err("mission packages are for aircraft.".into());
    }
    if !receives_orders(seats, seat) {
        return Err("wingmen take no orders. Select the lead.".into());
    }
    let spacing = if spacing_m >= 500.0 {
        spacing_m
    } else {
        WAYPOINT_SPACING_M
    };
    let (rtb_north, rtb_east) = rtb_offset_m(seats[seat].country);
    let western = western_country(seats[seat].country);
    seats[seat].orders.clear();
    seats[seat].events.clear();
    let base = next_waypoint_number(seats).max(1);

    let mut detail = match package {
        MissionPackage::Cap => {
            seats[seat].orders = cap_orders(base, spacing, rtb_north, rtb_east);
            "Diamond patrol at low priority. RTB on bingo guns, bingo fuel, critical damage, or wounded.".into()
        }
        MissionPackage::Strike => {
            let script = seats[seat].unit.script.clone();
            seats[seat].orders = strike_orders(base, western, &script);
            force_strike_airstart(seats, seat);
            strike_arm(seats, seat)
        }
    };
    let mut unused = Vec::new();
    normalize_order_chain(&mut seats[seat].orders, &mut unused, 0);
    let rtb_i = seats[seat]
        .orders
        .iter()
        .rposition(|o| o.kind == OrderKind::GotoWaypoint)
        .unwrap_or(0);
    let kinds: &[EntityEvent] = match package {
        MissionPackage::Cap => CAP_ABORTS,
        MissionPackage::Strike => &[],
    };
    let mut hooks: Vec<EventHook> = kinds
        .iter()
        .copied()
        .map(|kind| EventHook {
            kind,
            then: EventThen::Order(rtb_i),
        })
        .collect();
    hooks.push(EventHook {
        kind: EntityEvent::OnKilled,
        then: EventThen::AllDestroyed,
    });
    let mut wingmen = 0usize;
    for i in flight_indexes(seats, seat) {
        if !seats[i].unit.is_air() {
            continue;
        }
        seats[i].events = hooks.clone();
        if i != seat {
            wingmen += 1;
        }
    }
    if wingmen > 0 && !kinds.is_empty() {
        detail.push_str(&format!(" {wingmen} wingmen use the same abort."));
    }
    if package == MissionPackage::Strike && is_heavy_bomber(&seats[seat].unit.script) {
        let flight = flight_planes(seats, seat).len();
        seats[seat].abort_losses = default_abort_losses(flight);
        detail.push_str(&format!(
            " Aborts when {} of {flight} are killed or damaged (change it on the lead).",
            seats[seat].abort_losses
        ));
    } else if package == MissionPackage::Strike {
        // Half the flight killed, as in the saved packages. One aircraft has
        // nothing left to abort with.
        let flight = flight_planes(seats, seat).len();
        seats[seat].abort_losses = if flight > 1 {
            default_abort_losses(flight)
        } else {
            0
        };
        seats[seat].abort_on_damage = false;
        if flight > 1 {
            detail.push_str(&format!(
                " Aborts when {} of {flight} are killed (change it on the lead).",
                seats[seat].abort_losses
            ));
        }
    }
    detail.push_str(
        " OnKilled on each attacker ticks ALL DESTROYED, which pulses MISSION END once when every attacker is gone.",
    );
    Ok(AppliedMission {
        label: package.label(),
        detail,
        disable_zone_out: package == MissionPackage::Strike,
    })
}

fn flight_indexes(seats: &[TemplateSeat], lead: usize) -> Vec<usize> {
    let mut out = vec![lead];
    for (i, seat) in seats.iter().enumerate() {
        if seat.role == FlightRole::Follows(lead) {
            out.push(i);
        }
    }
    out
}

/// South of the origin, east for NATO and west for DPRK. Same side as the
/// zone-out RTB, without a per-group stagger.
fn rtb_offset_m(country: i32) -> (f32, f32) {
    let east = if western_country(country) {
        2_000.0
    } else {
        -2_000.0
    };
    (-5_000.0, east)
}

fn placed_goto(
    waypoint: u32,
    priority: i32,
    north: f32,
    east: f32,
    loop_to: Option<u32>,
) -> OrderSpec {
    let mut spec = OrderSpec::default();
    spec.kind = OrderKind::GotoWaypoint;
    spec.waypoint = waypoint;
    spec.priority = priority;
    spec.wp_north_m = Some(north);
    spec.wp_east_m = Some(east);
    spec.loop_to = loop_to;
    spec
}

/// The CAP's formation: V-Form, the finger-four / inverted V the Korea list
/// starts with. Fighters fly it loose (`formation_density`).
pub const CAP_FORMATION: i32 = AIR_V_FORM;

fn cap_orders(base: u32, spacing: f32, rtb_north: f32, rtb_east: f32) -> Vec<OrderSpec> {
    let d = spacing;
    let form = OrderSpec {
        kind: OrderKind::Formation,
        formation_type: CAP_FORMATION,
        ..OrderSpec::default()
    };
    vec![
        form,
        placed_goto(base, 0, d, 0.0, None),
        placed_goto(base + 1, 0, 0.0, d, None),
        placed_goto(base + 2, 0, -d, 0.0, None),
        placed_goto(base + 3, 0, 0.0, -d, Some(base)),
        placed_goto(base + 4, 2, rtb_north, rtb_east, None),
    ]
}

/// The orders of **+ Mission › Strike**. A B-29 flies the heavy raid; every
/// other aircraft flies the light strike.
fn strike_orders(base: u32, western: bool, script: &str) -> Vec<OrderSpec> {
    if is_heavy_bomber(script) {
        heavy_strike_orders(base, western, script)
    } else {
        light_strike_orders(base, western, script)
    }
}

/// The recipe of the saved F-51D, Yak-9P and IL-10 packages: the IP, a
/// waypoint on the target whose Area starts the attack and the Time on Target
/// together, out when the flight has nothing left to drop (or fire) or the
/// time is up, Force Complete, a pause, re-form, home. No trigger over the
/// target is involved. The run is numbered after the home hop so WP 1 stays
/// the IP and WP 2 stays home, as in the heavy strike.
fn light_strike_orders(base: u32, western: bool, script: &str) -> Vec<OrderSpec> {
    let geo = strike_geometry(western, STRIKE_START_M);
    let form = OrderSpec {
        kind: OrderKind::Formation,
        // Fighters and attack aircraft fly Pairs, as in the saved packages.
        formation_type: match air_formation_id(script) {
            AIR_COLUMN_PAIRS | AIR_FLIGHTS_WEDGE => AIR_PAIRS,
            other => other,
        },
        ..OrderSpec::default()
    };
    let guns_only = payloads::strike_payload_id(script).is_none();
    let mut ip = placed_goto(base, 1, geo.ip_north, geo.ip_east, None);
    ip.wp_area_m = Some(LIGHT_WP_AREA_M);
    let mut run = placed_goto(base + 2, 1, 0.0, 0.0, None);
    run.wp_area_m = Some(LIGHT_RUN_AREA_M);
    // Units in the open. The Map changes this to Attack Ground for a bridge,
    // a dam, or an airbase the flight can bomb.
    let mut attack = OrderSpec {
        kind: OrderKind::AttackArea,
        priority: 1,
        time_s: LIGHT_ATTACK_S,
        attack_area: DEFAULT_ATTACK_AREA_M,
        ..OrderSpec::default()
    };
    attack.set_attack_area_target(AttackAreaTarget::GroundTargets);
    let tot = OrderSpec {
        kind: OrderKind::TimeOnTarget,
        time_s: if guns_only { STRIKE_TOT_S } else { LIGHT_TOT_S },
        bingo_exit: true,
        bingo_guns: guns_only,
        leg_failsafes: true,
        ..OrderSpec::default()
    };
    let break_off = OrderSpec {
        kind: OrderKind::ForceComplete,
        priority: 2,
        ..OrderSpec::default()
    };
    let pause = OrderSpec {
        kind: OrderKind::Timer,
        time_s: LIGHT_BREAK_S,
        ..OrderSpec::default()
    };
    let mut home = placed_goto(base + 1, 2, geo.start_north, geo.start_east, None);
    home.wp_area_m = Some(LIGHT_WP_AREA_M);
    let done = OrderSpec {
        kind: OrderKind::MissionComplete,
        ..OrderSpec::default()
    };
    vec![
        form.clone(),
        ip,
        run,
        attack,
        tot,
        break_off,
        pause,
        form,
        home,
        done,
    ]
}

/// The developers' B-29 raid with our IP kept: Combat box, the IP at least
/// 10 km out (Area 1000), a bomb-run waypoint over the target whose 10 km
/// Area starts a 1 km AttackArea for 10 min at medium priority, then Time on
/// Target from Bombs Away, Force Complete (high), a short pause and the
/// Combat box again (the break-off of the developers' IL-10 raid), and the
/// same egress (WP 2 at high priority, Mission Complete) as every strike. The bomb run is numbered after the
/// home hop so WP 1 stays the IP and WP 2 stays home.
fn heavy_strike_orders(base: u32, western: bool, script: &str) -> Vec<OrderSpec> {
    let geo = strike_geometry_ip(western, STRIKE_START_M, HEAVY_STRIKE_IP_M);
    let mut form = OrderSpec::default();
    form.kind = OrderKind::Formation;
    form.formation_type = air_formation_id(script);
    let mut ip = placed_goto(base, 1, geo.ip_north, geo.ip_east, None);
    ip.wp_area_m = Some(HEAVY_IP_AREA_M);
    let mut run = placed_goto(base + 2, 1, 0.0, 0.0, None);
    run.wp_area_m = Some(HEAVY_BOMB_RUN_AREA_M);
    let mut attack = OrderSpec::default();
    attack.kind = OrderKind::AttackArea;
    attack.priority = 1;
    attack.time_s = HEAVY_ATTACK_S;
    attack.attack_area = HEAVY_ATTACK_AREA_M;
    attack.set_attack_area_target(AttackAreaTarget::Ground);
    let mut tot = OrderSpec::default();
    tot.kind = OrderKind::TimeOnTarget;
    tot.time_s = HEAVY_BOMBS_AWAY_DELAY_S;
    tot.bombs_start = true;
    let mut break_off = OrderSpec::default();
    break_off.kind = OrderKind::ForceComplete;
    break_off.priority = 2;
    let mut pause = OrderSpec::default();
    pause.kind = OrderKind::Timer;
    pause.time_s = HEAVY_BREAK_S;
    let mut done = OrderSpec::default();
    done.kind = OrderKind::MissionComplete;
    let mut home = placed_goto(base + 1, 2, geo.start_north, geo.start_east, None);
    home.wp_area_m = Some(HEAVY_HOME_AREA_M);
    vec![
        form.clone(),
        ip,
        run,
        attack,
        tot,
        break_off,
        pause,
        form,
        home,
        done,
    ]
}

fn force_strike_airstart(seats: &mut [TemplateSeat], lead: usize) {
    let height = if is_heavy_bomber(&seats[lead].unit.script) {
        HEAVY_STRIKE_ALTITUDE_M
    } else {
        AIR_START_ALTITUDE_M
    };
    for i in flight_indexes(seats, lead) {
        if !seats[i].unit.is_air() {
            continue;
        }
        let ceiling = crate::model_spec::ceiling_m(&seats[i].unit.script);
        seats[i].altitude = height.min(ceiling).max(0.0);
        seats[i].start_type = PlaneStart::Air.as_i32();
    }
}

/// Aircraft in a lead's flight (the lead first), planes only.
pub fn flight_planes(seats: &[TemplateSeat], lead: usize) -> Vec<usize> {
    flight_indexes(seats, lead)
        .into_iter()
        .filter(|&i| seats[i].unit.is_air())
        .collect()
}

/// Half the flight, rounded up: the developers' raid aborts at 3 of 6.
pub fn default_abort_losses(flight_size: usize) -> u32 {
    flight_size.max(1).div_ceil(2) as u32
}

/// Is `lead` flying a strike package: a Time on Target started by the target
/// (proximity or Bombs Away), or by a waypoint with bounded legs? Those flights are kept in one piece on export.
pub fn is_strike_lead(seats: &[TemplateSeat], lead: usize) -> bool {
    let orders = &seats[lead].orders;
    seats[lead].unit.is_air()
        && orders.iter().any(|o| o.kind == OrderKind::AttackArea)
        && orders.iter().any(|o| o.kind == OrderKind::MissionComplete)
        && orders.iter().any(|o| {
            o.kind == OrderKind::TimeOnTarget
                && (o.proximity_start || o.bombs_start || o.leg_failsafes)
        })
}

/// Keep strike flights in one piece. Each wingman takes the lead's height
/// and start type, and every OnKilled → ALL DESTROYED hook the lead has (so
/// the flight, not the lead alone, ends the mission). A heavy strike's IP is
/// pushed out to [`HEAVY_STRIKE_IP_M`]. Returns how many seats changed.
pub fn sync_strike_flights(seats: &mut [TemplateSeat]) -> usize {
    let mut changed = 0usize;
    for lead in 0..seats.len() {
        if !receives_orders(seats, lead) || !is_strike_lead(seats, lead) {
            continue;
        }
        let src = seats[lead].clone();
        let wipe: Vec<EventHook> = src
            .events
            .iter()
            .filter(|h| h.then == EventThen::AllDestroyed)
            .copied()
            .collect();
        for i in flight_planes(seats, lead) {
            if i == lead {
                continue;
            }
            let mut touched = false;
            let ceiling = crate::model_spec::ceiling_m(&seats[i].unit.script);
            let alt = src.altitude.min(ceiling).max(0.0);
            if (seats[i].altitude - alt).abs() > 0.5 {
                seats[i].altitude = alt;
                touched = true;
            }
            if seats[i].start_type != src.start_type {
                seats[i].start_type = src.start_type;
                touched = true;
            }
            for hook in &wipe {
                if !seats[i].events.contains(hook) {
                    seats[i].events.push(*hook);
                    touched = true;
                }
            }
            if touched {
                changed += 1;
            }
        }
        if is_heavy_bomber(&src.unit.script) {
            let ip = seats[lead].orders.iter_mut().find(|o| {
                o.kind == OrderKind::GotoWaypoint
                    && o.priority < 2
                    && o.wp_north_m.is_some()
                    && o.wp_east_m.is_some()
            });
            if let Some(ip) = ip {
                let (n, e) = (ip.wp_north_m.unwrap_or(0.0), ip.wp_east_m.unwrap_or(0.0));
                let (cn, ce) =
                    ip_clear_of_target((f64::from(n), f64::from(e)), (0.0, 0.0), HEAVY_STRIKE_IP_M);
                if (cn - f64::from(n)).abs() > 0.5 || (ce - f64::from(e)).abs() > 0.5 {
                    ip.wp_north_m = Some(cn as f32);
                    ip.wp_east_m = Some(ce as f32);
                    changed += 1;
                }
            }
        }
    }
    changed
}

fn strike_arm(seats: &mut [TemplateSeat], lead: usize) -> String {
    let formation = seats[lead]
        .orders
        .iter()
        .find(|o| o.kind == OrderKind::Formation)
        .map_or(air_formation_id(&seats[lead].unit.script), |o| o.formation_type);
    let shape = formation_label(formation, UnitKind::Plane);
    let route = strike_route_sentence(seats, lead, &shape);
    let mut lead_summary = None;
    let mut missing = false;
    for i in flight_indexes(seats, lead) {
        if !seats[i].unit.is_air() {
            continue;
        }
        let script = seats[i].unit.script.clone();
        if let Some(id) = payloads::strike_payload_id(&script) {
            seats[i].payload_id = id;
            if i == lead {
                lead_summary = Some(payloads::payload_preview(&script, id));
            }
        } else if i == lead {
            missing = true;
        }
    }
    if let Some(summary) = lead_summary {
        format!("Loadout {summary}. {route}")
    } else if missing {
        format!("No bomb or rocket loadout for this aircraft; payload unchanged. {route}")
    } else {
        route
    }
}

fn strike_route_sentence(seats: &[TemplateSeat], lead: usize, shape: &str) -> String {
    if is_heavy_bomber(&seats[lead].unit.script) {
        return format!(
            "{shape}, every bomber at {HEAVY_STRIKE_ALTITUDE_M:.0} m. IP {:.0} km out (never closer). A bomb-run waypoint over the target (Area {:.0} km) starts a {HEAVY_ATTACK_AREA_M:.0} m AttackArea for {:.0} min at medium priority. Time on Target starts on Bombs Away: a Complex Trigger over the target armed by the bomb run, for this flight's country and bomber type dropping bombs; any bomber's BingoBombs and FAILSAFE TARGET also start it. {HEAVY_BOMBS_AWAY_DELAY_S:.0} s later Force Complete ends the attack; after {HEAVY_BREAK_S:.0} s the flight re-forms and goes to WP 2. A proximity at WP 2 ends the mission. FAILSAFE IP scrubs to WP 2 after twice the IP leg. Zone Out will not end the mission.",
            HEAVY_STRIKE_IP_M / 1000.0,
            HEAVY_BOMB_RUN_AREA_M / 1000.0,
            HEAVY_ATTACK_S / 60.0,
        );
    }
    let tot = seats[lead]
        .orders
        .iter()
        .find(|o| o.kind == OrderKind::TimeOnTarget);
    let minutes = tot.map_or(LIGHT_TOT_S, |o| o.time_s) / 60.0;
    let out_of = if tot.is_some_and(|o| o.bingo_guns) {
        "gun ammunition"
    } else {
        "bombs"
    };
    format!(
        "{shape}, IP {:.0} km. A waypoint on the target (Area {:.0} km) starts a {:.0} km AttackArea on ground targets and the Time on Target together. The flight leaves when every aircraft is out of {out_of} or lost, or after {minutes:.0} min: Force Complete, {LIGHT_BREAK_S:.0} s, re-form, WP 2. FAILSAFE IP sends it home if the attack has not started after twice the way out. FAILSAFE WP2 ends the mission after three times the leg home. Zone Out will not end the mission. Engage enemy aircraft is off; add it from + Event.",
        STRIKE_IP_M / 1000.0,
        LIGHT_RUN_AREA_M / 1000.0,
        DEFAULT_ATTACK_AREA_M / 1000.0,
    )
}

/// Where an entity event pulses: shared Force Complete, the flight wipe
/// counter, or an order in the chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventThen {
    ForceComplete,
    /// Ticks [`ALL_DESTROYED`]. The counter pulses MISSION END once, when
    /// every attacking aircraft with this Then is gone.
    AllDestroyed,
    Order(usize),
}

impl EventThen {
    pub fn label(self, orders: &[OrderSpec]) -> String {
        match self {
            EventThen::ForceComplete => "Force Complete".into(),
            EventThen::AllDestroyed => "All destroyed".into(),
            EventThen::Order(i) => orders
                .get(i)
                .map(|o| format!("{} {}", i + 1, o.kind.label()))
                .unwrap_or_else(|| format!("Order {}", i + 1)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventHook {
    pub kind: EntityEvent,
    pub then: EventThen,
}

impl EventHook {
    pub fn default_for(kind: UnitKind) -> Self {
        Self {
            kind: EntityEvent::default_for(kind),
            then: EventThen::ForceComplete,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightRole {
    Independent,
    Lead,
    Follows(usize),
}

/// IL-2 `StartType` for aircraft.
///
/// `0` air, `1` runway (engines running), `2` parking cold, `3` parking warm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaneStart {
    Air,
    Running,
    Cold,
    Warm,
}

impl PlaneStart {
    pub const GROUND: [PlaneStart; 3] = [Self::Running, Self::Warm, Self::Cold];

    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Running,
            2 => Self::Cold,
            3 => Self::Warm,
            _ => Self::Air,
        }
    }

    pub fn as_i32(self) -> i32 {
        match self {
            Self::Air => 0,
            Self::Running => 1,
            Self::Cold => 2,
            Self::Warm => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Air => "Airstart",
            Self::Running => "Running",
            Self::Warm => "Warm",
            Self::Cold => "Cold",
        }
    }

    /// Status line for the model preview.
    pub fn preview_status(self, altitude: f32) -> String {
        if altitude > 0.0 {
            format!("Airstart · {:.0} m", altitude)
        } else {
            match self {
                Self::Air | Self::Running => "Engine running".into(),
                Self::Warm => "Warm start".into(),
                Self::Cold => "Cold start".into(),
            }
        }
    }

    /// Airborne is always airstart. On the ground, Air becomes Running.
    pub fn stored_for_altitude(stored: i32, altitude: f32) -> i32 {
        if altitude > 0.0 {
            Self::Air.as_i32()
        } else {
            match Self::from_i32(stored) {
                Self::Air => Self::Running.as_i32(),
                other => other.as_i32(),
            }
        }
    }

    /// Value written on a Plane. Airborne always `0`; ground never writes air.
    pub fn written_for_altitude(stored: i32, altitude: f32) -> i32 {
        Self::stored_for_altitude(stored, altitude)
    }
}

/// Airstart height for every aircraft. Ground starts stay at 0 m.
pub const AIR_START_ALTITUDE_M: f32 = 1500.0;

#[derive(Clone, Debug)]
pub struct TemplateSeat {
    pub unit: CatalogUnit,
    /// Where this unit starts when it was moved by hand in the formation
    /// view, or kept from a loaded file whose placement fits no layout:
    /// (metres north, metres east) of the template origin, in the frame the
    /// Layout uses (a strike flight still turns toward its IP). None follows
    /// the Layout.
    pub custom_place: Option<(f32, f32)>,
    pub role: FlightRole,
    pub orders: Vec<OrderSpec>,
    pub events: Vec<EventHook>,
    pub country: i32,
    pub skill: i32,
    pub altitude: f32,
    pub number_in_formation: i32,
    /// When Lead: how many aircraft this flight uses in formation (1..=per_group).
    /// 0 means “use the global units-per-group value”.
    pub formation_count: u32,
    pub fuel: f32,
    pub payload_id: i32,
    /// IL-2 `ModMask` as a binary-looking decimal string (`1`, `11`, `10101`, …).
    pub mod_mask: String,
    pub vulnerable: bool,
    pub engageable: bool,
    pub limit_ammo: bool,
    pub ai_rtb: bool,
    pub start_type: i32,
    /// Selected carriage scripts, running order. Empty = locomotive only.
    pub carriages: Vec<String>,
    /// Strike lead: abort when this many of the flight are killed or
    /// damaged (emergency bomb drop, scrub the route, go home). 0 = off.
    pub abort_losses: u32,
    /// Abort counts OnDamaged as a loss as well as OnKilled.
    pub abort_on_damage: bool,
    /// Abort counts losses only while an enemy aircraft is this close to
    /// the lead (the IL-10 raid uses 2500 m, so flak losses do not abort).
    /// 0 = always.
    pub abort_enemy_m: f32,
    /// Strike lead: when an enemy aircraft comes this close to the lead,
    /// break off the ground attack and fight in the air for `engage_s`, then
    /// head home. 0 = off.
    pub engage_enemy_m: f32,
    /// Seconds of air combat before the flight heads home.
    pub engage_s: f32,
    /// Radius of the Attack Air area around the target during the fight.
    pub engage_area_m: f32,
    /// Engage: drop bombs and rockets first (`Engage Break` with
    /// EmergencyOrdnanceDrop), so the flight fights clean.
    pub engage_dump: bool,
    /// Engage only on the way in: the attack starting switches the watch
    /// off, and the Attack Air area reaches back over the IP and home.
    pub engage_route_only: bool,
    /// Engage Attack Air priority (0 Low, 1 Medium, 2 High). The developers'
    /// fighter patrols use Low.
    pub engage_priority: i32,
    /// Abort: emergency ordnance drop on the lead before turning home.
    pub abort_drop: bool,
    /// Abort: seconds from the abort to the Goto home.
    pub abort_rtb_s: f32,
}

impl TemplateSeat {
    pub fn new(unit: CatalogUnit) -> Self {
        let mut altitude = if unit.is_air() {
            prop_f32(&unit.object, "YPos", 0.0).max(0.0)
        } else {
            0.0
        };
        let country = prop_i32(&unit.object, "Country", 501);
        let skill = prop_i32(&unit.object, "AILevel", 2).clamp(0, 4);
        let number_in_formation = prop_i32(&unit.object, "NumberInFormation", 0);
        let fuel = prop_f32(&unit.object, "Fuel", 1.0).clamp(0.0, 1.0);
        let payload_id = prop_i32(&unit.object, "PayloadId", 0);
        let mod_mask = if payloads::empty_mod_mask(&unit.script) == 0 {
            payloads::default_mod_mask_str(&unit.script)
        } else {
            prop_mod_mask(&unit.object)
        };
        let vulnerable = prop_bool(&unit.object, "Vulnerable", true);
        let engageable = prop_bool(&unit.object, "Engageable", true);
        let limit_ammo = prop_bool(&unit.object, "LimitAmmo", true);
        // Off for every new aircraft, whatever its prototype says. See
        // `ground_ai_rtb`. A loaded one is on only where it was ticked here.
        let ai_rtb = false;
        let mut start_type =
            PlaneStart::stored_for_altitude(prop_i32(&unit.object, "StartType", 0), altitude);
        if unit.is_air() && altitude <= 0.0 {
            let ceiling = crate::model_spec::ceiling_m(&unit.script);
            altitude = AIR_START_ALTITUDE_M.min(ceiling).max(0.0);
            start_type = PlaneStart::Air.as_i32();
        }
        let carriages = if unit.is_train() {
            unit.default_carriages()
        } else {
            Vec::new()
        };
        Self {
            country,
            skill,
            altitude,
            number_in_formation,
            formation_count: 0,
            fuel,
            payload_id,
            mod_mask,
            vulnerable,
            engageable,
            limit_ammo,
            ai_rtb,
            start_type,
            carriages,
            abort_losses: 0,
            custom_place: None,
            abort_on_damage: true,
            abort_enemy_m: 0.0,
            engage_enemy_m: 0.0,
            engage_s: DEFAULT_ENGAGE_S,
            engage_area_m: DEFAULT_ENGAGE_AREA_M,
            engage_dump: false,
            engage_route_only: false,
            engage_priority: 1,
            abort_drop: true,
            abort_rtb_s: ABORT_RTB_DELAY_S,
            unit,
            role: FlightRole::Independent,
            orders: Vec::new(),
            events: Vec::new(),
        }
    }
}

/// Last seat marked Lead, if any. New units follow this seat.
pub fn last_lead_index(seats: &[TemplateSeat]) -> Option<usize> {
    seats
        .iter()
        .enumerate()
        .rev()
        .find(|(_, s)| s.role == FlightRole::Lead)
        .map(|(i, _)| i)
}

/// Copy country / skill / fuel / flags from `from` onto every other seat.
/// Payload and modifications copy only onto the same model (same script).
/// Role, model, orders, and formation index are left alone.
pub fn copy_seat_attributes(seats: &mut [TemplateSeat], from: usize) {
    if from >= seats.len() {
        return;
    }
    let src = seats[from].clone();
    for (i, seat) in seats.iter_mut().enumerate() {
        if i == from {
            continue;
        }
        seat.country = src.country;
        seat.skill = src.skill;
        seat.fuel = src.fuel;
        seat.vulnerable = src.vulnerable;
        seat.engageable = src.engageable;
        seat.limit_ammo = src.limit_ammo;
        seat.ai_rtb = src.ai_rtb;
        seat.start_type = src.start_type;
        if same_unit_model(&src.unit, &seat.unit) {
            seat.payload_id = src.payload_id;
            seat.mod_mask = src.mod_mask.clone();
        }
        if src.unit.is_air() && seat.unit.is_air() {
            // Never above the receiving plane's own service ceiling.
            seat.altitude = src
                .altitude
                .min(crate::model_spec::ceiling_m(&seat.unit.script));
        }
        if seat.unit.is_air() {
            seat.start_type = PlaneStart::stored_for_altitude(seat.start_type, seat.altitude);
        }
    }
}

/// Append a unit. Each unit keeps its own country (nation) from the catalog.
/// Skill / fuel flags are copied from the last seat and altitude from the last
/// plane (new planes sit near that height). Payload and modifications are
/// inherited from the last seat of the same model.
/// If a Lead is already set, the new unit follows it and `#` in formation
/// is numbered 1, 2, 3, …
pub fn append_seat(seats: &mut Vec<TemplateSeat>, unit: CatalogUnit, per_group: u32) {
    let index = seats.len();
    let last_plane_alt = seats
        .iter()
        .rev()
        .find(|s| s.unit.is_air())
        .map(|s| s.altitude);
    let follow_lead = last_lead_index(seats);
    let same_model = seats
        .iter()
        .rev()
        .find(|s| same_unit_model(&s.unit, &unit))
        .cloned();
    let prev = seats.last().cloned();
    let mut seat = TemplateSeat::new(unit);
    if let Some(p) = prev {
        // Keep the unit's own country from the catalog (its own nation).
        seat.skill = p.skill;
        seat.fuel = p.fuel;
        seat.vulnerable = p.vulnerable;
        seat.engageable = p.engageable;
        seat.limit_ammo = p.limit_ammo;
        seat.ai_rtb = p.ai_rtb;
        seat.start_type = p.start_type;
    }
    if let Some(p) = same_model {
        seat.payload_id = p.payload_id;
        seat.mod_mask = p.mod_mask.clone();
    }
    if seat.unit.is_air() {
        if let Some(alt) = last_plane_alt {
            seat.altitude = alt;
        }
        seat.start_type = PlaneStart::stored_for_altitude(seat.start_type, seat.altitude);
    } else {
        seat.altitude = 0.0;
    }
    let per = per_group.max(1);
    if let Some(lead) = follow_lead {
        seat.role = FlightRole::Follows(lead);
        seats.push(seat);
        let n = 1 + seats
            .iter()
            .filter(|s| s.role == FlightRole::Follows(lead))
            .count() as u32;
        apply_formation_numbers(seats, lead, n.max(1));
    } else {
        seat.number_in_formation = (index as u32 % per) as i32;
        seats.push(seat);
    }
}

/// Swap the model on an existing seat. Payload / mods reset; country, skill,
/// altitude, and start type stay. Same-kind swaps only (Planes stay Planes).
pub fn replace_seat_unit(seat: &mut TemplateSeat, unit: CatalogUnit) {
    let was_train = seat.unit.is_train();
    seat.unit = unit;
    if seat.unit.is_train() {
        seat.carriages = seat.unit.default_carriages();
    } else if was_train {
        seat.carriages.clear();
    }
    seat.payload_id = 0;
    seat.mod_mask = payloads::default_mod_mask_str(&seat.unit.script);
    if !seat.unit.is_air() {
        seat.altitude = 0.0;
    } else {
        seat.start_type = PlaneStart::stored_for_altitude(seat.start_type, seat.altitude);
    }
}

/// Apply a start choice on one plane. Airstart from the ground uses
/// [`AIR_START_ALTITUDE_M`], the same height for every aircraft, capped at
/// that plane's ceiling. An airstart that already has a height keeps it.
/// A ground start clears altitude. Ground units are left alone.
pub fn apply_plane_start(seat: &mut TemplateSeat, start: PlaneStart) {
    if !seat.unit.is_air() {
        return;
    }
    match start {
        PlaneStart::Air => {
            if seat.altitude <= 0.0 {
                let ceiling = crate::model_spec::ceiling_m(&seat.unit.script);
                seat.altitude = AIR_START_ALTITUDE_M.min(ceiling).max(0.0);
            }
            seat.start_type = PlaneStart::Air.as_i32();
        }
        ground => {
            seat.altitude = 0.0;
            seat.start_type = ground.as_i32();
        }
    }
}

/// Path waypoint `Area` in metres: 300 for any aircraft, 100 for ground-only.
pub fn waypoint_area_m(seats: &[TemplateSeat]) -> &'static str {
    if seats.iter().any(|s| s.unit.is_air()) {
        PLANE_WAYPOINT_AREA_M
    } else {
        GROUND_WAYPOINT_AREA_M
    }
}

fn prop_i32(obj: &Il2Entity, key: &str, default: i32) -> i32 {
    obj.property(key)
        .and_then(|s| s.trim_matches('"').parse().ok())
        .unwrap_or(default)
}

fn prop_f32(obj: &Il2Entity, key: &str, default: f32) -> f32 {
    obj.property(key)
        .and_then(|s| s.trim_matches('"').parse().ok())
        .unwrap_or(default)
}

fn prop_bool(obj: &Il2Entity, key: &str, default: bool) -> bool {
    match obj.property(key) {
        Some("0") => false,
        Some("1") => true,
        _ => default,
    }
}

fn prop_mod_mask(obj: &Il2Entity) -> String {
    obj.property("ModMask")
        .map(|s| s.trim_matches('"').trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "1".into())
}

fn same_unit_model(a: &CatalogUnit, b: &CatalogUnit) -> bool {
    script_type_id(&a.script).eq_ignore_ascii_case(script_type_id(&b.script))
}

/// Number every flight in seat order: the seat a flight follows is 0 and its
/// wingmen are 1, 2, 3 … in the order they are listed.
///
/// The plane's name, tail code and NumberInFormation all come from this
/// number, and the layout places seats in list order. Numbers picked up
/// along the way (Follows clicked in some other order, a duplicated
/// wingman, a removed seat, a capped In formation count, a file with a
/// repeated slot) could repeat one: two "Red 19"s sharing slot 8 in a
/// 16-ship B-29 box, with slot 15 never used. Generate renumbers first.
pub fn renumber_flights(seats: &mut [TemplateSeat]) {
    let len = seats.len();
    let mut next: std::collections::HashMap<usize, i32> = std::collections::HashMap::new();
    for (i, seat) in seats.iter_mut().enumerate() {
        if let FlightRole::Follows(lead) = seat.role
            && lead < len
            && lead != i
        {
            let n = next.entry(lead).or_insert(1);
            seat.number_in_formation = *n;
            *n += 1;
        }
    }
    for (i, seat) in seats.iter_mut().enumerate() {
        if seat.role == FlightRole::Lead || next.contains_key(&i) {
            seat.number_in_formation = 0;
        }
    }
}

/// True when two seats of one flight (a lead and the seats that follow it)
/// carry the same formation number.
pub fn flights_repeat_a_slot(seats: &[TemplateSeat]) -> bool {
    let mut seen = std::collections::HashSet::new();
    for (i, seat) in seats.iter().enumerate() {
        let flight = match seat.role {
            FlightRole::Follows(lead) => lead,
            FlightRole::Lead => i,
            _ => continue,
        };
        if !seen.insert((flight, seat.number_in_formation)) {
            return true;
        }
    }
    false
}

/// Assign NumberInFormation for a lead and its followers: 0, 1, 2, …
pub fn apply_formation_numbers(seats: &mut [TemplateSeat], lead: usize, count: u32) {
    let n = count.max(1);
    if let Some(seat) = seats.get_mut(lead) {
        seat.formation_count = n;
        seat.number_in_formation = 0;
    }
    let mut next = 1i32;
    for (i, seat) in seats.iter_mut().enumerate() {
        if i != lead && seat.role == FlightRole::Follows(lead) {
            seat.number_in_formation = next.min(n.saturating_sub(1) as i32);
            next += 1;
        }
    }
}

pub fn remap_seat_index(slot: &mut Option<usize>, removed: usize) {
    match *slot {
        Some(t) if t == removed => *slot = None,
        Some(t) if t > removed => *slot = Some(t - 1),
        _ => {}
    }
}

pub fn remap_index_vec(ids: &mut Vec<usize>, removed: usize) {
    ids.retain(|&i| i != removed);
    for i in ids.iter_mut() {
        if *i > removed {
            *i -= 1;
        }
    }
}

fn swap_index(i: usize, a: usize, b: usize) -> usize {
    if i == a {
        b
    } else if i == b {
        a
    } else {
        i
    }
}

fn swap_opt_index(slot: &mut Option<usize>, a: usize, b: usize) {
    if let Some(i) = slot {
        *i = swap_index(*i, a, b);
    }
}

fn swap_index_vec(ids: &mut [usize], a: usize, b: usize) {
    for i in ids.iter_mut() {
        *i = swap_index(*i, a, b);
    }
}

/// Move seat `index` one place (`dir` = -1 up, +1 down). Remaps Follows,
/// Cover, Attack, and Also-apply indexes. Returns the new index.
pub fn move_seat(seats: &mut Vec<TemplateSeat>, index: usize, dir: i32) -> Option<usize> {
    let dest = index as i32 + dir;
    if dest < 0 || (dest as usize) >= seats.len() {
        return None;
    }
    let dest = dest as usize;
    seats.swap(index, dest);
    for seat in seats.iter_mut() {
        seat.role = match seat.role {
            FlightRole::Follows(t) => FlightRole::Follows(swap_index(t, index, dest)),
            other => other,
        };
        for order in &mut seat.orders {
            swap_opt_index(&mut order.cover_lead, index, dest);
            swap_opt_index(&mut order.attack_seat, index, dest);
            swap_index_vec(&mut order.shared_with, index, dest);
        }
    }
    Some(dest)
}

fn order_scripts<'a>(seats: &'a [TemplateSeat], owner: usize, order: usize) -> Vec<&'a str> {
    let Some(ord) = seats.get(owner).and_then(|s| s.orders.get(order)) else {
        return Vec::new();
    };
    let mut scripts = vec![seats[owner].unit.script.as_str()];
    for &i in &ord.shared_with {
        if let Some(s) = seats.get(i) {
            scripts.push(s.unit.script.as_str());
        }
    }
    scripts
}

/// Set AttackArea radius from the assigned units' known system ranges.
pub fn apply_suggested_attack_area(seats: &mut [TemplateSeat], owner: usize, order: usize) {
    if seats
        .get(owner)
        .and_then(|s| s.orders.get(order))
        .is_none_or(|o| o.kind != OrderKind::AttackArea)
    {
        return;
    }
    let scripts: Vec<String> = {
        let mut out = vec![seats[owner].unit.script.clone()];
        for &i in &seats[owner].orders[order].shared_with {
            if let Some(s) = seats.get(i) {
                out.push(s.unit.script.clone());
            }
        }
        out
    };
    seats[owner].orders[order].attack_area = weapon_range::suggested_attack_area_m(
        scripts.iter().map(|s| s.as_str()),
        DEFAULT_ATTACK_AREA_M,
    );
}

/// Refresh AttackArea radii that include `si` (owner or Also-apply).
pub fn refresh_attack_areas_for_seat(seats: &mut [TemplateSeat], si: usize) {
    let mut jobs = Vec::new();
    for (owner, seat) in seats.iter().enumerate() {
        for (oi, order) in seat.orders.iter().enumerate() {
            if order.kind == OrderKind::AttackArea
                && (owner == si || order.shared_with.contains(&si))
            {
                jobs.push((owner, oi));
            }
        }
    }
    for (owner, oi) in jobs {
        apply_suggested_attack_area(seats, owner, oi);
    }
}

/// Shortest known weapon range of units assigned to this AttackArea.
pub fn attack_area_range_limit(seats: &[TemplateSeat], owner: usize, order: usize) -> Option<f64> {
    weapon_range::shortest_range_m(order_scripts(seats, owner, order))
}

/// Index where a new Time on Target joins the last Attack / AttackArea,
/// after that command's report and any Time on Target already stacked there.
fn time_on_target_insert_at(orders: &[OrderSpec]) -> usize {
    let Some(attack_at) = orders
        .iter()
        .rposition(|o| matches!(o.kind, OrderKind::Attack | OrderKind::AttackArea))
    else {
        return orders.len();
    };
    let mut at = attack_at + 1;
    if orders.get(at).is_some_and(|o| {
        o.kind.is_report() && o.kind.report_follows() == Some(orders[attack_at].kind)
    }) {
        at += 1;
    }
    while orders
        .get(at)
        .is_some_and(|o| o.kind == OrderKind::TimeOnTarget)
    {
        at += 1;
    }
    at
}

/// Append an order. Time on Target joins the last attack so the waypoint
/// pulses it in parallel, instead of landing after Mission Complete with
/// nothing linked. Event indexes past the insert move with it.
pub fn append_tree_order(
    orders: &mut Vec<OrderSpec>,
    events: &mut [EventHook],
    spec: OrderSpec,
) -> usize {
    let at = if spec.kind == OrderKind::TimeOnTarget {
        time_on_target_insert_at(orders)
    } else {
        orders.len()
    };
    if at >= orders.len() {
        orders.push(spec);
        return orders.len() - 1;
    }
    for hook in events {
        if let EventThen::Order(i) = hook.then {
            if i >= at {
                hook.then = EventThen::Order(i + 1);
            }
        }
    }
    orders.insert(at, spec);
    at
}

pub fn remap_event_then(then: &mut EventThen, removed: usize) {
    match *then {
        EventThen::Order(i) if i == removed => *then = EventThen::ForceComplete,
        EventThen::Order(i) if i > removed => *then = EventThen::Order(i - 1),
        _ => {}
    }
}

/// OnSpawned first; attack / takeoff / land reports sit after the matching command.
/// Remaps event order indexes. Returns the new index of the order that was at `keep`.
pub fn normalize_order_chain(
    orders: &mut Vec<OrderSpec>,
    events: &mut [EventHook],
    keep: usize,
) -> usize {
    let n = orders.len();
    if n == 0 {
        return 0;
    }
    let keep = keep.min(n - 1);
    let tagged: Vec<(usize, OrderSpec)> = orders.drain(..).enumerate().collect();
    let mut spawned = Vec::new();
    let mut commands = Vec::new();
    let mut reports = Vec::new();
    for (i, o) in tagged {
        if o.kind == OrderKind::OnSpawned {
            spawned.push((i, o));
        } else if o.kind.is_report() {
            reports.push((i, o));
        } else {
            commands.push((i, o));
        }
    }
    let mut out: Vec<(usize, OrderSpec)> = spawned;
    let mut used = vec![false; reports.len()];
    for (ci, cmd) in commands {
        let follows = cmd.kind;
        out.push((ci, cmd));
        for (ri, (orig, rep)) in reports.iter().enumerate() {
            if used[ri] {
                continue;
            }
            if rep.kind.report_follows() == Some(follows) {
                used[ri] = true;
                out.push((*orig, rep.clone()));
            }
        }
    }
    for (ri, (orig, rep)) in reports.iter().enumerate() {
        if !used[ri] {
            out.push((*orig, rep.clone()));
        }
    }
    let mut mapping = vec![0usize; n];
    for (new_i, (old_i, _)) in out.iter().enumerate() {
        mapping[*old_i] = new_i;
    }
    for hook in events {
        if let EventThen::Order(i) = hook.then {
            hook.then = EventThen::Order(mapping.get(i).copied().unwrap_or(i));
        }
    }
    let new_keep = mapping[keep];
    *orders = out.into_iter().map(|(_, o)| o).collect();
    new_keep
}

/// One hop for the order tree: a command plus its following report and TOT.
fn take_order_hop(orders: &[OrderSpec], i: &mut usize) -> Vec<usize> {
    if orders[*i].kind.is_wp_parallel() {
        let mut col = vec![*i];
        *i += 1;
        while *i < orders.len() {
            let k = orders[*i].kind;
            if k.is_wp_parallel() || k.is_report() {
                col.push(*i);
                *i += 1;
                continue;
            }
            break;
        }
        return col;
    }
    let mut col = vec![*i];
    *i += 1;
    if *i < orders.len() {
        if let Some(follows) = orders[*i].kind.report_follows() {
            if orders[col[0]].kind == follows {
                col.push(*i);
                *i += 1;
            }
        }
    }
    // TOT belongs with this hop unless an Attack cluster follows (then TOT
    // stacks with the attack instead).
    if *i < orders.len() && orders[*i].kind == OrderKind::TimeOnTarget {
        let attack_next = *i + 1 < orders.len()
            && matches!(
                orders[*i + 1].kind,
                OrderKind::Attack | OrderKind::AttackArea
            );
        if !attack_next {
            col.push(*i);
            *i += 1;
        }
    }
    col
}

fn is_column_spine(kind: OrderKind) -> bool {
    kind == OrderKind::OnSpawned || (kind != OrderKind::TimeOnTarget && !kind.is_report())
}

/// Columns of the order tree. Sequential hops stay in line; Attack / AttackArea
/// / Time on Target that sit together are stacked as a parallel branch. A TOT
/// that follows a waypoint (or other hop) with no attack sits in that hop's
/// column. OnSpawned is its own column — it really does fire before the next
/// command. Other reports still attach to the hop they wait on.
pub fn order_tree_columns(orders: &[OrderSpec]) -> Vec<Vec<usize>> {
    let mut cols = Vec::new();
    let mut i = 0;
    while i < orders.len() {
        if orders[i].kind == OrderKind::OnSpawned {
            let start = i;
            while i < orders.len() && orders[i].kind == OrderKind::OnSpawned {
                i += 1;
            }
            cols.push((start..i).collect());
            continue;
        }
        if orders[i].kind.is_report() {
            let start = i;
            while i < orders.len() && orders[i].kind.is_report() {
                i += 1;
            }
            let reports: Vec<usize> = (start..i).collect();
            if i < orders.len() {
                let mut col = take_order_hop(orders, &mut i);
                let mut merged = reports;
                merged.append(&mut col);
                cols.push(merged);
            } else if let Some(prev) = cols.last_mut() {
                prev.extend(reports);
            } else {
                cols.push(reports);
            }
            continue;
        }
        cols.push(take_order_hop(orders, &mut i));
    }
    cols
}

fn flatten_columns(cols: &[Vec<usize>]) -> Vec<usize> {
    cols.iter().flat_map(|c| c.iter().copied()).collect()
}

fn reorder_orders(
    orders: &mut Vec<OrderSpec>,
    events: &mut [EventHook],
    seq: &[usize],
    keep: usize,
) -> usize {
    let mut mapping = vec![0usize; orders.len()];
    for (new_i, &old_i) in seq.iter().enumerate() {
        mapping[old_i] = new_i;
    }
    for hook in events {
        if let EventThen::Order(i) = hook.then {
            hook.then = EventThen::Order(mapping.get(i).copied().unwrap_or(i));
        }
    }
    let new_keep = mapping.get(keep).copied().unwrap_or(0);
    let old = std::mem::take(orders);
    *orders = seq.iter().map(|&i| old[i].clone()).collect();
    new_keep
}

/// True when `oi` can move one visual column left (`dir < 0`) or right.
pub fn tree_order_can_shift(orders: &[OrderSpec], oi: usize, dir: i32) -> bool {
    let mut trial = orders.to_vec();
    shift_tree_order(&mut trial, &mut [], oi, dir).is_some()
}

/// Move one order one visual column. A command that is the only spine in its
/// column takes the report and Time on Target stacked on it. A stacked report
/// or Time on Target moves onto the neighboring column by itself. Event
/// targets follow the order they point at. Returns the order's new index.
pub fn shift_tree_order(
    orders: &mut Vec<OrderSpec>,
    events: &mut [EventHook],
    oi: usize,
    dir: i32,
) -> Option<usize> {
    let dir = dir.signum();
    if dir == 0 || oi >= orders.len() {
        return None;
    }
    let mut cols = order_tree_columns(orders);
    let ci = cols.iter().position(|c| c.contains(&oi))?;
    let spines = cols[ci]
        .iter()
        .filter(|i| is_column_spine(orders[**i].kind))
        .count();
    let only_spine = spines == 1 && is_column_spine(orders[oi].kind);
    if only_spine {
        let ti = ci as i32 + dir;
        if ti < 0 || ti as usize >= cols.len() {
            return None;
        }
        cols.swap(ci, ti as usize);
    } else {
        let ti = ci as i32 + dir;
        if ti < 0 || ti as usize >= cols.len() {
            return None;
        }
        let mut ti = ti as usize;
        cols[ci].retain(|i| *i != oi);
        if cols[ci].is_empty() {
            cols.remove(ci);
            if dir < 0 {
                ti -= 1;
            } else {
                ti = ci;
            }
        }
        if dir > 0 {
            cols[ti].push(oi);
        } else {
            cols[ti].insert(0, oi);
        }
    }
    let seq = flatten_columns(&cols);
    let trial: Vec<OrderSpec> = seq.iter().map(|&i| orders[i].clone()).collect();
    let new_oi = seq.iter().position(|&i| i == oi)?;
    let after = order_tree_columns(&trial)
        .iter()
        .position(|c| c.contains(&new_oi))?;
    if after == ci {
        return None;
    }
    Some(reorder_orders(orders, events, &seq, oi))
}

/// One cell in the order tree: an order, or an event hooked to that column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderTreeNode {
    Order(usize),
    Event(usize),
    /// What starts the Time on Target at this order index when it is not
    /// the waypoint: the proximity over the target, or Bombs Away. Drawn
    /// above that Time on Target; [`insert_trigger_nodes`] places it.
    Trigger(usize),
    /// The leave-early exit of the Time on Target at this order index
    /// (every aircraft out of bombs or lost), drawn under it.
    Exit(usize),
}

/// What starts a strike's Time on Target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TotStart {
    /// The waypoint before the attack, together with the attack.
    Waypoint,
    /// A proximity between the lead and a fake object over the target.
    Proximity,
    /// `Bombs Away`: the flight's own bombers dropping bombs over the target
    /// (Complex Trigger), any bomber's BingoBombs, or FAILSAFE TARGET.
    BombsAway,
}

impl TotStart {
    pub const ALL: [TotStart; 3] = [TotStart::Waypoint, TotStart::Proximity, TotStart::BombsAway];

    pub fn label(self) -> &'static str {
        match self {
            TotStart::Waypoint => "Waypoint arrival",
            TotStart::Proximity => "Proximity over target",
            TotStart::BombsAway => "Bombs Away",
        }
    }

    pub fn of(order: &OrderSpec) -> Self {
        if order.bombs_start {
            TotStart::BombsAway
        } else if order.proximity_start {
            TotStart::Proximity
        } else {
            TotStart::Waypoint
        }
    }

    /// Set the start on a Time on Target. Bombs Away also shortens a long
    /// timer to [`HEAVY_BOMBS_AWAY_DELAY_S`]: after Bombs Away the timer is
    /// only the pause before the turn for home.
    pub fn apply(self, order: &mut OrderSpec) {
        order.proximity_start = self == TotStart::Proximity;
        order.bombs_start = self == TotStart::BombsAway;
        if self == TotStart::BombsAway && order.time_s > 60.0 {
            order.time_s = HEAVY_BOMBS_AWAY_DELAY_S;
        }
    }
}

/// Put a [`OrderTreeNode::Trigger`] right above each Time on Target that a
/// proximity or Bombs Away starts, and an [`OrderTreeNode::Exit`] right under
/// each one that leaves early when the flight is out of bombs.
pub fn insert_trigger_nodes(columns: &mut [Vec<OrderTreeNode>], orders: &[OrderSpec]) {
    for col in columns.iter_mut() {
        let mut i = 0;
        while i < col.len() {
            if let OrderTreeNode::Order(oi) = col[i]
                && let Some(o) = orders.get(oi).filter(|o| o.kind == OrderKind::TimeOnTarget)
            {
                if TotStart::of(o) != TotStart::Waypoint {
                    col.insert(i, OrderTreeNode::Trigger(oi));
                    i += 1;
                }
                if o.bingo_exit {
                    col.insert(i + 1, OrderTreeNode::Exit(oi));
                    i += 1;
                }
            }
            i += 1;
        }
    }
}

/// A lead whose orders run Goto → AttackArea → Time on Target → Goto home
/// with Mission Complete, whatever starts the Time on Target. Abort on
/// losses and leaving early when out of bombs need that route.
pub fn is_attack_route_lead(seats: &[TemplateSeat], lead: usize) -> bool {
    seats.get(lead).is_some_and(|s| s.unit.is_air())
        && seats[lead].orders.iter().enumerate().any(|(i, o)| {
            o.kind == OrderKind::TimeOnTarget && tot_trigger_ready(&seats[lead].orders, i)
        })
}

/// Can generate wire a proximity / Bombs Away start for the Time on Target
/// at `tot`? It needs a Goto before the attack (IP; a heavy strike may add
/// the bomb-run Goto), an AttackArea, this Time on Target after it with no
/// Goto between, a Goto home after it, and Mission Complete.
pub fn tot_trigger_ready(orders: &[OrderSpec], tot: usize) -> bool {
    if orders
        .get(tot)
        .is_none_or(|o| o.kind != OrderKind::TimeOnTarget)
    {
        return false;
    }
    let Some(attack) = orders[..tot]
        .iter()
        .rposition(|o| o.kind == OrderKind::AttackArea)
    else {
        return false;
    };
    let goto = |o: &OrderSpec| o.kind == OrderKind::GotoWaypoint;
    !orders[attack + 1..tot].iter().any(goto)
        && orders[..attack].iter().any(goto)
        && orders[tot + 1..].iter().any(goto)
        && orders.iter().any(|o| o.kind == OrderKind::MissionComplete)
}

/// Short name of the bombers a Bombs Away trigger listens for, e.g. "B-29".
pub fn bombs_away_types(seats: &[TemplateSeat], lead: usize) -> String {
    let mut names: Vec<String> = Vec::new();
    for i in flight_planes(seats, lead) {
        let script = &seats[i].unit.script;
        let name = crate::model_spec::spec_for(script)
            .map(|s| s.label.to_string())
            .unwrap_or_else(|| crate::model_spec::script_id(script));
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

fn is_stack_satellite(kind: OrderKind) -> bool {
    kind == OrderKind::TimeOnTarget
}

fn column_has_order(col: &[OrderTreeNode], oi: usize) -> bool {
    col.iter()
        .any(|n| matches!(n, OrderTreeNode::Order(i) if *i == oi))
}

/// Visual columns: events above reports above the spine hop, then TOT below.
/// Events that pulse an order sit on the previous hop (OnPlaneTookOff over
/// Take Off, OnBingoBombs over AttackArea). Reports that wait on a command
/// sit on that hop (OnTookOff over Take Off). Force Complete events sit in a
/// trailing column.
pub fn order_tree_layout(orders: &[OrderSpec], events: &[EventHook]) -> Vec<Vec<OrderTreeNode>> {
    let cols = order_tree_columns(orders);
    let mut laid: Vec<Vec<OrderTreeNode>> = cols
        .iter()
        .map(|col| {
            let mut reports = Vec::new();
            let mut primary = Vec::new();
            let mut stacked = Vec::new();
            for &i in col {
                if orders[i].kind == OrderKind::OnSpawned {
                    // Spine row, left of the first command — not stacked on it.
                    primary.push(OrderTreeNode::Order(i));
                } else if orders[i].kind.is_report() {
                    reports.push(OrderTreeNode::Order(i));
                } else if is_stack_satellite(orders[i].kind) {
                    stacked.push(OrderTreeNode::Order(i));
                } else {
                    primary.push(OrderTreeNode::Order(i));
                }
            }
            let mut out = reports;
            out.append(&mut primary);
            out.append(&mut stacked);
            out
        })
        .collect();

    let mut placed = vec![false; events.len()];
    for (ei, hook) in events.iter().enumerate() {
        let EventThen::Order(oi) = hook.then else {
            continue;
        };
        let Some(ci) = laid.iter().position(|col| column_has_order(col, oi)) else {
            continue;
        };
        let host = if ci > 0 { ci - 1 } else { ci };
        let at = laid[host]
            .iter()
            .position(|n| match n {
                OrderTreeNode::Order(i) => !is_stack_satellite(orders[*i].kind),
                OrderTreeNode::Event(_) | OrderTreeNode::Trigger(_) | OrderTreeNode::Exit(_) => {
                    false
                }
            })
            .unwrap_or(0);
        laid[host].insert(at, OrderTreeNode::Event(ei));
        placed[ei] = true;
    }
    let trailing: Vec<_> = events
        .iter()
        .enumerate()
        .filter(|(ei, _)| !placed[*ei])
        .map(|(ei, _)| OrderTreeNode::Event(ei))
        .collect();
    if !trailing.is_empty() {
        laid.push(trailing);
    }
    for col in &mut laid {
        sort_events_longest_first(col, events);
        sort_reports_longest_first(col, orders);
    }
    laid
}

fn event_label_len(node: OrderTreeNode, events: &[EventHook]) -> usize {
    match node {
        OrderTreeNode::Event(ei) => events.get(ei).map(|h| h.kind.label().len()).unwrap_or(0),
        OrderTreeNode::Order(_) | OrderTreeNode::Trigger(_) | OrderTreeNode::Exit(_) => 0,
    }
}

/// Longest event chip on top so S-feeds into the trunk don't cross.
fn sort_events_longest_first(col: &mut [OrderTreeNode], events: &[EventHook]) {
    let n = col
        .iter()
        .take_while(|n| matches!(n, OrderTreeNode::Event(_)))
        .count();
    if n > 1 {
        col[..n].sort_by(|a, b| event_label_len(*b, events).cmp(&event_label_len(*a, events)));
    }
}

fn report_label_len(node: OrderTreeNode, orders: &[OrderSpec]) -> usize {
    match node {
        OrderTreeNode::Order(oi) => orders
            .get(oi)
            .filter(|o| o.kind.is_report())
            .map(|o| o.kind.label().len())
            .unwrap_or(0),
        OrderTreeNode::Event(_) | OrderTreeNode::Trigger(_) | OrderTreeNode::Exit(_) => 0,
    }
}

fn top_report_range(col: &[OrderTreeNode], orders: &[OrderSpec]) -> (usize, usize) {
    let start = col
        .iter()
        .take_while(|n| matches!(n, OrderTreeNode::Event(_)))
        .count();
    let n = col[start..]
        .iter()
        .take_while(|n| {
            matches!(
                n,
                OrderTreeNode::Order(i) if orders.get(*i).is_some_and(|o| o.kind.is_report())
            )
        })
        .count();
    (start, n)
}

/// Longest report chip on top, same idea as stacked events.
fn sort_reports_longest_first(col: &mut [OrderTreeNode], orders: &[OrderSpec]) {
    let (start, n) = top_report_range(col, orders);
    if n > 1 {
        col[start..start + n]
            .sort_by(|a, b| report_label_len(*b, orders).cmp(&report_label_len(*a, orders)));
    }
}

/// True when an entity event pulses this order instead of the previous hop.
pub fn event_triggers_order(events: &[EventHook], oi: usize) -> bool {
    events
        .iter()
        .any(|h| matches!(h.then, EventThen::Order(i) if i == oi))
}

fn event_triggered_sources(seats: &[TemplateSeat], owner: usize) -> HashSet<usize> {
    let mut out = HashSet::new();
    for (si, seat) in seats.iter().enumerate() {
        let chain = if receives_orders(seats, si) {
            si
        } else {
            flight_lead_of(seats, si)
        };
        if chain != owner {
            continue;
        }
        for hook in &seat.events {
            if let EventThen::Order(i) = hook.then {
                out.insert(i);
            }
        }
    }
    out
}

/// Set or insert the command that follows a report in the chain.
pub fn set_report_following(
    orders: &mut Vec<OrderSpec>,
    report_idx: usize,
    then_kind: OrderKind,
    unit_kind: UnitKind,
    script: &str,
) {
    if report_idx >= orders.len() || !orders[report_idx].kind.is_report() {
        return;
    }
    let preferred = |kind: UnitKind| {
        if kind == UnitKind::Plane {
            air_formation_id(script)
        } else {
            OrderSpec::for_kind(kind).formation_type
        }
    };
    let next = report_idx + 1;
    if next < orders.len() && !orders[next].kind.is_report() {
        let was_formation = orders[next].kind == OrderKind::Formation;
        orders[next].kind = then_kind;
        if then_kind == OrderKind::Formation
            && (!was_formation
                || !formations_for(unit_kind)
                    .iter()
                    .any(|p| p.id == orders[next].formation_type))
        {
            orders[next].formation_type = preferred(unit_kind);
        }
        return;
    }
    let mut spec = OrderSpec::for_kind(unit_kind);
    spec.kind = then_kind;
    if then_kind == OrderKind::Formation {
        spec.formation_type = preferred(unit_kind);
    }
    orders.insert(next, spec);
}

fn valid_lead(seats: &[TemplateSeat], lead: usize) -> bool {
    matches!(seats.get(lead).map(|s| s.role), Some(FlightRole::Lead))
}

/// Seat this unit takes orders from: a Follows target if that seat is a Lead,
/// otherwise itself (independent).
pub fn flight_lead_of(seats: &[TemplateSeat], index: usize) -> usize {
    match seats.get(index).map(|s| s.role) {
        Some(FlightRole::Follows(lead)) if valid_lead(seats, lead) => lead,
        _ => index,
    }
}

pub fn is_follower(seats: &[TemplateSeat], index: usize) -> bool {
    matches!(
        seats.get(index).map(|s| s.role),
        Some(FlightRole::Follows(lead)) if valid_lead(seats, lead)
    )
}

/// Independent units and flight leads receive orders. Followers do not.
pub fn receives_orders(seats: &[TemplateSeat], index: usize) -> bool {
    !is_follower(seats, index)
}

/// True when at least one unit is a wingman target-linked to a lead.
pub fn has_linked_wingmen(seats: &[TemplateSeat]) -> bool {
    seats.iter().enumerate().any(|(i, _)| is_follower(seats, i))
}

pub fn order_seat_indexes(seats: &[TemplateSeat]) -> Vec<usize> {
    seats
        .iter()
        .enumerate()
        .filter(|(i, _)| receives_orders(seats, *i))
        .map(|(i, _)| i)
        .collect()
}

pub fn lead_indexes(seats: &[TemplateSeat]) -> Vec<usize> {
    seats
        .iter()
        .enumerate()
        .filter(|(_, s)| s.role == FlightRole::Lead)
        .map(|(i, _)| i)
        .collect()
}

pub fn lead_has_followers(seats: &[TemplateSeat], lead: usize) -> bool {
    seats.iter().any(|s| s.role == FlightRole::Follows(lead))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceLayout {
    InvertedVee,
    Vee,
    CombatBox,
    Pairs,
    EchelonRight,
    EchelonLeft,
    LineAbreast,
    Column,
}

impl PlaceLayout {
    pub const ALL: [PlaceLayout; 8] = [
        PlaceLayout::InvertedVee,
        PlaceLayout::Vee,
        PlaceLayout::CombatBox,
        PlaceLayout::Pairs,
        PlaceLayout::EchelonRight,
        PlaceLayout::EchelonLeft,
        PlaceLayout::LineAbreast,
        PlaceLayout::Column,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PlaceLayout::InvertedVee => "Inverted Vee (finger-four)",
            PlaceLayout::Vee => "Vee",
            PlaceLayout::CombatBox => "Combat Box",
            PlaceLayout::Pairs => "Pairs",
            PlaceLayout::EchelonRight => "Echelon right",
            PlaceLayout::EchelonLeft => "Echelon left",
            PlaceLayout::LineAbreast => "Line abreast",
            PlaceLayout::Column => "Column",
        }
    }

    /// Default **Per group** when this layout is chosen in Template Builder.
    pub fn default_per_group(self) -> u32 {
        match self {
            // One box of 16 following its leader, as in Black Thursday.
            PlaceLayout::CombatBox => 16,
            _ => 4,
        }
    }

    /// Most units per group the Template Builder offers for this layout.
    pub fn max_per_group(self) -> u32 {
        match self {
            PlaceLayout::CombatBox => BLACK_THURSDAY_BOX.len() as u32,
            _ => 8,
        }
    }
}

#[derive(Clone, Debug)]
pub struct TemplateOptions {
    pub name: String,
    pub zone_in: f32,
    pub zone_out: f32,
    pub spacing: f32,
    pub seats: Vec<TemplateSeat>,
    pub place_layout: PlaceLayout,
    pub per_group: u32,
    pub bring_up: BringUp,
    pub allow_multiple_spawns: bool,
    pub spawn_cooldown_min: f32,
    /// Unused by generate: waypoint MCUs come from Goto WP orders.
    pub waypoint_count: u32,
    pub waypoint_spacing: f32,
    pub waypoint_speed: f32,
    /// Path waypoint YPos. 0 = ground, or the first plane's spawn altitude.
    pub waypoint_altitude: f32,
    /// MCU_Waypoint Priority (0 Low / 1 Medium / 2 High).
    pub waypoint_priority: i32,
    pub zone_coalition: ZoneCoalition,
    /// When false, Zone Out deactivates itself and does not run MISSION END.
    /// The group stays up if the other side never arrives.
    pub zone_out_enabled: bool,
}

impl Default for TemplateOptions {
    fn default() -> Self {
        Self {
            name: "Unit Template".into(),
            zone_in: AIR_ZONE_IN_M,
            zone_out: AIR_ZONE_OUT_M,
            spacing: PLACEMENT_SPACING,
            seats: Vec::new(),
            place_layout: PlaceLayout::InvertedVee,
            per_group: 4,
            bring_up: BringUp::Activate,
            allow_multiple_spawns: false,
            spawn_cooldown_min: 5.0,
            waypoint_count: 0,
            waypoint_spacing: WAYPOINT_SPACING_M,
            waypoint_speed: 100.0,
            waypoint_altitude: 0.0,
            waypoint_priority: 1,
            zone_coalition: ZoneCoalition::Western,
            zone_out_enabled: true,
        }
    }
}

/// World offset from the first seat. X is north (forward), Z is east (right).
/// Where seat `index` starts: its hand-placed point, else the Layout's.
pub fn seat_place_offset(
    seats: &[TemplateSeat],
    layout: PlaceLayout,
    index: usize,
    per_group: usize,
    spacing: f64,
) -> (f64, f64) {
    match seats.get(index).and_then(|s| s.custom_place) {
        Some((n, e)) => (f64::from(n), f64::from(e)),
        None => place_offset(layout, index, per_group, spacing),
    }
}

/// Seats moved off the Layout by hand (or kept from a non-standard file).
pub fn moved_seat_count(seats: &[TemplateSeat]) -> usize {
    seats.iter().filter(|s| s.custom_place.is_some()).count()
}

pub fn place_offset(
    layout: PlaceLayout,
    index: usize,
    per_group: usize,
    spacing: f64,
) -> (f64, f64) {
    let per = per_group.max(1);
    let group = index / per;
    let seat = index % per;
    let (group_back, group_side) = if layout == PlaceLayout::CombatBox {
        // Boxes form the developers' big diamond of boxes.
        let scale = spacing / f64::from(PLACEMENT_SPACING);
        let (fwd, right) = combat_box_group(group);
        (fwd * scale, right * scale)
    } else {
        (
            -(group as f64) * spacing * 3.5,
            (group as f64) * spacing * 2.5,
        )
    };
    let (dx, dz) = layout_seat(layout, seat, per, spacing);
    (group_back + dx, group_side + dz)
}

fn layout_seat(layout: PlaceLayout, seat: usize, per: usize, spacing: f64) -> (f64, f64) {
    match layout {
        PlaceLayout::InvertedVee => inverted_vee_seat(seat, spacing),
        PlaceLayout::CombatBox => combat_box_seat(seat, spacing),
        PlaceLayout::Vee => {
            if seat == 0 {
                (0.0, 0.0)
            } else {
                let row = ((seat + 1) / 2) as f64;
                let right = seat % 2 == 1;
                (
                    -spacing * 0.70 * row,
                    if right { spacing * row } else { -spacing * row },
                )
            }
        }
        PlaceLayout::Pairs => {
            let pair = (seat / 2) as f64;
            let right = seat % 2 == 1;
            (
                -spacing * 1.2 * pair,
                if right { spacing * 0.5 } else { -spacing * 0.5 },
            )
        }
        PlaceLayout::EchelonRight => (-spacing * 0.5 * seat as f64, spacing * seat as f64),
        PlaceLayout::EchelonLeft => (-spacing * 0.5 * seat as f64, -spacing * seat as f64),
        PlaceLayout::LineAbreast => {
            let mid = per.saturating_sub(1) as f64 / 2.0;
            (0.0, (seat as f64 - mid) * spacing)
        }
        PlaceLayout::Column => (-spacing * seat as f64, 0.0),
    }
}

fn inverted_vee_seat(seat: usize, spacing: f64) -> (f64, f64) {
    let cluster = seat / 4;
    let inner = seat % 4;
    let (dx, dz) = match inner {
        0 => (0.0, 0.0),
        1 => (-spacing * 0.35, spacing),
        2 => (-spacing * 0.70, -spacing),
        _ => (-spacing * 1.05, -spacing * 2.0),
    };
    let back = -(cluster as f64) * spacing * 2.0;
    let side = (cluster as f64) * spacing * 1.5;
    (back + dx, side + dz)
}

/// Six-ship combat box: two 3-plane vees, second element back and staggered right.
/// The developers' B-29 box, from the lead box of the 64-ship Black
/// Thursday raid (`DEMOBlackThursday.Mission`, "Leader" and Wingman 02–16):
/// one 16-ship formation, every wingman following the box leader, placed
/// as four 4-ship diamonds about 250 m across — the lead diamond, one back
/// and right 100 m lower, one back and left 100 m higher, and the slot
/// diamond trailing 200 m lower. Row n is NumberInFormation n:
/// (metres forward of the leader, metres right, metres above).
pub const BLACK_THURSDAY_BOX: [(f64, f64, f64); 16] = [
    (0.0, 0.0, 0.0),
    (-263.0, 250.0, 0.0),
    (-255.0, -242.0, 0.0),
    (-484.0, 18.0, 0.0),
    (-797.0, 1_005.0, -100.0),
    (-1_045.0, 1_252.0, -100.0),
    (-1_037.0, 751.0, -100.0),
    (-1_266.0, 1_010.0, -100.0),
    (-796.0, -983.0, 100.0),
    (-1_044.0, -733.0, 100.0),
    (-1_036.0, -1_234.0, 100.0),
    (-1_265.0, -975.0, 100.0),
    (-1_771.0, -3.0, -200.0),
    (-2_019.0, 247.0, -200.0),
    (-2_011.0, -254.0, -200.0),
    (-2_240.0, 6.0, -200.0),
];

/// Combat Box seat: the [`BLACK_THURSDAY_BOX`] slot, scaled by the
/// placement spacing (the default 150 m gives the developers' metres).
/// Past 16 a seat starts another box behind.
fn combat_box_seat(seat: usize, spacing: f64) -> (f64, f64) {
    let scale = spacing / f64::from(PLACEMENT_SPACING);
    let (fwd, right, _) = BLACK_THURSDAY_BOX[seat % BLACK_THURSDAY_BOX.len()];
    let (box_fwd, box_right) = combat_box_group(seat / BLACK_THURSDAY_BOX.len());
    ((fwd + box_fwd) * scale, (right + box_right) * scale)
}

/// Where each box of a raid starts from the lead box, as the developers'
/// Black Thursday raid places its four boxes: one big diamond of boxes, the
/// same shape as the diamonds inside a box. Able leads, Charlie 1.8 km back
/// and 2.1 km left, Baker 1.9 km back and 2.2 km right, Dog the slot box
/// 5.3 km back. (metres forward, metres right; heights are each lead's own.)
pub const BLACK_THURSDAY_BOXES: [(f64, f64); 4] = [
    (0.0, 0.0),
    (-1_829.0, -2_083.0),
    (-1_933.0, 2_247.0),
    (-5_266.0, 740.0),
];

/// Box `group` of a Combat Box template: the [`BLACK_THURSDAY_BOXES`] slot,
/// and every four boxes another diamond 7.5 km further back.
fn combat_box_group(group: usize) -> (f64, f64) {
    let (fwd, right) = BLACK_THURSDAY_BOXES[group % BLACK_THURSDAY_BOXES.len()];
    let wave = (group / BLACK_THURSDAY_BOXES.len()) as f64 * -7_500.0;
    (fwd + wave, right)
}

/// Height of a seat above its flight lead at placement. Only Combat Box
/// steps its diamonds (±100 m, slot −200 m, as the developers placed them);
/// the Formation command holds the box from there.
pub fn place_height_offset(layout: PlaceLayout, index: usize, per_group: usize) -> f64 {
    match layout {
        PlaceLayout::CombatBox => {
            let seat = index % per_group.max(1);
            BLACK_THURSDAY_BOX[seat % BLACK_THURSDAY_BOX.len()].2
        }
        _ => 0.0,
    }
}

/// World offset from the flight lead for seat `index` in stacked finger-fours.
/// X is north (forward), Z is east (right). Seat 0 is lead.
pub fn finger_four_offset(index: usize, spacing: f64) -> (f64, f64) {
    place_offset(PlaceLayout::InvertedVee, index, 4, spacing)
}

/// Built-in aircraft types as catalog entries so the mode works before a
/// user catalog is loaded.
pub fn builtin_plane_catalog() -> Vec<CatalogUnit> {
    AIRCRAFT_TYPES.iter().map(synthetic_plane_unit).collect()
}

/// Planes, vehicles, infantry, trains, ships, and fixed objects from the bundled catalogs.
pub fn bundled_catalog() -> Vec<CatalogUnit> {
    let mut cat = match parse_il2_document(include_str!("../assets/Models.Group")) {
        Ok(root) => load_catalog(&root),
        Err(_) => Vec::new(),
    };
    // infantry.Group carries the correct Country on each squad (Models.Group
    // stamps every vehicle 601). Overlay so Template Builder can group by nation.
    if let Ok(root) = parse_il2_document(include_str!("../TemplateExamples/infantry.Group")) {
        overlay_catalog(&mut cat, load_catalog(&root));
    }
    for plane in builtin_plane_catalog() {
        if let Some(existing) = cat
            .iter_mut()
            .find(|u| u.script.eq_ignore_ascii_case(&plane.script))
        {
            existing.display = plane.display.clone();
            existing.name = plane.name.clone();
        } else {
            cat.push(plane);
        }
    }
    if cat.is_empty() {
        builtin_plane_catalog()
    } else {
        cat
    }
}

/// Read a catalog `.Group`. Preferred layout is subgroups named
/// `Planes` / `All Planes`, `Vehicles` / `All Vehicles`, `Infantry`,
/// `Trains` / `All Trains`, `Ships` / `All Ships`, `Fixed` / `Fixed Units` /
/// `Fixed Objects`, and `User Added`. Loose Plane / Vehicle /
/// Train / Ship blocks at any depth are also collected. Infantry are
/// `Vehicle` objects (squad scripts / `infantry` model path) shown as their
/// own kind even though the editor writes them as vehicles.
pub fn load_catalog(root: &Il2Entity) -> Vec<CatalogUnit> {
    let mut out = Vec::new();
    collect_kind_group(root, "Planes", UnitKind::Plane, &mut out);
    collect_kind_group(root, "All Planes", UnitKind::Plane, &mut out);
    collect_kind_group(root, "Aircraft", UnitKind::Plane, &mut out);
    collect_kind_group(root, "Vehicles", UnitKind::Vehicle, &mut out);
    collect_kind_group(root, "All Vehicles", UnitKind::Vehicle, &mut out);
    collect_kind_group(root, "Infantry", UnitKind::Infantry, &mut out);
    collect_kind_group(root, "All Infantry", UnitKind::Infantry, &mut out);
    collect_kind_group(root, "Trains", UnitKind::Train, &mut out);
    collect_kind_group(root, "All Trains", UnitKind::Train, &mut out);
    collect_kind_group(root, "Ships", UnitKind::Ship, &mut out);
    collect_kind_group(root, "All Ships", UnitKind::Ship, &mut out);
    collect_kind_group(root, "Fixed", UnitKind::Fixed, &mut out);
    collect_kind_group(root, "Fixed Units", UnitKind::Fixed, &mut out);
    collect_kind_group(root, "Fixed Objects", UnitKind::Fixed, &mut out);
    collect_user_added_group(root, &mut out);
    if out.is_empty() {
        collect_loose(root, &mut out);
    } else {
        collect_objects(root, UnitKind::Infantry, &mut out);
    }
    out
}

/// Load a catalog and tag every prototype as **User Added** so extra groups
/// can be appended without replacing the built-in list.
pub fn load_catalog_as_user_added(root: &Il2Entity) -> Vec<CatalogUnit> {
    let mut cat = load_catalog(root);
    if cat.is_empty() {
        collect_loose(root, &mut cat);
    }
    for unit in &mut cat {
        unit.kind = UnitKind::UserAdded;
    }
    cat
}

pub fn merge_catalog(into: &mut Vec<CatalogUnit>, extra: Vec<CatalogUnit>) {
    for unit in extra {
        if into
            .iter()
            .any(|e| e.script.eq_ignore_ascii_case(&unit.script) && e.kind == unit.kind)
        {
            continue;
        }
        into.push(unit);
    }
}

/// Replace matching prototypes (same script) so a later catalog can correct
/// Country / name; append anything new.
fn overlay_catalog(into: &mut Vec<CatalogUnit>, extra: Vec<CatalogUnit>) {
    for unit in extra {
        if let Some(existing) = into
            .iter_mut()
            .find(|e| e.script.eq_ignore_ascii_case(&unit.script))
        {
            *existing = unit;
        } else {
            into.push(unit);
        }
    }
}

fn collect_user_added_group(root: &Il2Entity, out: &mut Vec<CatalogUnit>) {
    let mut groups = Vec::new();
    find_groups_named(root, "User Added", &mut groups);
    for g in groups {
        let mut tmp = Vec::new();
        collect_objects(g, UnitKind::Plane, &mut tmp);
        collect_objects(g, UnitKind::Vehicle, &mut tmp);
        collect_objects(g, UnitKind::Infantry, &mut tmp);
        collect_objects(g, UnitKind::Train, &mut tmp);
        collect_objects(g, UnitKind::Ship, &mut tmp);
        collect_objects(g, UnitKind::Fixed, &mut tmp);
        for mut unit in tmp {
            unit.kind = UnitKind::UserAdded;
            if !out.iter().any(|e| {
                e.script.eq_ignore_ascii_case(&unit.script) && e.kind == UnitKind::UserAdded
            }) {
                out.push(unit);
            }
        }
    }
}

fn collect_kind_group(root: &Il2Entity, name: &str, kind: UnitKind, out: &mut Vec<CatalogUnit>) {
    let mut groups = Vec::new();
    find_groups_named(root, name, &mut groups);
    for g in groups {
        collect_objects(g, kind, out);
    }
}

fn find_groups_named<'a>(e: &'a Il2Entity, name: &str, out: &mut Vec<&'a Il2Entity>) {
    if e.block_type == "Group" && e.name().is_some_and(|n| n.eq_ignore_ascii_case(name)) {
        out.push(e);
    }
    for c in &e.children {
        find_groups_named(c, name, out);
    }
}

fn collect_loose(root: &Il2Entity, out: &mut Vec<CatalogUnit>) {
    collect_objects(root, UnitKind::Plane, out);
    collect_objects(root, UnitKind::Vehicle, out);
    collect_objects(root, UnitKind::Infantry, out);
    collect_objects(root, UnitKind::Train, out);
    collect_objects(root, UnitKind::Ship, out);
    collect_objects(root, UnitKind::Fixed, out);
}

fn is_fixed_script(script: &str) -> bool {
    script.to_ascii_lowercase().contains("fixedobjects")
}

fn collect_objects(root: &Il2Entity, kind: UnitKind, out: &mut Vec<CatalogUnit>) {
    let mut objects = Vec::new();
    collect_block(root, kind.object_type(), &mut objects);
    if kind == UnitKind::Train && objects.is_empty() {
        collect_block(root, "Vehicle", &mut objects);
        objects.retain(|o| {
            o.property("Script")
                .is_some_and(|s| s.to_ascii_lowercase().contains("train"))
        });
    }
    if kind == UnitKind::Fixed {
        if objects.is_empty() {
            collect_block(root, "Vehicle", &mut objects);
        }
        objects.retain(|o| o.property("Script").is_some_and(|s| is_fixed_script(s)));
    }
    if kind == UnitKind::Vehicle {
        objects.retain(|o| {
            !o.property("Script")
                .is_some_and(|s| is_fixed_script(s) || weapon_range::is_infantry_script(s))
        });
    }
    if kind == UnitKind::Infantry {
        objects.retain(|o| {
            o.property("Script")
                .is_some_and(weapon_range::is_infantry_script)
        });
    }
    for obj in objects {
        if out
            .iter()
            .any(|u| u.object.index.is_some() && u.object.index == obj.index && obj.index.is_some())
        {
            continue;
        }
        let entity = linked_entity(root, obj).unwrap_or_else(synthetic_entity);
        let name = obj.name().unwrap_or("").to_string();
        let script = obj
            .property("Script")
            .map(|s| s.trim_matches('"').to_string())
            .unwrap_or_default();
        let display = display_name(&name, &script);
        out.push(CatalogUnit {
            kind,
            name,
            script,
            display,
            object: obj.clone(),
            entity,
        });
    }
}

fn display_name(name: &str, script: &str) -> String {
    if let Some(spec) = crate::model_spec::spec_for(script) {
        return spec.label.to_string();
    }
    let generic = name.is_empty()
        || matches!(
            name,
            "Plane" | "Vehicle" | "Train" | "Ship" | "MCU_TR_Entity"
        );
    if generic {
        script_type_id(script).to_string()
    } else {
        name.to_string()
    }
}

fn collect_block<'a>(e: &'a Il2Entity, block: &str, out: &mut Vec<&'a Il2Entity>) {
    if e.block_type == block {
        out.push(e);
    }
    for c in &e.children {
        collect_block(c, block, out);
    }
}

fn linked_entity(root: &Il2Entity, obj: &Il2Entity) -> Option<Il2Entity> {
    let link = obj.property("LinkTrId")?.parse::<i32>().ok()?;
    find_index(root, link).cloned()
}

fn find_index<'a>(e: &'a Il2Entity, index: i32) -> Option<&'a Il2Entity> {
    if e.index == Some(index) {
        return Some(e);
    }
    e.children.iter().find_map(|c| find_index(c, index))
}

fn left_timer(branch: usize, row: usize) -> (f64, f64) {
    (
        ORIGIN_X - MCU_GAP * row as f64,
        ORIGIN_Z - MCU_GAP - BRANCH_GAP * branch as f64,
    )
}

fn left_order(branch: usize, row: usize) -> (f64, f64) {
    let (x, z) = left_timer(branch, row);
    (x, z - MCU_GAP)
}

fn right_timer(branch: usize, row: usize) -> (f64, f64) {
    (
        ORIGIN_X - MCU_GAP * row as f64,
        ORIGIN_Z + MCU_GAP + BRANCH_GAP * branch as f64,
    )
}

fn right_order(branch: usize, row: usize) -> (f64, f64) {
    let (x, z) = right_timer(branch, row);
    (x, z + MCU_GAP)
}

fn western_country(country: i32) -> bool {
    country / 100 == 6
}

/// Check-zone side for this flight. A zone already set to the other side, or
/// to both, stays. A zone that matches the flight's own side is the unset
/// default: NATO then watches DPRK, and DPRK watches NATO.
pub fn zone_for_aircraft(zone: ZoneCoalition, country: i32) -> ZoneCoalition {
    let own = if western_country(country) {
        ZoneCoalition::Western
    } else {
        ZoneCoalition::Eastern
    };
    if zone != own {
        return zone;
    }
    if own == ZoneCoalition::Western {
        ZoneCoalition::Eastern
    } else {
        ZoneCoalition::Western
    }
}

/// The check zone of the first aircraft that takes orders.
pub fn zone_watching_the_other_side(seats: &[TemplateSeat], zone: ZoneCoalition) -> ZoneCoalition {
    let Some(country) = seats
        .iter()
        .enumerate()
        .find(|(i, s)| s.unit.is_air() && receives_orders(seats, *i))
        .or_else(|| seats.iter().enumerate().find(|(_, s)| s.unit.is_air()))
        .map(|(_, s)| s.country)
    else {
        return zone;
    };
    zone_for_aircraft(zone, country)
}

fn rtb_destination(western: bool, group: usize) -> (f64, f64) {
    let side = if western { 1.0 } else { -1.0 };
    (
        ORIGIN_X - 5_000.0,
        ORIGIN_Z + side * (2_000.0 + group as f64 * BRANCH_GAP),
    )
}

/// Strike flights spawn on the high-priority home waypoint (the start), not
/// at the target. Other packages stay on the formation origin.
fn strike_spawn_offset(seats: &[TemplateSeat], si: usize) -> (f64, f64) {
    let lead = if receives_orders(seats, si) {
        si
    } else {
        flight_lead_of(seats, si)
    };
    let orders = &seats[lead].orders;
    let strike = orders.iter().any(|o| o.kind == OrderKind::AttackArea)
        && orders.iter().any(|o| o.kind == OrderKind::MissionComplete);
    if !strike {
        return (0.0, 0.0);
    }
    orders
        .iter()
        .find(|o| o.kind == OrderKind::GotoWaypoint && o.priority >= 2)
        .and_then(|o| match (o.wp_north_m, o.wp_east_m) {
            (Some(n), Some(e)) => Some((f64::from(n), f64::from(e))),
            _ => None,
        })
        .unwrap_or((0.0, 0.0))
}

/// Yaw from the strike start toward the IP. Other packages keep their prototype yaw.
fn strike_face_ip(seats: &[TemplateSeat], si: usize, home_n: f64, home_e: f64) -> Option<f64> {
    if home_n.abs() <= 1.0 && home_e.abs() <= 1.0 {
        return None;
    }
    let lead = if receives_orders(seats, si) {
        si
    } else {
        flight_lead_of(seats, si)
    };
    let (ip_n, ip_e) = seats[lead].orders.iter().find_map(|o| {
        if o.kind == OrderKind::GotoWaypoint && o.priority < 2 {
            match (o.wp_north_m, o.wp_east_m) {
                (Some(n), Some(e)) => Some((f64::from(n), f64::from(e))),
                _ => None,
            }
        } else {
            None
        }
    })?;
    Some(heading_toward(home_n, home_e, ip_n, ip_e))
}

/// Generate one proximity-triggered unit group.
pub fn generate_template(opts: &TemplateOptions) -> Result<Il2Entity, String> {
    if opts.seats.is_empty() {
        return Err("add at least one unit.".into());
    }
    // Strike wingmen fly at the lead's height and count toward ALL DESTROYED.
    let mut synced = opts.clone();
    renumber_flights(&mut synced.seats);
    sync_strike_flights(&mut synced.seats);
    let opts = &synced;
    let zone_in = opts.zone_in.max(200.0) as f64;
    let zone_out = opts.zone_out.max(opts.zone_in + 200.0) as f64;
    let spacing = opts.spacing.max(10.0) as f64;
    let per_group = opts.per_group.max(1) as usize;
    let path_altitude = path_waypoint_altitude(opts);
    let coalitions =
        zone_watching_the_other_side(&opts.seats, opts.zone_coalition).plane_coalitions();
    let wants_rtb = opts
        .seats
        .iter()
        .any(|s| s.orders.iter().any(|o| o.kind == OrderKind::RtbOnZoneOut));
    let mut next_id = 1i32;

    let mut root = named_group(&opts.name, &mut next_id);
    let mut logic = named_group("Logic", &mut next_id);
    let mut units_g = named_group("Units", &mut next_id);
    let mut orders_g = named_group("Orders", &mut next_id);
    let mut wps_g = named_group("Waypoints", &mut next_id);

    let mut placed = Vec::new();
    for (i, seat) in opts.seats.iter().enumerate() {
        let (dx, dz) = seat_place_offset(&opts.seats, opts.place_layout, i, per_group, spacing);
        let (home_n, home_e) = strike_spawn_offset(&opts.seats, i);
        let mut heading = strike_face_ip(&opts.seats, i, home_n, home_e);
        // A later flight starts off the home point by its group offset: it
        // faces its IP from there, so boxes with parallel routes stay
        // parallel (the developers' Black Thursday boxes all fly one heading).
        let lead_i = if receives_orders(&opts.seats, i) {
            i
        } else {
            flight_lead_of(&opts.seats, i)
        };
        let group_off =
            seat_place_offset(&opts.seats, opts.place_layout, lead_i, per_group, spacing);
        if heading.is_some() && group_off.0.hypot(group_off.1) > 1.0 {
            for _ in 0..3 {
                let Some(h) = heading else { break };
                let (gn, ge) = rotate_ne(group_off.0, group_off.1, h);
                heading = strike_face_ip(&opts.seats, i, home_n + gn, home_e + ge).or(heading);
            }
        }
        let (dx, dz) = if let Some(h) = heading {
            rotate_ne(dx, dz, h)
        } else {
            (dx, dz)
        };
        let y = if seat.unit.is_air() {
            // A hand-placed unit flies its own height, no layout step.
            let up = if seat.altitude > 0.0 && seat.custom_place.is_none() {
                place_height_offset(opts.place_layout, i, per_group)
            } else {
                0.0
            };
            (f64::from(seat.altitude) + up).max(0.0)
        } else {
            0.0
        };
        placed.push(place_unit(
            seat,
            i,
            ORIGIN_X + dx + home_n,
            y,
            ORIGIN_Z + dz + home_e,
            per_group,
            heading,
            &mut next_id,
        )?);
    }

    for i in 0..placed.len() {
        if is_follower(&opts.seats, i) {
            let lead = flight_lead_of(&opts.seats, i);
            let lead_eid = placed[lead].entity_id;
            placed[i].entity.set_targets(vec![lead_eid]);
        }
    }

    let linked_wingmen = has_linked_wingmen(&opts.seats);
    let bring_up = if linked_wingmen {
        BringUp::Activate
    } else {
        opts.bring_up
    };

    let entity_ids: Vec<i32> = placed.iter().map(|p| p.entity_id).collect();
    let lead_indexes = order_seat_indexes(&opts.seats);
    let lead_entity_ids: Vec<i32> = lead_indexes.iter().map(|&i| placed[i].entity_id).collect();

    let (zx, zz) = (ORIGIN_X, ORIGIN_Z);
    let mut begin = mcu(
        "MCU_TR_MissionBegin",
        "Translator Mission Begin",
        &mut next_id,
        ORIGIN_X + MCU_GAP,
        ORIGIN_Z,
    );
    begin.set_property("Enabled", "1");

    let mut pulse = timer("ENABLE / PULSE IN", 0.1, &mut next_id, zx, zz);
    let mut pulse_out = timer("PULSE OUT", 0.1, &mut next_id, zx, zz);

    let mut zone_in_mcu = checkzone("Zone IN", zone_in, true, coalitions, &mut next_id, zx, zz);
    let mut zone_out_mcu = checkzone(
        "Zone Out",
        zone_out,
        false,
        coalitions,
        &mut next_id,
        zx,
        zz,
    );

    let mut deact_in = mcu("MCU_Deactivate", "Self Deactivate", &mut next_id, zx, zz);
    let mut react_out = mcu("MCU_Activate", "Zone Out ReActivate", &mut next_id, zx, zz);
    let mut deact_out = mcu("MCU_Deactivate", "Self Deactivate", &mut next_id, zx, zz);
    let mut react_in = mcu("MCU_Activate", "Zone In ReActivate", &mut next_id, zx, zz);
    let repeat = bring_up == BringUp::Spawn && opts.allow_multiple_spawns;
    let cooldown_s = if repeat {
        opts.spawn_cooldown_min.max(0.0) as f64 * 60.0
    } else {
        0.0
    };
    let mut cooldown = timer("COOLDOWN", cooldown_s, &mut next_id, zx, zz);

    let (bring_tx, bring_tz) = left_timer(0, 0);
    let (bring_ox, bring_oz) = left_order(0, 0);
    let mut activate = None;
    let mut spawn = None;
    let mut spawn_count = None;
    if bring_up == BringUp::Activate {
        let mut a = mcu(
            "MCU_Activate",
            "Activate Units",
            &mut next_id,
            bring_ox,
            bring_oz,
        );
        a.set_objects(entity_ids.clone());
        activate = Some(a);
    }
    if bring_up == BringUp::Spawn {
        let mut s = mcu(
            "MCU_Spawner",
            "Trigger Spawner",
            &mut next_id,
            bring_ox,
            bring_oz,
        );
        s.set_property("SpawnAtMe", "0");
        s.set_objects(entity_ids.clone());
        let drop = i32::from(repeat);
        let c = counter("SpawnCount", 1, drop, &mut next_id, bring_ox, bring_oz);
        spawn = Some(s);
        spawn_count = Some(c);
    }

    let mut death_count = None;
    let mut death_on = None;
    let mut death_off = None;
    let mut reset_counter = None;
    let mut reset_modifier = None;
    if repeat {
        death_count = Some(counter(
            "DeathCount",
            opts.seats.len().max(1) as i32,
            1,
            &mut next_id,
            zx,
            zz,
        ));
        death_on = Some(mcu(
            "MCU_Activate",
            "DeathCount ReActivate",
            &mut next_id,
            zx,
            zz,
        ));
        death_off = Some(mcu(
            "MCU_Deactivate",
            "DeathCount Deactivate",
            &mut next_id,
            zx,
            zz,
        ));
        reset_modifier = Some(modifier_set_val("Modifier Set Value", &mut next_id, zx, zz));
        reset_counter = Some(timer("Reset Counter", 0.5, &mut next_id, zx, zz));
    }

    let bring_up_name = match bring_up {
        BringUp::Activate => "MISSION BEGIN",
        BringUp::Spawn => "SPAWN UNITS",
    };
    let mut bring_up_timer = timer(
        bring_up_name,
        BRING_UP_DELAY,
        &mut next_id,
        bring_tx,
        bring_tz,
    );
    let (after_tx, after_tz) = left_timer(0, 1);
    let mut after_bring_up = timer(
        "AFTER BRING UP",
        AFTER_BRING_UP_DELAY,
        &mut next_id,
        after_tx,
        after_tz,
    );

    let (end_tx, end_tz) = right_timer(0, 0);
    let (end_ox, end_oz) = right_order(0, 1);
    let (deact_ox, deact_oz) = right_order(0, 2);
    let (del_ox, del_oz) = right_order(0, 3);
    let mut force = mcu(
        "MCU_CMD_ForceComplete",
        "Force Complete - High",
        &mut next_id,
        end_ox,
        end_oz,
    );
    force.set_property("Priority", "2");
    force.set_property("EmergencyOrdnanceDrop", "0");
    force.set_objects(lead_entity_ids.clone());

    let mut deactivate_units = mcu(
        "MCU_Deactivate",
        "Deactivate Units",
        &mut next_id,
        deact_ox,
        deact_oz,
    );
    deactivate_units.set_objects(entity_ids.clone());

    // Spawn can delete the wave: the editor object-links Delete to the
    // entity, and the unit block index is ignored. Activate must not delete.
    // The same entities are switched back on when the zone fills again.
    let mut delete = None;
    if bring_up == BringUp::Spawn {
        let mut d = mcu("MCU_Delete", "Trigger Delete", &mut next_id, del_ox, del_oz);
        d.set_objects(entity_ids.clone());
        delete = Some(d);
    }

    let mut mission_end = timer(
        "MISSION END",
        MISSION_END_TIME,
        &mut next_id,
        end_tx,
        end_tz,
    );
    let (meo_tx, meo_tz) = right_timer(0, 1);
    let mut mission_end_orders = timer(
        "MISSION END ORDERS",
        MISSION_END_ORDERS_TIME,
        &mut next_id,
        meo_tx,
        meo_tz,
    );
    let delayed_time = if wants_rtb {
        RTB_DEACTIVATE_DELAY
    } else {
        DELAYED_END_TIME
    };
    let (del_tx, del_tz) = right_timer(0, 2);
    let mut delayed_end = timer(
        "DELAYED END ORDERS",
        delayed_time,
        &mut next_id,
        del_tx,
        del_tz,
    );
    let mut delete_wait = None;
    if delete.is_some() {
        let (dwait_tx, dwait_tz) = right_timer(0, 3);
        delete_wait = Some(timer(
            "DELETE DELAY",
            DELETE_WAIT,
            &mut next_id,
            dwait_tx,
            dwait_tz,
        ));
    }

    let mut rtb_wait = None;
    let mut rtb_waypoints: Vec<Il2Entity> = Vec::new();
    if wants_rtb {
        let (rtb_tx, rtb_tz) = right_timer(0, 4);
        rtb_wait = Some(timer("RTB DELAY", RTB_DELAY, &mut next_id, rtb_tx, rtb_tz));
        let mut buckets: Vec<(bool, usize, Vec<i32>)> = Vec::new();
        for (si, seat) in opts.seats.iter().enumerate() {
            if !seat
                .orders
                .iter()
                .any(|o| o.kind == OrderKind::RtbOnZoneOut)
            {
                continue;
            }
            let owner = if receives_orders(&opts.seats, si) {
                si
            } else {
                flight_lead_of(&opts.seats, si)
            };
            let western = western_country(opts.seats[owner].country);
            let group = owner / per_group;
            let eid = placed[owner].entity_id;
            if let Some(existing) = buckets
                .iter_mut()
                .find(|(w, g, _)| *w == western && *g == group)
            {
                if !existing.2.contains(&eid) {
                    existing.2.push(eid);
                }
            } else {
                buckets.push((western, group, vec![eid]));
            }
        }
        for (western, group, objects) in buckets {
            let (x, z) = rtb_destination(western, group);
            let name = if western {
                format!("RTB West {}", group + 1)
            } else {
                format!("RTB East {}", group + 1)
            };
            let mut wp = mcu("MCU_Waypoint", &name, &mut next_id, x, z);
            wp.set_property("Area", "1000");
            wp.set_property("Speed", format!("{:.0}", opts.waypoint_speed));
            wp.set_property("Priority", "2");
            wp.set_objects(objects);
            wp.set_property("YPos", format!("{:.3}", path_altitude));
            rtb_waypoints.push(wp);
        }
    }

    let mut emitted: Vec<Vec<EmittedOrder>> = Vec::new();
    let mut order_branch = 0usize;
    for (si, seat) in opts.seats.iter().enumerate() {
        let mut steps = Vec::new();
        if !receives_orders(&opts.seats, si) {
            emitted.push(steps);
            continue;
        }
        let branch = order_branch;
        let will_emit = seat.orders.iter().any(|o| {
            o.kind != OrderKind::RtbOnZoneOut
                && (seat.unit.is_air() || OrderKind::available(seat.unit.kind).contains(&o.kind))
        });
        if will_emit {
            order_branch += 1;
        }
        for (orig_i, order) in seat.orders.iter().enumerate() {
            if order.kind == OrderKind::RtbOnZoneOut {
                continue;
            }
            if !seat.unit.is_air() && !OrderKind::available(seat.unit.kind).contains(&order.kind) {
                continue;
            }
            let oi = steps.len();
            let row = 3 + oi;
            let (tx, tz) = left_timer(branch, row);
            let (ox, oz) = if order.kind == OrderKind::AttackArea
                && (order.attack_ground || order.attack_g_targets)
            {
                (ORIGIN_X, ORIGIN_Z)
            } else {
                left_order(branch, row)
            };
            let wait = match order.kind {
                OrderKind::TimeOnTarget | OrderKind::Timer => order.time_s.max(0.0) as f64,
                _ => order.delay_s.max(0.0) as f64,
            };
            let timer_name = if order.kind == OrderKind::GotoWaypoint {
                goto_timer_name(order)
            } else {
                format!("{} {}", order.kind.label(), si + 1)
            };
            let delay = timer(&timer_name, wait, &mut next_id, tx, tz);
            if order.kind.is_report() {
                steps.push(EmittedOrder {
                    delay,
                    cmd: None,
                    goto_wp: None,
                    report: order.kind.report_type(),
                    source_index: orig_i,
                    time_on_target: false,
                    mission_complete: false,
                    pause: false,
                    loop_to: None,
                    return_id: None,
                });
                continue;
            }
            if order.kind == OrderKind::GotoWaypoint {
                steps.push(EmittedOrder {
                    delay,
                    cmd: None,
                    goto_wp: Some(order.waypoint.max(1)),
                    report: None,
                    source_index: orig_i,
                    time_on_target: false,
                    mission_complete: false,
                    pause: false,
                    loop_to: order.loop_to,
                    return_id: None,
                });
                continue;
            }
            if order.kind == OrderKind::TimeOnTarget {
                steps.push(EmittedOrder {
                    delay,
                    cmd: None,
                    goto_wp: None,
                    report: None,
                    source_index: orig_i,
                    time_on_target: true,
                    mission_complete: false,
                    pause: false,
                    loop_to: None,
                    return_id: None,
                });
                continue;
            }
            if order.kind == OrderKind::Timer {
                steps.push(EmittedOrder {
                    delay,
                    cmd: None,
                    goto_wp: None,
                    report: None,
                    source_index: orig_i,
                    time_on_target: false,
                    mission_complete: false,
                    pause: true,
                    loop_to: None,
                    return_id: None,
                });
                continue;
            }
            if order.kind == OrderKind::MissionComplete {
                steps.push(EmittedOrder {
                    delay,
                    cmd: None,
                    goto_wp: None,
                    report: None,
                    source_index: orig_i,
                    time_on_target: false,
                    mission_complete: true,
                    pause: false,
                    loop_to: None,
                    return_id: None,
                });
                continue;
            }
            let Some(block) = order.kind.block_type() else {
                steps.push(EmittedOrder {
                    delay,
                    cmd: None,
                    goto_wp: None,
                    report: None,
                    source_index: orig_i,
                    time_on_target: false,
                    mission_complete: false,
                    pause: false,
                    loop_to: None,
                    return_id: None,
                });
                continue;
            };
            let mut cmd = build_order(
                order,
                block,
                seat.unit.kind,
                &seat.unit.script,
                &mut next_id,
                ox,
                oz,
            );
            cmd.set_objects(command_object_ids(order, si, &placed));
            if is_return_formation(&seat.orders, orig_i) {
                // On the way home nobody waits for the formation: the lead
                // flies on and the others catch up. A lead that waited
                // circled the target while bombers still on their own runs
                // came back.
                cmd.set_property("WaitForWingmen", "0");
            }
            if order.kind == OrderKind::Cover {
                wire_other_unit(&mut cmd, &placed, &opts.seats, si, order.cover_lead);
                let group = i32::from(lead_has_followers(&opts.seats, si));
                cmd.set_property("CoverGroup", group.to_string());
            }
            if order.kind == OrderKind::Attack {
                wire_other_unit(&mut cmd, &placed, &opts.seats, si, order.attack_seat);
            }
            steps.push(EmittedOrder {
                delay,
                cmd: Some(cmd),
                goto_wp: None,
                report: None,
                source_index: orig_i,
                time_on_target: false,
                mission_complete: false,
                pause: false,
                loop_to: None,
                return_id: None,
            });
        }
        emitted.push(steps);
    }

    let wp_count = used_waypoint_count(&opts.seats);
    let uses_goto = wp_count > 0;

    let mut waypoints = Vec::new();
    for w in 0..wp_count {
        let (wx, wz) = waypoint_world_xz(&opts.seats, (w as u32) + 1, opts.waypoint_spacing);
        let mut wp = mcu(
            "MCU_Waypoint",
            &format!("WP {}", w + 1),
            &mut next_id,
            wx,
            wz,
        );
        match hop_waypoint_area(&opts.seats, w + 1) {
            Some(area) => wp.set_property("Area", format!("{area:.0}")),
            None => wp.set_property("Area", waypoint_area_m(&opts.seats)),
        }
        wp.set_property(
            "Speed",
            format!(
                "{:.0}",
                hop_waypoint_speed(&opts.seats, w + 1, opts.waypoint_speed)
            ),
        );
        wp.set_property(
            "Priority",
            hop_waypoint_priority(&opts.seats, (w as u32) + 1, opts.waypoint_priority).to_string(),
        );
        wp.set_objects(lead_entity_ids.clone());
        let y = hop_waypoint_altitude(&opts.seats, (w as u32) + 1)
            .map(|a| a as f64)
            .unwrap_or(path_altitude);
        wp.set_property("YPos", format!("{y:.3}"));
        waypoints.push(wp);
    }

    if uses_goto {
        let mut wp_objects: Vec<Vec<i32>> = vec![Vec::new(); waypoints.len()];
        for (si, seat) in opts.seats.iter().enumerate() {
            if !receives_orders(&opts.seats, si) {
                continue;
            }
            for order in &seat.orders {
                if order.kind != OrderKind::GotoWaypoint {
                    continue;
                }
                let idx = order.waypoint.max(1) as usize - 1;
                if idx >= wp_objects.len() {
                    continue;
                }
                let eid = placed[si].entity_id;
                if !wp_objects[idx].contains(&eid) {
                    wp_objects[idx].push(eid);
                }
            }
        }
        for (i, wp) in waypoints.iter_mut().enumerate() {
            wp.set_objects(wp_objects[i].clone());
        }
    }

    let zone_in_id = zone_in_mcu.index.unwrap();
    let zone_out_id = zone_out_mcu.index.unwrap();
    let pulse_id = pulse.index.unwrap();
    let pulse_out_id = pulse_out.index.unwrap();
    let force_id = force.index.unwrap();
    let deactivate_id = deactivate_units.index.unwrap();
    let delete_id = delete.as_ref().and_then(|d| d.index);
    let mission_end_id = mission_end.index.unwrap();
    let mission_end_orders_id = mission_end_orders.index.unwrap();
    let delayed_end_id = delayed_end.index.unwrap();
    let rtb_wait_id = rtb_wait.as_ref().and_then(|t| t.index);
    let delete_wait_id = delete_wait.as_ref().and_then(|t| t.index);
    let bring_up_timer_id = bring_up_timer.index.unwrap();
    let after_bring_up_id = after_bring_up.index.unwrap();
    let deact_in_id = deact_in.index.unwrap();
    let react_out_id = react_out.index.unwrap();
    let deact_out_id = deact_out.index.unwrap();
    let react_in_id = react_in.index.unwrap();
    let cooldown_id = cooldown.index.unwrap();
    let activate_id = activate.as_ref().and_then(|a| a.index);
    let spawn_id = spawn.as_ref().and_then(|s| s.index);
    let spawn_count_id = spawn_count.as_ref().and_then(|c| c.index);
    let death_count_id = death_count.as_ref().and_then(|c| c.index);
    let death_on_id = death_on.as_ref().and_then(|m| m.index);
    let death_off_id = death_off.as_ref().and_then(|m| m.index);
    let reset_counter_id = reset_counter.as_ref().and_then(|t| t.index);
    let reset_modifier_id = reset_modifier.as_ref().and_then(|m| m.index);

    begin.set_targets(vec![pulse_id]);
    pulse.set_targets(vec![zone_in_id]);
    pulse_out.set_targets(vec![zone_out_id]);

    let mut zone_in_targets = vec![deact_in_id, react_out_id, pulse_out_id, bring_up_timer_id];
    if let Some(id) = death_on_id {
        zone_in_targets.push(id);
    }
    zone_in_mcu.set_targets(zone_in_targets);

    deact_in.set_targets(vec![zone_in_id]);
    react_out.set_targets(vec![zone_out_id]);
    if let (Some(on), Some(id)) = (death_on.as_mut(), death_count_id) {
        on.set_targets(vec![id]);
    }
    if let (Some(off), Some(id)) = (death_off.as_mut(), death_count_id) {
        off.set_targets(vec![id]);
    }
    if let (Some(md), Some(id)) = (reset_modifier.as_mut(), death_count_id) {
        md.set_targets(vec![id]);
    }
    if let (Some(tm), Some(id)) = (reset_counter.as_mut(), reset_modifier_id) {
        tm.set_targets(vec![id]);
    }

    let mut bring_up_targets = vec![after_bring_up_id];
    if bring_up == BringUp::Spawn {
        if let Some(id) = spawn_count_id {
            bring_up_targets.insert(0, id);
        }
    } else if let Some(id) = activate_id {
        bring_up_targets.insert(0, id);
    }
    bring_up_timer.set_targets(bring_up_targets);
    if let (Some(count), Some(spawner_id)) = (spawn_count.as_mut(), spawn_id) {
        count.set_targets(vec![spawner_id]);
    }

    let mut after_targets = Vec::new();
    let mut any_order_steps = false;
    for si in &lead_indexes {
        if let Some(first) = emitted.get(*si).and_then(|d| d.first()) {
            any_order_steps = true;
            let spawn_starts_chain = first.report == Some(0) && spawn_id.is_some();
            if !spawn_starts_chain {
                after_targets.push(first.delay.index.unwrap());
            }
        }
    }
    if after_targets.is_empty() && !any_order_steps {
        if let Some(wp0) = waypoints.first() {
            after_targets.push(wp0.index.unwrap());
        }
    }
    after_bring_up.set_targets(after_targets);

    let triggered: Vec<HashSet<usize>> = (0..emitted.len())
        .map(|si| event_triggered_sources(&opts.seats, si))
        .collect();
    for si in 0..emitted.len() {
        for oi in 0..emitted[si].len() {
            let mut targets = Vec::new();
            let is_report = emitted[si][oi].report.is_some();
            if !is_report {
                if let Some(cmd) = &emitted[si][oi].cmd {
                    targets.push(cmd.index.unwrap());
                } else if let Some(wp_n) = emitted[si][oi].goto_wp {
                    let idx = wp_n.max(1) as usize - 1;
                    // An abort that Then's a Goto finishes the current order, then
                    // the waypoint takes over — except when arrival at that
                    // waypoint starts Mission Complete. Force Complete and the
                    // waypoint fire together, and Force Complete cancels the hop,
                    // so the flight circles. Cleanup Force Complete runs from
                    // MISSION END after the aircraft are home.
                    let event_owns = triggered[si].contains(&emitted[si][oi].source_index);
                    if event_owns
                        && !goto_arrival_starts_mission_complete(&emitted[si], oi, &triggered[si])
                    {
                        targets.push(force_id);
                    }
                    if let Some(wp) = waypoints.get(idx) {
                        targets.push(wp.index.unwrap());
                    }
                }
            }
            if emitted[si][oi].mission_complete {
                targets.push(mission_end_id);
            } else if let Some(next_i) = chain_delay_to(&emitted[si], oi) {
                let src = emitted[si][next_i].source_index;
                // A report still starts the next order when abort events Then
                // that same order. Time on Target is the parallel timer: it
                // starts that Goto even when the report does not fire. Other
                // hops wait for the event.
                let failsafe = is_report || emitted[si][oi].time_on_target;
                if failsafe || !triggered[si].contains(&src) {
                    targets.push(emitted[si][next_i].delay.index.unwrap());
                }
            }
            emitted[si][oi].delay.set_targets(targets);
        }
    }

    // The last low-priority hop is "Goto WP 4". Arrival there pulses
    // "Return to WP 1", which orders WP 1 again. Bingo, damage, and the
    // tasking window still break the cycle through the high-priority RTB.
    let mut loop_returns = Vec::new();
    for steps in &mut emitted {
        for step in steps.iter_mut() {
            let Some(back) = step.loop_to else {
                continue;
            };
            let back_idx = back.max(1) as usize - 1;
            let Some(back_id) = waypoints.get(back_idx).and_then(|w| w.index) else {
                continue;
            };
            let x = step
                .delay
                .property("XPos")
                .and_then(|s| s.parse().ok())
                .unwrap_or(ORIGIN_X);
            let z = step
                .delay
                .property("ZPos")
                .and_then(|s| s.parse().ok())
                .unwrap_or(ORIGIN_Z);
            let mut ret = timer(
                &format!("Return to WP {}", back.max(1)),
                BAKED_ORDER_DELAY,
                &mut next_id,
                x,
                z + MCU_GAP,
            );
            ret.set_targets(vec![back_id]);
            step.return_id = ret.index;
            loop_returns.push(ret);
        }
    }

    wire_waypoint_chain(&mut waypoints, &emitted, &triggered);

    if !opts.zone_out_enabled {
        // Stay up if the other side never arrives. Zone Out only turns itself off.
        zone_out_mcu.set_targets(vec![deact_out_id]);
        if repeat {
            if let Some(id) = spawn_id {
                cooldown.set_targets(vec![id]);
            }
            if let Some(dc) = death_count.as_mut() {
                dc.set_targets(vec![cooldown_id]);
            }
        } else {
            cooldown.set_targets(vec![react_in_id, pulse_id]);
        }
    } else if repeat {
        // Zone Out always cleans up and resets DeathCount. A full wipe only
        // starts COOLDOWN, which pulses the spawner so a new wave can appear
        // while the player is still inside.
        let mut out_targets = vec![deact_out_id, mission_end_id, react_in_id, pulse_id];
        if let Some(id) = death_off_id {
            out_targets.insert(0, id);
        }
        if let Some(id) = reset_counter_id {
            out_targets.push(id);
        }
        zone_out_mcu.set_targets(out_targets);
        if let Some(id) = spawn_id {
            cooldown.set_targets(vec![id]);
        }
        if let Some(dc) = death_count.as_mut() {
            dc.set_targets(vec![cooldown_id]);
        }
    } else {
        zone_out_mcu.set_targets(vec![deact_out_id, cooldown_id, mission_end_id]);
        cooldown.set_targets(vec![react_in_id, pulse_id]);
    }
    deact_out.set_targets(vec![zone_out_id]);
    react_in.set_targets(vec![zone_in_id]);
    mission_end.set_targets(vec![mission_end_orders_id, delayed_end_id]);
    let mut end_order_targets = vec![force_id];
    if let Some(id) = rtb_wait_id {
        end_order_targets.push(id);
    }
    mission_end_orders.set_targets(end_order_targets);
    if let Some(wait) = rtb_wait.as_mut() {
        wait.set_targets(rtb_waypoints.iter().filter_map(|w| w.index).collect());
    }
    let mut delayed_targets = vec![deactivate_id];
    if let Some(id) = delete_wait_id {
        delayed_targets.push(id);
    }
    delayed_end.set_targets(delayed_targets);
    if let (Some(wait), Some(id)) = (delete_wait.as_mut(), delete_id) {
        wait.set_targets(vec![id]);
    }

    for (si, steps) in emitted.iter().enumerate() {
        if !receives_orders(&opts.seats, si) {
            continue;
        }
        for (oi, step) in steps.iter().enumerate() {
            let Some(rt) = step.report else {
                continue;
            };
            let tar = step.delay.index.unwrap();
            let cmd_id = match rt {
                0 => spawn_id,
                1 => previous_cmd_id(steps, oi, "MCU_CMD_AttackTarget"),
                2 => previous_cmd_id(steps, oi, "MCU_CMD_AttackArea"),
                3 => previous_cmd_id(steps, oi, "MCU_CMD_TakeOff"),
                4 => previous_cmd_id(steps, oi, "MCU_CMD_Land"),
                _ => None,
            };
            let Some(cmd_id) = cmd_id else {
                continue;
            };
            attach_report(&mut placed[si].entity, rt, cmd_id, tar);
        }
    }

    let wipe_n: i32 = opts
        .seats
        .iter()
        .map(|s| {
            s.events
                .iter()
                .filter(|e| e.then == EventThen::AllDestroyed)
                .count() as i32
        })
        .sum();
    let mut all_destroyed = None;
    if wipe_n > 0 {
        let (wx, wz) = right_timer(1, 0);
        // Dropcount 0: the counter fires once, then stays spent.
        let mut counter = counter(ALL_DESTROYED, wipe_n, 0, &mut next_id, wx, wz);
        counter.set_targets(vec![mission_end_id]);
        all_destroyed = Some(counter);
    }
    let wipe_id = all_destroyed.as_ref().and_then(|c| c.index);

    // Several aircraft can raise the same abort within a second. A timer
    // that is pulsed again fires again, and the second home waypoint does
    // not restart the hop. One counter per flight (Dropcount 0) lets the
    // first abort through and drops the rest. The attack report and Time
    // on Target still pulse the Goto timer themselves.
    let mut go_home_once: HashMap<(usize, usize), i32> = HashMap::new();
    let mut go_home_counters: Vec<Il2Entity> = Vec::new();
    for (si, seat) in opts.seats.iter().enumerate() {
        let chain_si = if receives_orders(&opts.seats, si) {
            si
        } else {
            flight_lead_of(&opts.seats, si)
        };
        for hook in &seat.events {
            let EventThen::Order(oi) = hook.then else {
                continue;
            };
            let Some(step) = emitted.get(chain_si).and_then(|steps| {
                steps
                    .iter()
                    .find(|s| s.source_index == oi && s.goto_wp.is_some())
            }) else {
                continue;
            };
            if go_home_once.contains_key(&(chain_si, oi)) {
                continue;
            }
            let Some(timer_id) = step.delay.index else {
                continue;
            };
            let (tx, tz) = step.delay.pos_xz().unwrap_or((ORIGIN_X, ORIGIN_Z));
            let waypoint = step.goto_wp.unwrap_or(0);
            let name = go_home_once_name(chain_si, waypoint, &go_home_counters);
            let mut gate = counter(&name, 1, 0, &mut next_id, tx, tz + MCU_GAP);
            gate.set_targets(vec![timer_id]);
            let id = gate.index.unwrap();
            go_home_once.insert((chain_si, oi), id);
            go_home_counters.push(gate);
        }
    }

    for (si, seat) in opts.seats.iter().enumerate() {
        let chain_si = if receives_orders(&opts.seats, si) {
            si
        } else {
            flight_lead_of(&opts.seats, si)
        };
        for hook in &seat.events {
            let tar = match hook.then {
                EventThen::ForceComplete => Some(force_id),
                EventThen::AllDestroyed => wipe_id,
                EventThen::Order(oi) => go_home_once.get(&(chain_si, oi)).copied().or_else(|| {
                    emitted.get(chain_si).and_then(|steps| {
                        steps
                            .iter()
                            .find(|s| s.source_index == oi)
                            .and_then(|s| s.delay.index)
                    })
                }),
            };
            let Some(tar) = tar else {
                continue;
            };
            attach_event(&mut placed[si].entity, hook.kind.type_id(), tar);
        }
    }

    if let Some(id) = death_count_id {
        for (i, unit) in placed.iter_mut().enumerate() {
            let kind = opts
                .seats
                .get(i)
                .map(|s| s.unit.kind)
                .unwrap_or(UnitKind::Plane);
            attach_event(
                &mut unit.entity,
                EntityEvent::default_for(kind).type_id(),
                id,
            );
        }
    }

    let strike_wiring = wire_strike_package(
        opts,
        &mut placed,
        &mut emitted,
        &mut waypoints,
        mission_end_id,
        &mut next_id,
        &mut pulse_out,
        &mut deactivate_units,
        activate.as_mut(),
        spawn.as_mut(),
        delete.as_mut(),
    );
    // FLIGHTS HOME already counts a flight that is wiped out. ALL DESTROYED
    // would pulse MISSION END a second time on the last kill.
    let only_gated = !strike_wiring.gated.is_empty()
        && opts.seats.iter().enumerate().all(|(i, s)| {
            strike_wiring.gated.contains(&i)
                || !s.events.iter().any(|e| e.then == EventThen::AllDestroyed)
        });
    if only_gated && let Some(wipe) = all_destroyed.as_mut() {
        wipe.set_targets(Vec::new());
    }

    logic.children.extend([
        begin,
        pulse,
        pulse_out,
        zone_in_mcu,
        zone_out_mcu,
        deact_in,
        react_out,
        deact_out,
        react_in,
        cooldown,
        force,
        deactivate_units,
        mission_end,
        mission_end_orders,
        delayed_end,
        bring_up_timer,
        after_bring_up,
    ]);
    if let Some(wait) = delete_wait {
        logic.children.push(wait);
    }
    if let Some(d) = delete {
        logic.children.push(d);
    }
    logic.children.extend(go_home_counters);
    logic.children.extend(strike_wiring.logic);
    if let Some(wait) = rtb_wait {
        logic.children.push(wait);
    }
    if let Some(a) = activate {
        logic.children.push(a);
    }
    if let Some(c) = spawn_count {
        logic.children.push(c);
    }
    if let Some(s) = spawn {
        logic.children.push(s);
    }
    for extra in [
        death_count,
        death_on,
        death_off,
        reset_modifier,
        reset_counter,
        all_destroyed,
    ] {
        if let Some(e) = extra {
            logic.children.push(e);
        }
    }
    for steps in &emitted {
        logic.children.extend(steps.iter().map(|s| s.delay.clone()));
    }
    logic.children.extend(loop_returns);

    for unit in placed {
        units_g.children.push(unit.object);
        units_g.children.push(unit.entity);
    }
    units_g.children.extend(strike_wiring.units);
    for steps in emitted {
        orders_g
            .children
            .extend(steps.into_iter().filter_map(|s| s.cmd));
    }
    orders_g.children.extend(strike_wiring.orders);
    wps_g.children.extend(rtb_waypoints);
    wps_g.children.extend(waypoints);

    root.children.push(logic);
    root.children.push(units_g);
    if !orders_g.children.is_empty() {
        root.children.push(orders_g);
    }
    root.children.push(wps_g);
    end_strikes_once(&mut root);
    Ok(root)
}

struct PlacedUnit {
    entity_id: i32,
    object: Il2Entity,
    entity: Il2Entity,
}

struct EmittedOrder {
    delay: Il2Entity,
    cmd: Option<Il2Entity>,
    goto_wp: Option<u32>,
    report: Option<i32>,
    source_index: usize,
    time_on_target: bool,
    mission_complete: bool,
    pause: bool,
    loop_to: Option<u32>,
    /// "Return to WP" timer pulsed by the arrival waypoint. Targets `loop_to`.
    return_id: Option<i32>,
}

fn is_attack_emitted(step: &EmittedOrder) -> bool {
    step.cmd.as_ref().is_some_and(|c| {
        c.block_type == "MCU_CMD_AttackTarget" || c.block_type == "MCU_CMD_AttackArea"
    })
}

/// Time on Target is pulsed from the waypoint, not the previous delay — even
/// when it is listed before Attack / AttackArea.
fn tot_owned_by_wp(steps: &[EmittedOrder], tot_oi: usize) -> bool {
    for s in steps[..tot_oi].iter().rev() {
        if s.report.is_some() || s.time_on_target || s.mission_complete {
            continue;
        }
        if is_attack_emitted(s) {
            continue;
        }
        return s.goto_wp.is_some();
    }
    false
}

fn hop_end(steps: &[EmittedOrder], after: usize) -> usize {
    steps[after..]
        .iter()
        .position(|s| s.goto_wp.is_some())
        .map(|p| after + p)
        .unwrap_or(steps.len())
}

fn hop_has_tot(steps: &[EmittedOrder], goto_oi: usize) -> bool {
    steps[goto_oi + 1..hop_end(steps, goto_oi + 1)]
        .iter()
        .any(|s| s.time_on_target)
}

fn hop_has_attack(steps: &[EmittedOrder], goto_oi: usize) -> bool {
    steps[goto_oi + 1..hop_end(steps, goto_oi + 1)]
        .iter()
        .any(is_attack_emitted)
}

fn prev_goto(steps: &[EmittedOrder], oi: usize) -> Option<usize> {
    steps[..oi].iter().rposition(|s| s.goto_wp.is_some())
}

fn tot_in_same_hop(steps: &[EmittedOrder], oi: usize) -> bool {
    prev_goto(steps, oi).is_some_and(|g| hop_has_tot(steps, g))
}

/// After TOT expires, skip sibling attacks and jump to the next real order.
fn first_after_wp_cluster(steps: &[EmittedOrder], tot_oi: usize) -> Option<usize> {
    for (j, s) in steps[tot_oi + 1..].iter().enumerate() {
        if s.time_on_target || is_attack_emitted(s) || s.report.is_some() {
            continue;
        }
        return Some(tot_oi + 1 + j);
    }
    None
}

fn pulse_from_wp(extra: &mut [Vec<i32>], wp_idx: usize, delay: &Il2Entity) {
    if let Some(id) = delay.index {
        if !extra[wp_idx].contains(&id) {
            extra[wp_idx].push(id);
        }
    }
}

/// Goto WP delay only pulses the WP MCU. On arrival the WP owns Attack, TOT,
/// the next Goto (when there is no attack/TOT), and Mission Complete when the
/// hop has neither an attack nor TOT.
fn wp_owns_next(steps: &[EmittedOrder], goto_oi: usize, next_oi: usize) -> bool {
    let hop = goto_oi + 1..hop_end(steps, goto_oi + 1);
    if next_oi == hop.end && next_oi < steps.len() && steps[next_oi].goto_wp.is_some() {
        return !hop_has_attack(steps, goto_oi) && !hop_has_tot(steps, goto_oi);
    }
    if !hop.contains(&next_oi) {
        return false;
    }
    let s = &steps[next_oi];
    if is_attack_emitted(s) || s.time_on_target || s.pause {
        return true;
    }
    if s.mission_complete {
        return !hop_has_attack(steps, goto_oi) && !hop_has_tot(steps, goto_oi);
    }
    false
}

fn chain_delay_to(steps: &[EmittedOrder], oi: usize) -> Option<usize> {
    let cur = &steps[oi];
    if cur.mission_complete {
        return None;
    }
    if cur.goto_wp.is_some() {
        let next = oi + 1;
        if next >= steps.len() || wp_owns_next(steps, oi, next) {
            return None;
        }
        if steps[next].report.is_some() && cur.report.is_none() {
            return None;
        }
        return Some(next);
    }
    if cur.time_on_target && tot_owned_by_wp(steps, oi) {
        return first_after_wp_cluster(steps, oi);
    }
    let next = oi + 1;
    if next >= steps.len() {
        return None;
    }
    if steps[next].report.is_some() && cur.report.is_none() {
        return None;
    }
    if steps[next].time_on_target && tot_owned_by_wp(steps, next) {
        // The waypoint owns TOT, so the previous command must not start it.
        // A report still has a Then: skip the sibling timer and start the
        // order after the attack cluster (the home Goto).
        if cur.report.is_some() {
            return first_after_wp_cluster(steps, oi);
        }
        return None;
    }
    if is_attack_emitted(cur) && tot_in_same_hop(steps, oi) {
        let n = &steps[next];
        if n.time_on_target || is_attack_emitted(n) || n.mission_complete || n.goto_wp.is_some() {
            return None;
        }
    }
    Some(next)
}

/// True when arrival at this Goto's waypoint pulses Mission Complete.
/// Force Complete then belongs to MISSION END, not to the Goto timer.
fn goto_arrival_starts_mission_complete(
    steps: &[EmittedOrder],
    goto_oi: usize,
    triggered: &HashSet<usize>,
) -> bool {
    let mut saw_attack = false;
    let mut saw_tot = false;
    for (j, later) in steps[goto_oi + 1..].iter().enumerate() {
        if later.goto_wp.is_some() && triggered.contains(&later.source_index) {
            continue;
        }
        if later.goto_wp.is_some() {
            return false;
        }
        if later.mission_complete {
            let event_owns = triggered.contains(&later.source_index);
            return !saw_attack && !saw_tot && !event_owns;
        }
        if later.report.is_some() {
            if parallel_after_report(steps, goto_oi + 1 + j) {
                continue;
            }
            return false;
        }
        if is_attack_emitted(later) {
            saw_attack = true;
            continue;
        }
        if later.time_on_target {
            saw_tot = true;
            continue;
        }
        return false;
    }
    false
}

/// True when a report is sitting in front of an Attack / Time on Target that
/// still belongs to this hop. The report must not hide that parallel timer.
fn parallel_after_report(steps: &[EmittedOrder], report_oi: usize) -> bool {
    for s in &steps[report_oi + 1..] {
        if s.report.is_some() {
            continue;
        }
        return is_attack_emitted(s) || s.time_on_target;
    }
    false
}

/// On arrival WP n pulses Attack / AttackArea and Time on Target together
/// (order in the list does not matter, including a report stacked between
/// them). TOT expiry continues the chain. Mission Complete after a bare
/// Goto WP is also pulsed from the waypoint.
fn wire_waypoint_chain(
    waypoints: &mut [Il2Entity],
    emitted: &[Vec<EmittedOrder>],
    triggered: &[HashSet<usize>],
) {
    let mut extra: Vec<Vec<i32>> = vec![Vec::new(); waypoints.len()];
    for (si, steps) in emitted.iter().enumerate() {
        let skip = triggered.get(si);
        for (oi, step) in steps.iter().enumerate() {
            let Some(wp_n) = step.goto_wp else {
                continue;
            };
            let idx = wp_n.max(1) as usize - 1;
            if idx >= extra.len() {
                continue;
            }
            if step.loop_to.is_some() {
                if let Some(id) = step.return_id {
                    if !extra[idx].contains(&id) {
                        extra[idx].push(id);
                    }
                }
                continue;
            }
            let mut saw_attack = false;
            let mut saw_tot = false;
            for (j, later) in steps[oi + 1..].iter().enumerate() {
                if later.goto_wp.is_some() && skip.is_some_and(|s| s.contains(&later.source_index))
                {
                    continue;
                }
                if later.goto_wp.is_some() {
                    if !saw_attack && !saw_tot {
                        pulse_from_wp(&mut extra, idx, &later.delay);
                    }
                    break;
                }
                if later.mission_complete {
                    let event_owns = skip.is_some_and(|s| s.contains(&later.source_index));
                    if !saw_attack && !saw_tot && !event_owns {
                        pulse_from_wp(&mut extra, idx, &later.delay);
                    }
                    break;
                }
                if later.report.is_some() {
                    if parallel_after_report(steps, oi + 1 + j) {
                        continue;
                    }
                    break;
                }
                if is_attack_emitted(later) {
                    pulse_from_wp(&mut extra, idx, &later.delay);
                    saw_attack = true;
                    continue;
                }
                if later.time_on_target {
                    pulse_from_wp(&mut extra, idx, &later.delay);
                    saw_tot = true;
                    continue;
                }
                if later.pause {
                    pulse_from_wp(&mut extra, idx, &later.delay);
                    break;
                }
                break;
            }
        }
    }
    for i in 0..waypoints.len() {
        waypoints[i].set_targets(extra[i].clone());
    }
}

struct StrikeHome {
    ip: usize,
    attack: usize,
    tot: usize,
    home: usize,
}

/// AttackArea, then Time on Target, with a Goto before and a Goto after.
fn strike_home_layout(steps: &[EmittedOrder]) -> Option<StrikeHome> {
    let attack = steps.iter().position(|s| {
        s.cmd
            .as_ref()
            .is_some_and(|c| c.block_type == "MCU_CMD_AttackArea")
    })?;
    let tot = steps
        .iter()
        .skip(attack + 1)
        .position(|s| s.time_on_target)
        .map(|p| attack + 1 + p)?;
    if steps[attack + 1..tot].iter().any(|s| s.goto_wp.is_some()) {
        return None;
    }
    let ip = steps[..attack].iter().rposition(|s| s.goto_wp.is_some())?;
    let home = steps
        .iter()
        .skip(tot + 1)
        .position(|s| s.goto_wp.is_some())
        .map(|p| tot + 1 + p)?;
    Some(StrikeHome {
        ip,
        attack,
        tot,
        home,
    })
}

fn push_target(entity: &mut Il2Entity, id: i32) {
    if entity.targets.contains(&id) {
        return;
    }
    let mut ids = entity.targets.clone();
    ids.push(id);
    entity.set_targets(ids);
}

fn push_object(entity: &mut Il2Entity, id: i32) {
    if entity.objects.contains(&id) {
        return;
    }
    let mut ids = entity.objects.clone();
    ids.push(id);
    entity.set_objects(ids);
}

/// Country on the other side of the strike. 6xx (USA) is Western, so the
/// mark is USSR 501. 5xx (USSR, DPRK, PRC) gets USA 601.
fn opposite_country(country: i32) -> i32 {
    if western_country(country) { 501 } else { 601 }
}

/// Proximity anchor. Not a seat: load skips `Fake Object` and `Fake Object …`
/// (the target mark and the WP 2 mark).
fn strike_fake_object(
    name: &str,
    country: i32,
    x: f64,
    z: f64,
    next_id: &mut i32,
) -> (Il2Entity, Il2Entity) {
    let mut object = Il2Entity::new("Vehicle");
    let object_id = *next_id;
    *next_id += 1;
    object.index = Some(object_id);
    object.set_property("Index", object_id.to_string());
    object.set_name(name);
    object.set_property("XPos", format!("{x:.3}"));
    object.set_property("YPos", "0.000");
    object.set_property("ZPos", format!("{z:.3}"));
    object.set_property("XOri", "0");
    object.set_property("YOri", "0");
    object.set_property("ZOri", "0");
    object.set_property(
        "Script",
        "\"LuaScripts\\WorldObjects\\fixedobjects\\fake_object.txt\"",
    );
    object.set_property(
        "Model",
        "\"graphics\\fixedobjects\\fake_object\\fake_object.mgm\"",
    );
    object.set_property("Desc", "\"\"");
    object.set_property("Country", country.to_string());
    object.set_property("NumberInFormation", "0");
    object.set_property("Vulnerable", "0");
    object.set_property("Engageable", "0");
    object.set_property("LimitAmmo", "1");
    object.set_property("AILevel", "2");
    object.set_property("DamageReport", "50");
    object.set_property("DamageThreshold", "1");
    object.set_property("DeleteAfterDeath", "1");
    object.set_property("CoopStart", "0");
    object.set_property("Spotter", "-1");
    object.set_property("BeaconChannel", "0");
    object.set_property("Callsign", "0");
    object.set_property("PayloadId", "0");
    object.set_property("ModMask", "1");
    object.set_property("Fuel", "1");
    object.set_property("Callnum", "0");
    object.set_property("Skin", "\"\"");
    object.set_property("BotSkin", "\"\"");
    object.set_property("PinToTerrain", "1");

    let mut entity = mcu("MCU_TR_Entity", &format!("{name} entity"), next_id, x, z);
    let entity_id = entity.index.unwrap();
    object.set_property("LinkTrId", entity_id.to_string());
    entity.set_property("MisObjID", object_id.to_string());
    entity.set_property("Enabled", "0");
    entity.set_property("YPos", "0.200");
    (object, entity)
}

struct StrikeWiring {
    logic: Vec<Il2Entity>,
    units: Vec<Il2Entity>,
    /// Seats in flights behind `FLIGHTS HOME` (empty with one strike flight).
    gated: Vec<usize>,
    /// Commands written after the strike's own (engage Attack Air).
    orders: Vec<Il2Entity>,
}

/// `Bombs Away`: a Complex Trigger over the target, off until the bomb run
/// arms it. It fires (event 71) when an aircraft of `country` flying one of
/// `scripts` drops bombs inside `radius`, the layout the developers' raid
/// uses (`Country = …;` and one `ObjectScript = "…";` line per type).
#[allow(clippy::too_many_arguments)]
fn bombs_away_trigger(
    name: &str,
    radius: f64,
    country: i32,
    scripts: &[String],
    object_names: &[String],
    next_id: &mut i32,
    x: f64,
    z: f64,
) -> Il2Entity {
    let mut e = mcu("MCU_TR_ComplexTrigger", name, next_id, x, z);
    e.set_property("Enabled", "0");
    e.set_property("Cylinder", "1");
    e.set_property("Radius", format!("{radius:.0}"));
    e.set_property("DamageThreshold", "1");
    e.set_property("DamageReport", "50");
    e.set_property("CheckVehicles", "0");
    e.set_property("CheckPlanes", "1");
    for key in COMPLEX_TRIGGER_FILTERS {
        let on = *key == "EventsFilterDropedBombs";
        e.set_property(key, if on { "1" } else { "0" });
    }
    e.properties.push(("Country".into(), country.to_string()));
    for script in scripts {
        e.properties
            .push(("ObjectScript".into(), format!("\"{script}\"")));
    }
    // Several flights of one type and country over one target: each trigger
    // lists its own bombers, so the first flight's bombs do not turn the
    // next one home before it has bombed.
    for object in object_names {
        e.properties
            .push(("ObjectName".into(), format!("\"{object}\"")));
    }
    e
}

/// Leave-early exit and abort for one strike lead. `route` are the MCUs an
/// abort switches off (Targets), `route_objects` the Complex Triggers
/// (Objects). `starter` is what turns the flight home at the target (Bombs
/// Away gate or Time on Target proximity); it switches abort off too.
#[allow(clippy::too_many_arguments)]
fn wire_flight_extras(
    opts: &TemplateOptions,
    si: usize,
    flight: &[usize],
    placed: &mut [PlacedUnit],
    emitted: &mut [Vec<EmittedOrder>],
    ip_step: usize,
    attack_step: usize,
    tot_step: usize,
    route: &[i32],
    route_objects: &[i32],
    home_timer: i32,
    exit_targets: &[i32],
    mut starter: Option<&mut Il2Entity>,
    deactivate_units: &mut Il2Entity,
    suffix: &str,
    next_id: &mut i32,
    at: (f64, f64),
    target: (f64, f64),
    reach: f64,
    y: f64,
    enemy: &str,
) -> (Vec<Il2Entity>, Vec<Il2Entity>) {
    let mut logic = Vec::new();
    let mut orders = Vec::new();
    let tot_id = emitted[si][tot_step].delay.index.unwrap();
    let tot_spec = &opts.seats[si].orders[emitted[si][tot_step].source_index];
    let mut route = route.to_vec();
    let mut leave_ids = Vec::new();
    if tot_spec.bingo_exit {
        let exit = wire_bingo_exit(
            flight,
            placed,
            tot_id,
            exit_targets,
            tot_spec.bingo_guns,
            tot_spec.bingo_count,
            suffix,
            next_id,
            (at.0 - MCU_GAP * 3.0, at.1),
        );
        push_target(&mut emitted[si][tot_step].delay, exit.off_id);
        push_target(deactivate_units, exit.count_id);
        route.push(exit.count_id);
        leave_ids.push(exit.count_id);
        logic.extend(exit.logic);
    }
    let seat = &opts.seats[si];
    if seat.engage_enemy_m > 0.0 {
        // The engage switches off the way in, the attack and the TOT. The
        // out-of-ammo exit stays on so an empty flight still goes home, but
        // an out-of-bombs exit goes off when the break dumps the bombs:
        // the dump itself raises BingoBombs and would cut the fight short.
        let keep_exit = !(seat.engage_dump && !tot_spec.bingo_guns);
        let mut engage_route: Vec<i32> = route
            .iter()
            .copied()
            .filter(|id| !(keep_exit && leave_ids.contains(id)))
            .collect();
        for id in [emitted[si][attack_step].delay.index.unwrap(), tot_id] {
            if !engage_route.contains(&id) {
                engage_route.push(id);
            }
        }
        let engage = wire_engage(
            seat,
            placed[si].entity_id,
            enemy,
            &engage_route,
            route_objects,
            home_timer,
            target,
            reach,
            suffix,
            next_id,
            (at.0 + MCU_GAP * 4.0, at.1),
            y,
        );
        push_target(&mut emitted[si][tot_step].delay, engage.off_id);
        if seat.engage_route_only {
            // Reaching the target ends the watch: the attack takes over.
            push_target(&mut emitted[si][attack_step].delay, engage.off_id);
        }
        for &id in &leave_ids {
            if let Some(c) = logic
                .iter_mut()
                .find(|e: &&mut Il2Entity| e.index == Some(id))
            {
                push_target(c, engage.off_id);
            }
        }
        for &id in &engage.arm {
            push_target(&mut emitted[si][ip_step].delay, id);
        }
        for id in &engage.cleanup {
            push_target(deactivate_units, *id);
        }
        // An abort also stops a fight that is under way.
        route.extend(engage.scrub.iter().copied());
        logic.extend(engage.logic);
        orders.extend(engage.orders);
    }
    if seat.abort_losses > 0 {
        let spec = AbortSpec {
            losses: seat.abort_losses,
            on_damage: seat.abort_on_damage,
            drop: seat.abort_drop,
            rtb_s: seat.abort_rtb_s,
            enemy_m: seat.abort_enemy_m,
            enemy_coalitions: enemy,
        };
        let abort = wire_abort(
            &spec,
            flight,
            placed,
            si,
            &route,
            route_objects,
            home_timer,
            suffix,
            next_id,
            at,
            y,
        );
        // Leaving the target (Time on Target, Bombs Away, out of bombs)
        // ends abort.
        if let Some(s) = starter.as_mut() {
            push_target(s, abort.off_id);
        }
        push_target(&mut emitted[si][tot_step].delay, abort.off_id);
        for &id in &leave_ids {
            if let Some(c) = logic
                .iter_mut()
                .find(|e: &&mut Il2Entity| e.index == Some(id))
            {
                push_target(c, abort.off_id);
            }
        }
        for &id in &abort.arm {
            push_target(&mut emitted[si][ip_step].delay, id);
        }
        for id in &abort.cleanup {
            push_target(deactivate_units, *id);
        }
        logic.extend(abort.logic);
    }
    (logic, orders)
}

/// Farthest of a lead's Goto waypoints from `target` (home sits on WP 2,
/// where the flight also spawns).
fn route_reach(steps: &[EmittedOrder], waypoints: &[Il2Entity], target: (f64, f64)) -> f64 {
    steps
        .iter()
        .filter_map(|s| s.goto_wp)
        .filter_map(|n| waypoints.get(n.max(1) as usize - 1))
        .filter_map(|w| w.pos_xz())
        .map(|p| horiz_m(p, target))
        .fold(0.0, f64::max)
}

struct EngageWiring {
    logic: Vec<Il2Entity>,
    /// The Attack Air AttackArea, written after the strike's own commands.
    orders: Vec<Il2Entity>,
    /// `Deactivate Engage`: pulsed when the flight leaves the target.
    off_id: i32,
    cleanup: Vec<i32>,
    /// Pulsed by the first route Goto: start watching.
    arm: Vec<i32>,
    /// What an abort switches off.
    scrub: Vec<i32>,
}

/// Engage enemy aircraft. `Engage Near` (a proximity between the lead and
/// any enemy aircraft, armed by the first route Goto) pulses `ENGAGE` once:
/// Force Complete on the lead (`Engage Break`) ends the ground attack,
/// `Engage Scrub` switches the route, attack and Time on Target off, and an
/// Attack Air AttackArea (`Engage Air`, around the target, the developers'
/// fighter-patrol command) runs for the fight time. `Engage Time` then sends
/// the flight on its normal Goto home. With `engage_dump` the break also
/// drops the bombs and rockets; with `engage_route_only` the attack starting
/// switches the watch off and the area (`Engage Air Route`) reaches `reach`
/// (the farthest route point from the target) plus a margin.
#[allow(clippy::too_many_arguments)]
fn wire_engage(
    seat: &TemplateSeat,
    lead_entity: i32,
    enemy: &str,
    route: &[i32],
    route_objects: &[i32],
    home_timer: i32,
    target: (f64, f64),
    reach: f64,
    suffix: &str,
    next_id: &mut i32,
    at: (f64, f64),
    y: f64,
) -> EngageWiring {
    let (x, z) = at;
    let fight_s = f64::from(seat.engage_s.max(10.0));
    let mut near = proximity_mcu(
        &format!("{ENGAGE_NEAR}{suffix}"),
        f64::from(seat.engage_enemy_m),
        next_id,
        x,
        y,
        z,
    );
    near.set_objects(vec![lead_entity]);
    near.set_property("PlaneCoalitions", enemy.to_string());
    let mut engage = timer(&format!("{ENGAGE}{suffix}"), 0.1, next_id, x + MCU_GAP, z);
    let mut brk = mcu(
        "MCU_CMD_ForceComplete",
        &format!("{ENGAGE_BREAK}{suffix}"),
        next_id,
        x + MCU_GAP * 2.0,
        z,
    );
    brk.set_property("Priority", "2");
    let dump = if seat.engage_dump { "1" } else { "0" };
    brk.set_property("EmergencyOrdnanceDrop", dump);
    brk.set_objects(vec![lead_entity]);
    let mut scrub = mcu(
        "MCU_Deactivate",
        &format!("{ENGAGE_SCRUB}{suffix}"),
        next_id,
        x + MCU_GAP * 2.0,
        z + MCU_GAP,
    );
    scrub.set_targets(route.to_vec());
    scrub.set_objects(route_objects.to_vec());
    let mut air_delay = timer(
        &format!("{ENGAGE_AIR} Delay{suffix}"),
        1.0,
        next_id,
        x + MCU_GAP * 2.0,
        z + MCU_GAP * 2.0,
    );
    let mut air = mcu(
        "MCU_CMD_AttackArea",
        &if seat.engage_route_only {
            format!("{ENGAGE_AIR_ROUTE}{suffix}")
        } else {
            format!("{ENGAGE_AIR}{suffix}")
        },
        next_id,
        target.0,
        target.1,
    );
    air.set_property("AttackGround", "0");
    air.set_property("AttackAir", "1");
    air.set_property("AttackGTargets", "0");
    // On the way in the fight can be anywhere between home and the target:
    // the area reaches past the farthest route point.
    let radius = if seat.engage_route_only {
        f64::from(seat.engage_area_m.max(500.0)).max(reach + ENGAGE_ROUTE_MARGIN_M)
    } else {
        f64::from(seat.engage_area_m.max(500.0))
    };
    air.set_property("AttackArea", format!("{radius:.0}"));
    air.set_property("Time", format!("{fight_s:.0}"));
    air.set_property("Priority", seat.engage_priority.clamp(0, 2).to_string());
    air.set_objects(vec![lead_entity]);
    air_delay.set_targets(vec![air.index.unwrap()]);
    let mut time = timer(
        &format!("{ENGAGE_TIME}{suffix}"),
        fight_s,
        next_id,
        x + MCU_GAP * 2.0,
        z + MCU_GAP * 3.0,
    );
    time.set_targets(vec![home_timer]);
    engage.set_targets(vec![
        brk.index.unwrap(),
        scrub.index.unwrap(),
        air_delay.index.unwrap(),
        time.index.unwrap(),
    ]);
    near.set_targets(vec![engage.index.unwrap()]);
    let mut off = mcu(
        "MCU_Deactivate",
        &format!("Deactivate Engage{suffix}"),
        next_id,
        x,
        z - MCU_GAP,
    );
    let near_id = near.index.unwrap();
    off.set_targets(vec![near_id]);
    let ids = vec![
        near_id,
        engage.index.unwrap(),
        air_delay.index.unwrap(),
        time.index.unwrap(),
    ];
    EngageWiring {
        off_id: off.index.unwrap(),
        cleanup: ids.clone(),
        arm: vec![near_id],
        scrub: ids,
        logic: vec![near, engage, brk, scrub, air_delay, time, off],
        orders: vec![air],
    }
}

struct AbortWiring {
    logic: Vec<Il2Entity>,
    /// Deactivate ABORT: pulsed once the flight leaves the target.
    off_id: i32,
    /// Turned off by Deactivate Units on cleanup (MCU targets).
    cleanup: Vec<i32>,
    /// Pulsed by the first route Goto: start of counting (enemy gate).
    arm: Vec<i32>,
}

/// What a lead's abort counts.
struct AbortSpec<'a> {
    losses: u32,
    on_damage: bool,
    drop: bool,
    rtb_s: f32,
    /// Count only while an enemy aircraft is this close to the lead. 0 = always.
    enemy_m: f32,
    /// The other side's `PlaneCoalitions`.
    enemy_coalitions: &'a str,
}

/// Abort on losses. OnKilled (and OnDamaged when asked) on each aircraft
/// feeds its own one-shot counter, then a stagger timer (50 ms apart, so
/// losses in the same moment all count), then `Abort Losses`. At `losses` it
/// pulses `ABORT`: emergency ordnance drop on the lead, scrub the route, and
/// after [`ABORT_RTB_DELAY_S`] the Goto home the strike already uses.
///
/// With `enemy_m`, `Abort Losses` counts only while an enemy aircraft is that
/// close to the lead: `Abort Enemy Near` switches it on, `Abort Enemy Away`
/// (50 m further) switches it off, and each re-arms the other, as the
/// developers' IL-10 raid does with its 2500 / 2550 m proximities.
///
/// Activate / Deactivate link MCUs through Targets and Complex Triggers
/// through Objects, as the developers' files do.
#[allow(clippy::too_many_arguments)]
fn wire_abort(
    spec: &AbortSpec,
    flight: &[usize],
    placed: &mut [PlacedUnit],
    lead: usize,
    route: &[i32],
    route_objects: &[i32],
    home_timer: i32,
    suffix: &str,
    next_id: &mut i32,
    at: (f64, f64),
    y: f64,
) -> AbortWiring {
    let (x, z) = at;
    let need = spec.losses.clamp(1, flight.len().max(1) as u32) as i32;
    let mut count = counter(&format!("{ABORT_LOSSES}{suffix}"), need, 0, next_id, x, z);
    let mut abort = timer(&format!("{ABORT}{suffix}"), 0.1, next_id, x + MCU_GAP, z);
    let mut drop = mcu(
        "MCU_CMD_ForceComplete",
        &format!("{ABORT_DROP}{suffix}"),
        next_id,
        x + MCU_GAP * 2.0,
        z,
    );
    drop.set_property("Priority", "2");
    drop.set_property("EmergencyOrdnanceDrop", if spec.drop { "1" } else { "0" });
    drop.set_objects(vec![placed[lead].entity_id]);
    let mut scrub = mcu(
        "MCU_Deactivate",
        &format!("{ABORT_SCRUB}{suffix}"),
        next_id,
        x + MCU_GAP * 2.0,
        z + MCU_GAP,
    );
    scrub.set_targets(route.to_vec());
    scrub.set_objects(route_objects.to_vec());
    let mut rtb = timer(
        &format!("{ABORT_RTB}{suffix}"),
        f64::from(spec.rtb_s.max(0.1)),
        next_id,
        x + MCU_GAP * 2.0,
        z + MCU_GAP * 2.0,
    );
    rtb.set_targets(vec![home_timer]);
    let count_id = count.index.unwrap();
    let abort_id = abort.index.unwrap();
    let rtb_id = rtb.index.unwrap();
    abort.set_targets(vec![drop.index.unwrap(), scrub.index.unwrap(), rtb_id]);
    count.set_targets(vec![abort_id]);
    let mut off = mcu(
        "MCU_Deactivate",
        &format!("Deactivate {ABORT}{suffix}"),
        next_id,
        x + MCU_GAP,
        z - MCU_GAP,
    );
    let mut off_targets = vec![count_id, abort_id, rtb_id];
    let mut cleanup = vec![count_id, abort_id, rtb_id];
    let mut arm = Vec::new();
    let mut gate_logic = Vec::new();
    if spec.enemy_m > 0.0 {
        let d = f64::from(spec.enemy_m);
        let gx = x - MCU_GAP * 2.0;
        let mut near = proximity_mcu(&format!("Abort Enemy Near{suffix}"), d, next_id, gx, y, z);
        let mut away = proximity_mcu(
            &format!("Abort Enemy Away{suffix}"),
            d + 50.0,
            next_id,
            gx,
            y,
            z + MCU_GAP,
        );
        away.set_property("Closer", "0");
        for p in [&mut near, &mut away] {
            p.set_objects(vec![placed[lead].entity_id]);
            p.set_property("PlaneCoalitions", spec.enemy_coalitions.to_string());
        }
        let (near_id, away_id) = (near.index.unwrap(), away.index.unwrap());
        let mut switch = |kind: &str, name: String, target: i32, row: f64| {
            let mut m = mcu(kind, &name, next_id, gx - MCU_GAP, z + MCU_GAP * row);
            m.set_targets(vec![target]);
            m
        };
        let count_on = switch(
            "MCU_Activate",
            format!("Activate {ABORT_LOSSES}{suffix}"),
            count_id,
            0.0,
        );
        let count_off = switch(
            "MCU_Deactivate",
            format!("Deactivate {ABORT_LOSSES}{suffix}"),
            count_id,
            1.0,
        );
        let near_on = switch(
            "MCU_Activate",
            format!("Activate Abort Enemy Near{suffix}"),
            near_id,
            2.0,
        );
        let near_off = switch(
            "MCU_Deactivate",
            format!("Deactivate Abort Enemy Near{suffix}"),
            near_id,
            3.0,
        );
        let away_on = switch(
            "MCU_Activate",
            format!("Activate Abort Enemy Away{suffix}"),
            away_id,
            4.0,
        );
        let away_off = switch(
            "MCU_Deactivate",
            format!("Deactivate Abort Enemy Away{suffix}"),
            away_id,
            5.0,
        );
        let mut watch_near = timer(
            &format!("Abort Watch Near{suffix}"),
            1.0,
            next_id,
            gx,
            z - MCU_GAP,
        );
        watch_near.set_targets(vec![near_id]);
        let mut watch_away = timer(
            &format!("Abort Watch Away{suffix}"),
            1.0,
            next_id,
            gx,
            z + MCU_GAP * 2.0,
        );
        watch_away.set_targets(vec![away_id]);
        near.set_targets(vec![
            count_on.index.unwrap(),
            near_off.index.unwrap(),
            away_on.index.unwrap(),
            watch_away.index.unwrap(),
        ]);
        away.set_targets(vec![
            count_off.index.unwrap(),
            away_off.index.unwrap(),
            near_on.index.unwrap(),
            watch_near.index.unwrap(),
        ]);
        // Counting starts off; the first enemy inside the distance turns it on.
        arm.extend([count_off.index.unwrap(), watch_near.index.unwrap()]);
        off_targets.extend([near_id, away_id]);
        cleanup.extend([near_id, away_id]);
        gate_logic.extend([
            near, away, count_on, count_off, near_on, near_off, away_on, away_off, watch_near,
            watch_away,
        ]);
    }
    off.set_targets(off_targets);
    let off_id = off.index.unwrap();
    let mut logic = vec![count, abort, drop, scrub, rtb, off];
    logic.extend(gate_logic);
    for (k, &i) in flight.iter().enumerate() {
        let row = z + MCU_GAP * (3.0 + k as f64);
        let mut once = counter(
            &format!("{ABORT_LOSS}{}{suffix}", k + 1),
            1,
            0,
            next_id,
            x - MCU_GAP,
            row,
        );
        let mut tick = timer(
            &format!("{ABORT_TICK}{}{suffix}", k + 1),
            ABORT_STAGGER_S * k as f64,
            next_id,
            x,
            row,
        );
        tick.set_targets(vec![count_id]);
        once.set_targets(vec![tick.index.unwrap()]);
        let once_id = once.index.unwrap();
        attach_event(
            &mut placed[i].entity,
            EntityEvent::OnKilled.type_id(),
            once_id,
        );
        if spec.on_damage {
            attach_event(
                &mut placed[i].entity,
                EntityEvent::OnDamaged.type_id(),
                once_id,
            );
        }
        logic.push(once);
        logic.push(tick);
    }
    AbortWiring {
        logic,
        off_id,
        cleanup,
        arm,
    }
}

struct BingoExitWiring {
    logic: Vec<Il2Entity>,
    /// `Out of Bombs`: the counter that leaves the target.
    count_id: i32,
    /// `Deactivate Out of Bombs`: pulsed when the Time on Target runs out.
    off_id: i32,
}

/// Leave the target early, as the developers' IL-10 raid does: each
/// aircraft's OnPlaneBingoBombs (OnPlaneBingoMainMG with `guns`, named
/// `Out of Ammo`) or OnKilled counts once (one-shot counter,
/// 50 ms stagger) into `Out of Bombs` (the flight size). When every aircraft
/// is out of bombs or lost it pulses what the Time on Target would have
/// pulsed (`exit`) and switches the Time on Target timer off.
#[allow(clippy::too_many_arguments)]
fn wire_bingo_exit(
    flight: &[usize],
    placed: &mut [PlacedUnit],
    tot_id: i32,
    exit: &[i32],
    guns: bool,
    count: u32,
    suffix: &str,
    next_id: &mut i32,
    at: (f64, f64),
) -> BingoExitWiring {
    let (x, z) = at;
    let (label, bingo) = if guns {
        (OUT_OF_AMMO, EntityEvent::OnPlaneBingoMainMG)
    } else {
        (OUT_OF_BOMBS, EntityEvent::OnPlaneBingoBombs)
    };
    let size = flight.len().max(1) as u32;
    let n = if count == 0 {
        size
    } else {
        count.clamp(1, size)
    } as i32;
    let mut count = counter(&format!("{label}{suffix}"), n, 0, next_id, x, z);
    let mut stop_tot = mcu(
        "MCU_Deactivate",
        &format!("{label} Stop TOT{suffix}"),
        next_id,
        x + MCU_GAP,
        z,
    );
    stop_tot.set_targets(vec![tot_id]);
    let mut targets = exit.to_vec();
    targets.push(stop_tot.index.unwrap());
    count.set_targets(targets);
    let count_id = count.index.unwrap();
    let mut off = mcu(
        "MCU_Deactivate",
        &format!("Deactivate {label}{suffix}"),
        next_id,
        x + MCU_GAP,
        z - MCU_GAP,
    );
    off.set_targets(vec![count_id]);
    let off_id = off.index.unwrap();
    let mut logic = vec![count, stop_tot, off];
    for (k, &i) in flight.iter().enumerate() {
        let row = z + MCU_GAP * (1.0 + k as f64);
        let mut once = counter(
            &format!("{label} {}{suffix}", k + 1),
            1,
            0,
            next_id,
            x - MCU_GAP * 2.0,
            row,
        );
        let mut tick = timer(
            &format!("{label} Tick {}{suffix}", k + 1),
            ABORT_STAGGER_S * k as f64,
            next_id,
            x - MCU_GAP,
            row,
        );
        tick.set_targets(vec![count_id]);
        once.set_targets(vec![tick.index.unwrap()]);
        let once_id = once.index.unwrap();
        attach_event(&mut placed[i].entity, bingo.type_id(), once_id);
        attach_event(
            &mut placed[i].entity,
            EntityEvent::OnKilled.type_id(),
            once_id,
        );
        logic.push(once);
        logic.push(tick);
    }
    BingoExitWiring {
        logic,
        count_id,
        off_id,
    }
}

fn proximity_mcu(
    name: &str,
    distance: f64,
    next_id: &mut i32,
    x: f64,
    y: f64,
    z: f64,
) -> Il2Entity {
    let mut e = mcu("MCU_Proximity", name, next_id, x, z);
    e.set_property("YPos", format!("{y:.3}"));
    e.set_property("Distance", format!("{distance:.0}"));
    e.set_property("Closer", "1");
    e
}

/// Waypoint bubble in metres.
///
/// `Area` is the radius the editor stores on `MCU_Waypoint`. `Radius`,
/// `Size`, and `Zone` are read only when `Area` is absent.
fn waypoint_bubble_m(wp: &Il2Entity) -> Option<f64> {
    for key in ["Area", "Radius", "Size", "Zone"] {
        let Some(raw) = wp.property(key) else {
            continue;
        };
        if let Ok(v) = raw.trim().trim_matches('"').parse::<f64>() {
            return Some(v);
        }
    }
    None
}

/// Strike time on target starts from a proximity over the target, not from
/// the IP waypoint. A second proximity at WP 2, armed when the flight is
/// sent home, pulses MISSION END. FAILSAFE IP and FAILSAFE WP2 bound the two legs.
fn wire_strike_package(
    opts: &TemplateOptions,
    placed: &mut [PlacedUnit],
    emitted: &mut [Vec<EmittedOrder>],
    waypoints: &mut [Il2Entity],
    mission_end_id: i32,
    next_id: &mut i32,
    pulse_out: &mut Il2Entity,
    deactivate_units: &mut Il2Entity,
    mut activate: Option<&mut Il2Entity>,
    mut spawn: Option<&mut Il2Entity>,
    mut delete: Option<&mut Il2Entity>,
) -> StrikeWiring {
    let mut extra = Vec::new();
    let mut extra_orders = Vec::new();
    let mut units = Vec::new();
    let mut package_n = 0usize;
    // Bombs Away flights per (country, bomber scripts): two or more share a
    // trigger filter, so each one also lists its own aircraft by name.
    let bomb_key = |si: usize| -> Option<(i32, Vec<String>)> {
        if !receives_orders(&opts.seats, si) {
            return None;
        }
        let layout = strike_home_layout(&emitted[si])?;
        let tot = opts.seats[si].orders.get(emitted[si][layout.tot].source_index)?;
        if !tot.bombs_start {
            return None;
        }
        let mut scripts: Vec<String> = flight_planes(&opts.seats, si)
            .iter()
            .map(|&i| opts.seats[i].unit.script.trim_matches('"').to_ascii_lowercase())
            .collect();
        scripts.sort();
        scripts.dedup();
        Some((opts.seats[si].country, scripts))
    };
    let bomb_keys: Vec<Option<(i32, Vec<String>)>> = (0..emitted.len()).map(bomb_key).collect();
    // Each flight that reports home. Two or more go through FLIGHTS HOME.
    let mut homes: Vec<FlightHome> = Vec::new();
    for si in 0..emitted.len() {
        if !receives_orders(&opts.seats, si) {
            continue;
        }
        let Some(layout) = strike_home_layout(&emitted[si]) else {
            continue;
        };
        let tot_src = emitted[si][layout.tot].source_index;
        let tot_spec = opts.seats[si].orders.get(tot_src);
        let bombs = tot_spec.is_some_and(|o| o.bombs_start);
        let prox = tot_spec.is_some_and(|o| o.proximity_start);
        let bingo_exit = tot_spec.is_some_and(|o| o.bingo_exit);
        if !bombs
            && !prox
            && !bingo_exit
            && !tot_spec.is_some_and(|o| o.leg_failsafes)
            && opts.seats[si].abort_losses == 0
            && opts.seats[si].engage_enemy_m <= 0.0
        {
            continue;
        }
        let triggered = bombs || prox;
        // A waypoint starts the time, and failsafes bound the legs.
        let bounded = !triggered && tot_spec.is_some_and(|o| o.leg_failsafes);
        // What the Time on Target pulses when it runs out (the next order).
        let exit_targets: Vec<i32> = emitted[si][layout.tot].delay.targets.clone();
        // Heavy strike: IP, then the bomb-run hop, then the AttackArea. A
        // waypoint-started strike may put an action hop there too (IL-10).
        let two_hops = layout.ip > 0 && emitted[si][layout.ip - 1].goto_wp.is_some();
        let (ip_step, run_step) = if (bombs || !triggered) && two_hops {
            (layout.ip - 1, Some(layout.ip))
        } else {
            (layout.ip, None)
        };
        package_n += 1;
        let suffix = if package_n == 1 {
            String::new()
        } else {
            format!(" {package_n}")
        };
        let tot_id = emitted[si][layout.tot].delay.index.unwrap();
        let home_timer = emitted[si][layout.home].delay.index.unwrap();
        let ip_wp = emitted[si][ip_step].goto_wp.unwrap().max(1) as usize - 1;
        let home_wp = emitted[si][layout.home].goto_wp.unwrap().max(1) as usize - 1;
        let run_wp = run_step
            .and_then(|r| emitted[si][r].goto_wp)
            .map(|n| n.max(1) as usize - 1);
        if ip_wp >= waypoints.len()
            || home_wp >= waypoints.len()
            || run_wp.is_some_and(|r| r >= waypoints.len())
        {
            continue;
        }
        let flight: Vec<usize> = flight_planes(&opts.seats, si);
        let wp1_id = waypoints[ip_wp].index.unwrap();
        let run_wp_id = run_wp.and_then(|r| waypoints[r].index);
        let y = f64::from(opts.seats[si].altitude);
        let enemy = if western_country(opts.seats[si].country) {
            "[1]"
        } else {
            "[2]"
        };
        if !triggered && !bounded {
            // Waypoint-started Time on Target without failsafes: only the
            // leave-early exit and abort.
            // The Time on Target timer too: an aborted flight must not be
            // sent through the post-attack orders again when it runs out.
            let mut route = vec![wp1_id];
            route.extend(run_wp_id);
            route.push(emitted[si][layout.tot].delay.index.unwrap());
            let at = emitted[si][layout.tot]
                .delay
                .pos_xz()
                .unwrap_or((ORIGIN_X, ORIGIN_Z));
            let target = emitted[si][layout.attack]
                .cmd
                .as_ref()
                .and_then(|c| c.pos_xz())
                .unwrap_or((ORIGIN_X, ORIGIN_Z));
            let reach = route_reach(&emitted[si], waypoints, target);
            let (logic, orders) = wire_flight_extras(
                opts,
                si,
                &flight,
                placed,
                emitted,
                ip_step,
                layout.attack,
                layout.tot,
                &route,
                &[],
                home_timer,
                &exit_targets,
                None,
                deactivate_units,
                &suffix,
                next_id,
                (at.0, at.1 + MCU_GAP * 3.0),
                target,
                reach,
                y,
                enemy,
            );
            extra.extend(logic);
            extra_orders.extend(orders);
            continue;
        }
        let attack_s: f64 = emitted[si][layout.attack]
            .cmd
            .as_ref()
            .and_then(|c| c.property("Time"))
            .and_then(|s| s.parse().ok())
            .unwrap_or(f64::from(HEAVY_ATTACK_S));
        let radius: f64 = emitted[si][layout.attack]
            .cmd
            .as_ref()
            .and_then(|c| c.property("AttackArea"))
            .and_then(|s| s.parse().ok())
            .unwrap_or(f64::from(DEFAULT_ATTACK_AREA_M));
        let (ax, az) = emitted[si][layout.attack]
            .cmd
            .as_ref()
            .and_then(|c| c.pos_xz())
            .unwrap_or((ORIGIN_X, ORIGIN_Z));
        let (ip_x, ip_z) = waypoints[ip_wp].pos_xz().unwrap_or((ORIGIN_X, ORIGIN_Z));
        let (home_x, home_z) = waypoints[home_wp].pos_xz().unwrap_or((ORIGIN_X, ORIGIN_Z));
        // Each leg at the speed its waypoint asks for.
        let speed_of = |wp: &Il2Entity| {
            wp.property("Speed")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(f64::from(opts.waypoint_speed))
        };
        // Bounded legs: one timer until the attack starts, so it also covers
        // the hop from the IP to the target.
        let run_leg = if bounded && run_wp.is_some() {
            horiz_m((ip_x, ip_z), (ax, az))
        } else {
            0.0
        };
        let ip_s = failsafe_seconds(
            horiz_m((home_x, home_z), (ip_x, ip_z)) + run_leg,
            speed_of(&waypoints[ip_wp]),
            2.0,
        );
        let home_leg =
            horiz_m((ax, az), (home_x, home_z)).max(horiz_m((ip_x, ip_z), (home_x, home_z)));
        let wp2_s = failsafe_seconds(home_leg, speed_of(&waypoints[home_wp]), 3.0);
        let (tx, tz) = emitted[si][ip_step]
            .delay
            .pos_xz()
            .unwrap_or((ORIGIN_X, ORIGIN_Z));
        let (hx, hz) = emitted[si][layout.home]
            .delay
            .pos_xz()
            .unwrap_or((ORIGIN_X, ORIGIN_Z));

        let mut failsafe_ip = timer(
            &format!("{FAILSAFE_IP}{suffix}"),
            ip_s,
            next_id,
            tx,
            tz + MCU_GAP,
        );
        let mut failsafe_wp2 = timer(
            &format!("{FAILSAFE_WP2}{suffix}"),
            wp2_s,
            next_id,
            hx,
            hz + MCU_GAP,
        );
        let mut scrub_wp = mcu(
            "MCU_Deactivate",
            &format!("Scrub WP {}", ip_wp + 1),
            next_id,
            tx,
            tz + MCU_GAP * 2.0,
        );
        let mut scrubbed = vec![wp1_id];
        scrubbed.extend(run_wp_id);
        scrub_wp.set_targets(scrubbed);
        failsafe_ip.set_targets(vec![home_timer, scrub_wp.index.unwrap()]);

        let mut off_ip = mcu(
            "MCU_Deactivate",
            &format!("Deactivate {FAILSAFE_IP}{suffix}"),
            next_id,
            tx + MCU_GAP,
            tz,
        );
        off_ip.set_targets(vec![failsafe_ip.index.unwrap()]);

        let mut off_wp2 = mcu(
            "MCU_Deactivate",
            &format!("Deactivate {FAILSAFE_WP2}{suffix}"),
            next_id,
            hx + MCU_GAP,
            hz,
        );
        off_wp2.set_targets(vec![failsafe_wp2.index.unwrap()]);
        failsafe_wp2.set_targets(vec![mission_end_id]);

        // The flight's own side. 5xx (USSR, DPRK, PRC) is Eastern [1].
        // 6xx (USA) is Western [2]. The fake object's Country is the other side.
        let coalitions = if western_country(opts.seats[si].country) {
            "[2]"
        } else {
            "[1]"
        };
        // What turns the flight for home at the target: the Bombs Away gate
        // or the Time on Target proximity. A started Time on Target ends abort.
        let mut tot_starter: Option<Il2Entity>;
        let mut target_ids: Vec<i32> = Vec::new();
        let mut target_objects: Vec<i32> = Vec::new();
        if bombs {
            let arm_wp = run_wp.unwrap_or(ip_wp);
            let mut scripts: Vec<String> = Vec::new();
            for &i in &flight {
                let sc = opts.seats[i]
                    .unit
                    .script
                    .trim_matches('"')
                    .to_ascii_lowercase();
                if !scripts.contains(&sc) {
                    scripts.push(sc);
                }
            }
            let tot_order = &opts.seats[si].orders[tot_src];
            let ct_radius = f64::from(tot_order.bombs_radius_m.max(100.0));
            let shared = bomb_keys[si].is_some()
                && bomb_keys.iter().filter(|k| **k == bomb_keys[si]).count() > 1;
            let object_names = if shared {
                flight_object_names(placed, &flight)
            } else {
                Vec::new()
            };
            let mut ct = bombs_away_trigger(
                &format!("{BOMBS_AWAY}{suffix}"),
                ct_radius,
                opts.seats[si].country,
                &scripts,
                &object_names,
                next_id,
                ax,
                az,
            );
            let ct_id = ct.index.unwrap();
            let mut gate = counter(
                &format!("{BOMBS_AWAY_ONCE}{suffix}"),
                1,
                0,
                next_id,
                ax + MCU_GAP,
                az,
            );
            let gate_id = gate.index.unwrap();
            attach_event(&mut ct, CT_EVENT_DROPPED_BOMBS, gate_id);
            let mut arm = mcu(
                "MCU_Activate",
                &format!("Arm {BOMBS_AWAY}{suffix}"),
                next_id,
                ax - MCU_GAP,
                az,
            );
            arm.set_objects(vec![ct_id]);
            let mut off_ct = mcu(
                "MCU_Deactivate",
                &format!("Deactivate {BOMBS_AWAY}{suffix}"),
                next_id,
                ax + MCU_GAP * 2.0,
                az,
            );
            off_ct.set_objects(vec![ct_id]);
            let mut failsafe_target = timer(
                &format!("{FAILSAFE_TARGET}{suffix}"),
                attack_s.max(1.0) + f64::from(tot_order.bombs_failsafe_s.max(0.0)),
                next_id,
                ax - MCU_GAP,
                az + MCU_GAP,
            );
            failsafe_target.set_targets(vec![gate_id]);
            let mut off_failsafe_target = mcu(
                "MCU_Deactivate",
                &format!("Deactivate {FAILSAFE_TARGET}{suffix}"),
                next_id,
                ax + MCU_GAP * 2.0,
                az + MCU_GAP,
            );
            off_failsafe_target.set_targets(vec![failsafe_target.index.unwrap()]);
            gate.set_targets(vec![
                tot_id,
                off_ct.index.unwrap(),
                off_failsafe_target.index.unwrap(),
            ]);
            // Linked to the bombers themselves as well: the first one out of
            // bombs opens the gate, wherever it let them go.
            for &i in &flight {
                attach_event(
                    &mut placed[i].entity,
                    EntityEvent::OnPlaneBingoBombs.type_id(),
                    gate_id,
                );
            }
            let kept: Vec<i32> = waypoints[arm_wp]
                .targets
                .iter()
                .copied()
                .filter(|id| *id != tot_id)
                .collect();
            waypoints[arm_wp].set_targets(kept);
            push_target(&mut waypoints[arm_wp], arm.index.unwrap());
            push_target(&mut waypoints[arm_wp], failsafe_target.index.unwrap());
            push_object(deactivate_units, ct_id);
            push_target(deactivate_units, failsafe_target.index.unwrap());
            target_objects.push(ct_id);
            target_ids.extend([gate_id, failsafe_target.index.unwrap()]);
            extra.extend([ct, arm, off_ct, failsafe_target, off_failsafe_target]);
            tot_starter = Some(gate);
        } else if bounded {
            tot_starter = None;
        } else {
            let mut prox = proximity_mcu(
                &format!("{TOT_PROX}{suffix}"),
                radius * 0.5,
                next_id,
                ax,
                y,
                az,
            );
            let (fake, fake_entity) = strike_fake_object(
                &format!("Fake Object{suffix}"),
                opposite_country(opts.seats[si].country),
                ax,
                az,
                next_id,
            );
            let fake_entity_id = fake_entity.index.unwrap();
            let prox_id = prox.index.unwrap();
            prox.set_objects(vec![placed[si].entity_id, fake_entity_id]);
            prox.set_property("PlaneCoalitions", coalitions.to_string());
            push_target(pulse_out, prox_id);
            push_target(deactivate_units, prox_id);
            push_object(deactivate_units, fake_entity_id);
            if let Some(a) = activate.as_mut() {
                push_object(a, fake_entity_id);
            }
            if let Some(s) = spawn.as_mut() {
                push_object(s, fake_entity_id);
            }
            if let Some(d) = delete.as_mut() {
                push_object(d, fake_entity_id);
            }
            units.push(fake);
            units.push(fake_entity);
            let mut off_prox = mcu(
                "MCU_Deactivate",
                &format!("Deactivate {TOT_PROX}{suffix}"),
                next_id,
                ax,
                az + MCU_GAP,
            );
            off_prox.set_targets(vec![prox.index.unwrap()]);
            prox.set_targets(vec![tot_id, off_prox.index.unwrap()]);
            target_ids.push(prox.index.unwrap());
            tot_starter = Some(prox);
            extra.push(off_prox);
        }

        // Distance reads WP 2's MCU_Waypoint `Area` (the waypoint radius) and
        // adds 100 m. `Radius`, `Size`, and `Zone` are used only when `Area`
        // is missing. No radius means the bubble is 100 m around the point.
        let wp2_distance = waypoint_bubble_m(&waypoints[home_wp]).unwrap_or(0.0) + 100.0;
        // The mark sits on the ground and the flight passes above it: the
        // proximity reaches up to the flight's height, or it never fires.
        let wp2_distance = wp2_distance.hypot(y);
        let mut home_prox = proximity_mcu(
            &format!("{WP2_PROX}{suffix}"),
            wp2_distance,
            next_id,
            home_x,
            y,
            home_z,
        );
        let (home_fake, home_fake_entity) = strike_fake_object(
            &format!("{WP2_FAKE}{suffix}"),
            opts.seats[si].country,
            home_x,
            home_z,
            next_id,
        );
        let home_fake_entity_id = home_fake_entity.index.unwrap();
        let home_prox_id = home_prox.index.unwrap();
        home_prox.set_objects(vec![placed[si].entity_id, home_fake_entity_id]);
        // No PlaneCoalitions: the distance is between the two linked objects.
        // With one, the game takes any aircraft of that side near either
        // object instead, so a friendly fighter beside the bombers ended the
        // mission as soon as they were sent home (2026-12-15 flight logs).
        // Not armed here. The flight spawns on WP 2, so PULSE OUT would end
        // the mission before the aircraft leave. The home-leg delay arms it.
        push_target(deactivate_units, home_prox_id);
        push_object(deactivate_units, home_fake_entity_id);
        if let Some(a) = activate.as_mut() {
            push_object(a, home_fake_entity_id);
        }
        if let Some(s) = spawn.as_mut() {
            push_object(s, home_fake_entity_id);
        }
        if let Some(d) = delete.as_mut() {
            push_object(d, home_fake_entity_id);
        }
        units.push(home_fake);
        units.push(home_fake_entity);
        let mut off_home_prox = mcu(
            "MCU_Deactivate",
            &format!("Deactivate {WP2_PROX}{suffix}"),
            next_id,
            home_x,
            home_z + MCU_GAP,
        );
        off_home_prox.set_targets(vec![home_prox_id]);
        // MISSION END runs the short cleanup (Force Complete, Deactivate
        // Units, and the end timer the next plan listens to). The self
        // deactivate turns this proximity off. Deactivate FAILSAFE WP2 stops
        // that long timer from pulsing MISSION END a second time: Force
        // Complete cancels the waypoint before the waypoint can do it.
        home_prox.set_targets(vec![
            mission_end_id,
            off_home_prox.index.unwrap(),
            off_wp2.index.unwrap(),
        ]);

        push_target(&mut emitted[si][ip_step].delay, failsafe_ip.index.unwrap());
        push_target(
            &mut emitted[si][layout.home].delay,
            failsafe_wp2.index.unwrap(),
        );
        push_target(&mut emitted[si][layout.home].delay, home_prox_id);
        if prox && !bombs {
            let kept: Vec<i32> = waypoints[ip_wp]
                .targets
                .iter()
                .copied()
                .filter(|id| *id != tot_id)
                .collect();
            waypoints[ip_wp].set_targets(kept);
        }
        let out_done = run_wp.filter(|_| bounded).unwrap_or(ip_wp);
        push_target(&mut waypoints[out_done], off_ip.index.unwrap());
        push_target(&mut waypoints[home_wp], off_wp2.index.unwrap());

        let mut route: Vec<i32> = vec![wp1_id];
        route.extend(run_wp_id);
        route.push(failsafe_ip.index.unwrap());
        if bounded {
            // An aborted flight must not be sent through the post-attack
            // orders again when its time runs out.
            route.push(tot_id);
        }
        route.extend(target_ids.iter().copied());
        let reach = route_reach(&emitted[si], waypoints, (ax, az));
        let (logic, orders) = wire_flight_extras(
            opts,
            si,
            &flight,
            placed,
            emitted,
            ip_step,
            layout.attack,
            layout.tot,
            &route,
            &target_objects,
            home_timer,
            &exit_targets,
            tot_starter.as_mut(),
            deactivate_units,
            &suffix,
            next_id,
            (tx, tz + MCU_GAP * 4.0),
            (ax, az),
            reach,
            y,
            enemy,
        );
        extra.extend(logic);
        extra_orders.extend(orders);

        homes.push(FlightHome {
            seat: si,
            prox: home_prox_id,
            failsafe: failsafe_wp2.index.unwrap(),
            flight: flight.clone(),
            suffix: suffix.clone(),
            at: (home_x, home_z),
        });
        extra.extend([failsafe_ip, failsafe_wp2, scrub_wp, off_ip, off_wp2]);
        extra.extend(tot_starter);
        extra.extend([home_prox, off_home_prox]);
    }
    let mut gated = Vec::new();
    if homes.len() >= 2 {
        let (gx, gz) = homes[0].at;
        let mut all_home = counter(
            FLIGHTS_HOME,
            homes.len() as i32,
            0,
            next_id,
            gx + MCU_GAP * 2.0,
            gz - MCU_GAP,
        );
        all_home.set_targets(vec![mission_end_id]);
        let all_home_id = all_home.index.unwrap();
        for FlightHome {
            seat,
            prox: prox_id,
            failsafe: failsafe_id,
            flight,
            suffix,
            at: (hx, hz),
        } in &homes
        {
            // One-shot: home, the long failsafe, or the whole flight lost.
            let mut done = counter(
                &format!("{FLIGHT_DONE}{suffix}"),
                1,
                0,
                next_id,
                hx + MCU_GAP * 2.0,
                hz + MCU_GAP,
            );
            let mut force = mcu(
                "MCU_CMD_ForceComplete",
                &format!("{FLIGHT_FORCE}{suffix}"),
                next_id,
                hx + MCU_GAP * 3.0,
                hz + MCU_GAP,
            );
            force.set_property("Priority", "2");
            force.set_property("EmergencyOrdnanceDrop", "0");
            force.set_objects(vec![placed[*seat].entity_id]);
            let mut off = mcu(
                "MCU_Deactivate",
                &format!("{FLIGHT_DEACTIVATE}{suffix}"),
                next_id,
                hx + MCU_GAP * 4.0,
                hz + MCU_GAP * 2.0,
            );
            off.set_objects(flight.iter().map(|&i| placed[i].entity_id).collect());
            let mut cleanup = timer(
                &format!("{FLIGHT_CLEANUP}{suffix}"),
                DELAYED_END_TIME,
                next_id,
                hx + MCU_GAP * 3.0,
                hz + MCU_GAP * 2.0,
            );
            cleanup.set_targets(vec![off.index.unwrap()]);
            done.set_targets(vec![
                all_home_id,
                force.index.unwrap(),
                cleanup.index.unwrap(),
            ]);
            let done_id = done.index.unwrap();
            let mut lost = counter(
                &format!("{FLIGHT_LOST}{suffix}"),
                flight.len().max(1) as i32,
                0,
                next_id,
                hx + MCU_GAP * 2.0,
                hz + MCU_GAP * 2.0,
            );
            lost.set_targets(vec![done_id]);
            let lost_id = lost.index.unwrap();
            for &i in flight {
                attach_event(
                    &mut placed[i].entity,
                    EntityEvent::OnKilled.type_id(),
                    lost_id,
                );
            }
            // Arrival at home runs Mission Complete; it ends this flight only.
            for step in emitted[*seat].iter_mut().filter(|s| s.mission_complete) {
                let retargeted: Vec<i32> = step
                    .delay
                    .targets
                    .iter()
                    .map(|&t| if t == mission_end_id { done_id } else { t })
                    .collect();
                step.delay.set_targets(retargeted);
            }
            for e in extra.iter_mut() {
                if e.index == Some(*prox_id) || e.index == Some(*failsafe_id) {
                    let retargeted: Vec<i32> = e
                        .targets
                        .iter()
                        .map(|&t| if t == mission_end_id { done_id } else { t })
                        .collect();
                    e.set_targets(retargeted);
                }
            }
            gated.extend(flight.iter().copied());
            extra.extend([done, lost, force, cleanup, off]);
        }
        extra.push(all_home);
    }
    StrikeWiring {
        logic: extra,
        units,
        gated,
        orders: extra_orders,
    }
}

/// One strike flight's home report, for the FLIGHTS HOME gate.
struct FlightHome {
    seat: usize,
    prox: i32,
    failsafe: i32,
    flight: Vec<usize>,
    suffix: String,
    at: (f64, f64),
}

/// The aircraft names of a flight, when no aircraft outside it shares one.
/// Empty when a name repeats, so a filter never matches the wrong flight.
fn flight_object_names(placed: &[PlacedUnit], flight: &[usize]) -> Vec<String> {
    let names: Vec<String> = flight
        .iter()
        .filter_map(|&i| placed.get(i)?.object.name().map(str::to_string))
        .collect();
    if names.len() != flight.len() {
        return Vec::new();
    }
    let clash = placed.iter().enumerate().any(|(i, unit)| {
        !flight.contains(&i)
            && unit
                .object
                .name()
                .is_some_and(|n| names.iter().any(|own| own == n))
    });
    let repeated = (1..names.len()).any(|k| names[..k].contains(&names[k]));
    if clash || repeated {
        Vec::new()
    } else {
        names
    }
}

fn previous_cmd_id(steps: &[EmittedOrder], before: usize, block: &str) -> Option<i32> {
    steps[..before].iter().rev().find_map(|s| {
        s.cmd
            .as_ref()
            .filter(|c| c.block_type == block)
            .and_then(|c| c.index)
    })
}

/// Command `Objects` are the unit's `MCU_TR_Entity` (the plane's `LinkTrId`),
/// not the world-object index. The Il-10 strike that crashes the editor
/// links its formation to that entity; the link is a real plane. An empty
/// `Objects` list is an MCU that was exported with nothing selected.
fn command_object_ids(order: &OrderSpec, owner: usize, placed: &[PlacedUnit]) -> Vec<i32> {
    let mut ids = Vec::new();
    if owner < placed.len() {
        ids.push(placed[owner].entity_id);
    }
    for &si in &order.shared_with {
        if si == owner || si >= placed.len() {
            continue;
        }
        let eid = placed[si].entity_id;
        if !ids.contains(&eid) {
            ids.push(eid);
        }
    }
    ids
}

fn place_unit(
    seat: &TemplateSeat,
    index: usize,
    x: f64,
    y: f64,
    z: f64,
    per_group: usize,
    heading: Option<f64>,
    next_id: &mut i32,
) -> Result<PlacedUnit, String> {
    let spec = &seat.unit;
    let (mut object, _) = duplicate_template(&spec.object, next_id);
    let (mut entity, _) = duplicate_template(&spec.entity, next_id);
    let object_id = object.index.ok_or("unit prototype has no Index")?;
    let entity_id = entity.index.ok_or("entity prototype has no Index")?;

    object.set_property("LinkTrId", entity_id.to_string());
    object.set_property("XPos", format!("{x:.3}"));
    object.set_property("YPos", format!("{y:.3}"));
    object.set_property("ZPos", format!("{z:.3}"));
    if let Some(h) = heading {
        object.set_existing_property("YOri", format!("{h:.3}"));
    }
    object.set_property("Country", seat.country.to_string());
    object.set_property("AILevel", seat.skill.clamp(0, 4).to_string());
    object.set_existing_property(
        "NumberInFormation",
        seat.number_in_formation.max(0).to_string(),
    );
    object.set_existing_property("Fuel", format!("{}", seat.fuel.clamp(0.0, 1.0)));
    object.set_existing_property("PayloadId", seat.payload_id.to_string());
    object.set_existing_property("ModMask", seat.mod_mask.clone());
    object.set_existing_property("Vulnerable", i32::from(seat.vulnerable).to_string());
    object.set_existing_property("Engageable", i32::from(seat.engageable).to_string());
    object.set_existing_property("LimitAmmo", i32::from(seat.limit_ammo).to_string());
    // Planes only. Writing these on a Vehicle makes the mission editor stop
    // parsing the rest of the group (one unit, no entity, no followers).
    set_ai_rtb(&mut object, seat.ai_rtb);
    object.set_existing_property(
        "StartType",
        PlaneStart::written_for_altitude(seat.start_type, seat.altitude).to_string(),
    );
    if spec.is_train() {
        set_train_carriages(&mut object, &seat.carriages);
    }
    let per = per_group.max(1);
    let flight = index / per;
    let in_flight = (seat.number_in_formation.max(0) as usize) % per;
    if spec.is_air() {
        let ac_id = script_type_id(&spec.script);
        apply_plane_marks(
            &mut object,
            seat.country,
            ac_id,
            flight,
            in_flight,
            seat.skill.clamp(0, 4),
        );
        object.set_existing_property(
            "NumberInFormation",
            seat.number_in_formation.max(0).to_string(),
        );
    } else if object.name().is_none()
        || object.name() == Some("")
        || object.name() == Some(spec.kind.object_type())
    {
        object.set_name(&format!("{} {}", spec.label(), index + 1));
    }

    entity.set_property("MisObjID", object_id.to_string());
    entity.set_property("XPos", format!("{x:.3}"));
    entity.set_property("YPos", format!("{:.3}", y + 0.2));
    entity.set_property("ZPos", format!("{z:.3}"));
    if let Some(h) = heading {
        entity.set_existing_property("YOri", format!("{h:.3}"));
    }
    entity.set_property("Enabled", "0");
    entity.set_name(&format!("{} entity", spec.kind.object_type()));
    entity
        .children
        .retain(|c| c.block_type != "OnEvents" && c.block_type != "OnReports");
    entity.set_targets(Vec::new());
    entity.set_objects(Vec::new());

    Ok(PlacedUnit {
        entity_id,
        object,
        entity,
    })
}

fn apply_plane_marks(
    plane: &mut Il2Entity,
    country: i32,
    type_id: &str,
    flight: usize,
    seat: usize,
    skill: i32,
) {
    let number = flight_number(flight, seat);
    let color = flight_color(flight);
    plane.set_name(&plane_display_name(flight, seat));
    plane.set_property("Callsign", callsign_for(country, type_id).to_string());
    plane.set_property("Callnum", "0");
    plane.set_property("AILevel", skill.to_string());
    plane.set_property("TCode", format!("\"{}\"", encode_tcode(number)));
    plane.set_property(
        "TCodeColor",
        format!("\"{}\"", encode_tcode_color(color, number)),
    );
    plane.set_property("NumberInFormation", seat.to_string());
}

fn script_type_id(script: &str) -> &str {
    script
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(script)
        .trim_end_matches(".txt")
        .trim_matches('"')
}

fn seats_have_planes(seats: &[TemplateSeat]) -> bool {
    seats.iter().any(|s| s.unit.is_air())
}

fn first_plane_altitude(seats: &[TemplateSeat]) -> f64 {
    seats
        .iter()
        .find(|s| s.unit.is_air())
        .map(|s| s.altitude as f64)
        .unwrap_or(0.0)
}

/// Path YPos shown in the UI: explicit template altitude, else the first plane
/// (aircraft) or 0 m (ground-only).
pub fn path_waypoint_display_m(seats: &[TemplateSeat], template_alt: f32) -> f32 {
    if template_alt > 0.0 {
        template_alt
    } else if seats_have_planes(seats) {
        first_plane_altitude(seats) as f32
    } else {
        template_alt
    }
}

fn path_waypoint_altitude(opts: &TemplateOptions) -> f64 {
    path_waypoint_display_m(&opts.seats, opts.waypoint_altitude) as f64
}

fn hop_waypoint_altitude(seats: &[TemplateSeat], wp_n: u32) -> Option<f32> {
    let n = wp_n.max(1);
    for seat in seats {
        if !seat.unit.is_air() {
            continue;
        }
        for order in &seat.orders {
            if order.kind == OrderKind::GotoWaypoint
                && order.waypoint.max(1) == n
                && order.altitude > 0.0
            {
                return Some(order.altitude);
            }
        }
    }
    None
}

/// Area for WP `wp_n` when its Goto hop sets one (heavy IP and bomb run).
fn hop_waypoint_area(seats: &[TemplateSeat], wp_n: u32) -> Option<f32> {
    let n = wp_n.max(1);
    seats
        .iter()
        .flat_map(|s| s.orders.iter())
        .find(|o| o.kind == OrderKind::GotoWaypoint && o.waypoint.max(1) == n)
        .and_then(|o| o.wp_area_m)
        .filter(|a| *a > 0.0)
}

/// Speed for WP `wp_n`: its Goto hop's own speed, else the template's.
fn hop_waypoint_speed(seats: &[TemplateSeat], wp_n: u32, fallback: f32) -> f32 {
    let n = wp_n.max(1);
    seats
        .iter()
        .flat_map(|s| s.orders.iter())
        .find(|o| o.kind == OrderKind::GotoWaypoint && o.waypoint.max(1) == n)
        .and_then(|o| o.wp_speed_kmh)
        .filter(|v| *v > 0.0)
        .unwrap_or(fallback)
}

fn hop_waypoint_priority(seats: &[TemplateSeat], wp_n: u32, fallback: i32) -> i32 {
    let n = wp_n.max(1);
    for seat in seats {
        for order in &seat.orders {
            if order.kind == OrderKind::GotoWaypoint && order.waypoint.max(1) == n {
                return order.priority.clamp(0, 2);
            }
        }
    }
    fallback.clamp(0, 2)
}

/// Priority for WP `wp_n`: first Goto WP hop, else `fallback`.
pub fn waypoint_display_priority(seats: &[TemplateSeat], wp_n: u32, fallback: i32) -> i32 {
    hop_waypoint_priority(seats, wp_n, fallback)
}

/// YPos for WP `wp_n`: hop override, else the template path altitude, else the
/// first plane’s spawn height (0 m when the group is ground-only).
pub fn waypoint_display_altitude(seats: &[TemplateSeat], wp_n: u32, template_alt: f32) -> f32 {
    if let Some(a) = hop_waypoint_altitude(seats, wp_n) {
        a
    } else {
        path_waypoint_display_m(seats, template_alt)
    }
}

fn wire_other_unit(
    cmd: &mut Il2Entity,
    placed: &[PlacedUnit],
    seats: &[TemplateSeat],
    from: usize,
    other_seat: Option<usize>,
) {
    let Some(target) = other_seat else {
        return;
    };
    if target == from || target >= placed.len() {
        return;
    }
    let other = if is_follower(seats, target) {
        flight_lead_of(seats, target)
    } else {
        target
    };
    if other == from {
        return;
    }
    cmd.set_targets(vec![placed[other].entity_id]);
}

/// A Formation order after the flight's attack (an Attack Area, Time on
/// Target or Force Complete earlier in its orders): the re-form for home.
fn is_return_formation(orders: &[OrderSpec], index: usize) -> bool {
    orders
        .get(index)
        .is_some_and(|o| o.kind == OrderKind::Formation)
        && orders[..index].iter().any(|o| {
            matches!(
                o.kind,
                OrderKind::AttackArea | OrderKind::TimeOnTarget | OrderKind::ForceComplete
            )
        })
}

fn build_order(
    order: &OrderSpec,
    block: &str,
    kind: UnitKind,
    script: &str,
    next_id: &mut i32,
    x: f64,
    z: f64,
) -> Il2Entity {
    let mut cmd = mcu(block, order.kind.label(), next_id, x, z);
    match order.kind {
        OrderKind::Attack => {
            cmd.set_property("AttackGroup", i32::from(order.attack_group).to_string());
            cmd.set_property("Priority", order.priority.to_string());
        }
        OrderKind::AttackArea => {
            cmd.set_property("AttackGround", i32::from(order.attack_ground).to_string());
            cmd.set_property("AttackAir", i32::from(order.attack_air).to_string());
            cmd.set_property(
                "AttackGTargets",
                i32::from(order.attack_g_targets).to_string(),
            );
            cmd.set_property("AttackArea", format!("{:.0}", order.attack_area));
            cmd.set_property("Time", format!("{:.0}", order.time_s));
            cmd.set_property("Priority", order.priority.to_string());
        }
        OrderKind::Behaviour => {
            cmd.set_property("Filter", order.behaviour_filter.to_string());
            cmd.set_property("Vulnerable", "1");
            cmd.set_property("Engageable", "1");
            cmd.set_property("LimitAmmo", "1");
            cmd.set_property("AILevel", "3");
            cmd.set_property("Country", "0");
            cmd.set_property("FloatParam", "0");
        }
        OrderKind::Cover => {
            cmd.set_property("CoverGroup", "0");
            cmd.set_property("Priority", order.priority.to_string());
        }
        OrderKind::Effect => {
            cmd.set_property("ActionType", i32::from(!order.effect_start).to_string());
        }
        OrderKind::Flare => {
            cmd.set_property("Color", order.flare_color.to_string());
        }
        OrderKind::ForceComplete => {
            cmd.set_property("Priority", order.priority.to_string());
            let drop = if order.emergency_drop { "1" } else { "0" };
            cmd.set_property("EmergencyOrdnanceDrop", drop);
        }
        OrderKind::Formation => {
            let formation_type = if kind == UnitKind::Plane {
                editor_air_formation(order.formation_type)
            } else {
                editor_ground_formation(order.formation_type)
            };
            cmd.set_property("FormationType", formation_type.to_string());
            let density = if kind == UnitKind::Plane {
                air_formation_density(script)
            } else {
                formation_density(formation_type, kind)
            };
            cmd.set_property("FormationDensity", density.to_string());
            cmd.set_property("FlightSize", "1");
            cmd.set_property("WaitForWingmen", "1");
        }
        OrderKind::GotoWaypoint
        | OrderKind::TimeOnTarget
        | OrderKind::Timer
        | OrderKind::MissionComplete
        | OrderKind::RtbOnZoneOut => {}
        OrderKind::Land => {
            cmd.set_property("Priority", order.priority.to_string());
        }
        OrderKind::TakeOff => {
            cmd.set_property("NoTaxiTakeoff", "0");
        }
        OrderKind::OnSpawned
        | OrderKind::OnTargetAttacked
        | OrderKind::OnAreaAttacked
        | OrderKind::OnTookOff
        | OrderKind::OnLanded => {}
    }
    cmd
}

fn checkzone(
    name: &str,
    radius: f64,
    closer: bool,
    coalitions: &str,
    next_id: &mut i32,
    x: f64,
    z: f64,
) -> Il2Entity {
    let mut e = mcu("MCU_CheckZone", name, next_id, x, z);
    e.set_property("Zone", format!("{:.0}", radius));
    e.set_property("Cylinder", "1");
    e.set_property("Closer", i32::from(closer).to_string());
    e.set_property("PlaneCoalitions", coalitions.to_string());
    e
}

fn timer(name: &str, time: f64, next_id: &mut i32, x: f64, z: f64) -> Il2Entity {
    let mut e = mcu("MCU_Timer", name, next_id, x, z);
    e.set_property("Time", format_time(time));
    e.set_property("Random", "100");
    e
}

fn go_home_once_name(lead: usize, waypoint: u32, taken: &[Il2Entity]) -> String {
    let plain = format!("{GO_HOME_ONCE_PREFIX}{}", lead + 1);
    if taken.iter().all(|c| c.name() != Some(plain.as_str())) {
        plain
    } else {
        format!("{GO_HOME_ONCE_PREFIX}{} WP {waypoint}", lead + 1)
    }
}

fn counter(name: &str, count: i32, drop: i32, next_id: &mut i32, x: f64, z: f64) -> Il2Entity {
    let mut e = mcu("MCU_Counter", name, next_id, x, z);
    e.set_property("Counter", count.to_string());
    e.set_property("Dropcount", drop.to_string());
    e
}

fn modifier_set_val(name: &str, next_id: &mut i32, x: f64, z: f64) -> Il2Entity {
    let mut e = mcu("MCU_ModifierSetVal", name, next_id, x, z);
    e.set_property("ParamIndex", "0");
    e.set_property("Data0", "0");
    e.set_property("Data1", "0");
    e.set_property("Data2", "0");
    e.set_property("Data3", "0");
    e
}

fn format_time(t: f64) -> String {
    if (t.fract()).abs() < 1e-6 {
        format!("{:.0}", t)
    } else {
        format!("{t:.2}")
    }
}

fn mcu(block: &str, name: &str, next_id: &mut i32, x: f64, z: f64) -> Il2Entity {
    let mut e = Il2Entity::new(block);
    let id = *next_id;
    *next_id += 1;
    e.index = Some(id);
    e.set_property("Index", id.to_string());
    e.set_name(name);
    e.set_property("Desc", "\"\"");
    e.set_targets(Vec::new());
    e.set_objects(Vec::new());
    e.set_property("XPos", format!("{x:.3}"));
    e.set_property("YPos", "0.000");
    e.set_property("ZPos", format!("{z:.3}"));
    e.set_property("XOri", "0");
    e.set_property("YOri", "0");
    e.set_property("ZOri", "0");
    e
}

fn named_group(name: &str, next_id: &mut i32) -> Il2Entity {
    let mut g = Il2Entity::new("Group");
    let id = *next_id;
    *next_id += 1;
    g.index = Some(id);
    g.set_property("Index", id.to_string());
    g.set_name(name);
    g.set_property("Desc", "\"\"");
    g
}

fn attach_event(entity: &mut Il2Entity, event_type: i32, tar_id: i32) {
    let mut ev = Il2Entity::new("OnEvent");
    ev.set_property("Type", event_type.to_string());
    ev.set_property("TarId", tar_id.to_string());
    let mut wrap = entity
        .children
        .iter()
        .find(|c| c.block_type == "OnEvents")
        .cloned()
        .unwrap_or_else(|| Il2Entity::new("OnEvents"));
    wrap.children.push(ev);
    entity.children.retain(|c| c.block_type != "OnEvents");
    entity.children.push(wrap);
}

fn attach_report(entity: &mut Il2Entity, report_type: i32, cmd_id: i32, tar_id: i32) {
    let mut r = Il2Entity::new("OnReport");
    r.set_property("Type", report_type.to_string());
    r.set_property("CmdId", cmd_id.to_string());
    r.set_property("TarId", tar_id.to_string());
    let mut wrap = entity
        .children
        .iter()
        .find(|c| c.block_type == "OnReports")
        .cloned()
        .unwrap_or_else(|| Il2Entity::new("OnReports"));
    wrap.children.push(r);
    entity.children.retain(|c| c.block_type != "OnReports");
    entity.children.push(wrap);
}

fn synthetic_plane_unit(ac: &AircraftType) -> CatalogUnit {
    let mut plane = Il2Entity::new("Plane");
    plane.index = Some(1);
    plane.set_property("Index", "1");
    plane.set_property("LinkTrId", "2");
    plane.set_name(ac.label);
    plane.set_property("XPos", "0.000");
    plane.set_property("YPos", "1000.000");
    plane.set_property("ZPos", "0.000");
    plane.set_property("XOri", "0");
    plane.set_property("YOri", "0");
    plane.set_property("ZOri", "0");
    plane.set_property("Script", format!("\"{}\"", ac.script));
    plane.set_property("Model", format!("\"{}\"", ac.model));
    plane.set_property("Country", "501");
    plane.set_property("Desc", "\"\"");
    plane.set_property("Skin", "\"\"");
    plane.set_property("BotSkin", "\"\"");
    plane.set_property("AILevel", "2");
    plane.set_property("CoopStart", "0");
    plane.set_property("NumberInFormation", "0");
    plane.set_property("Vulnerable", "1");
    plane.set_property("Engageable", "1");
    plane.set_property("LimitAmmo", "1");
    plane.set_property("StartType", "0");
    plane.set_property("Callsign", "0");
    plane.set_property("Callnum", "0");
    plane.set_property("DamageReport", "50");
    plane.set_property("DamageThreshold", "1");
    plane.set_property("PayloadId", "0");
    plane.set_property("ModMask", "1");
    plane.set_property("AiRTBDecision", "0");
    plane.set_property("DeleteAfterDeath", "1");
    plane.set_property("DeleteAfterLand", "1");
    plane.set_property("Spotter", "-1");
    plane.set_property("Fuel", "1");
    plane.set_property("TCode", "\"%20%20%20%20\"");
    plane.set_property("TCodeColor", "\"1111\"");
    plane.set_property("GunLoad", "[]");
    plane.set_property("GunBelt", "[]");
    plane.set_property("VictoryCount", "0");
    plane.set_property("Emblem", "0");

    let mut entity = synthetic_entity();
    entity.index = Some(2);
    entity.set_property("Index", "2");
    entity.set_property("MisObjID", "1");

    CatalogUnit {
        kind: UnitKind::Plane,
        name: ac.label.to_string(),
        script: ac.script.to_string(),
        display: ac.label.to_string(),
        object: plane,
        entity,
    }
}

fn synthetic_entity() -> Il2Entity {
    let mut e = Il2Entity::new("MCU_TR_Entity");
    e.index = Some(2);
    e.set_property("Index", "2");
    e.set_name("entity");
    e.set_property("Desc", "\"\"");
    e.set_targets(Vec::new());
    e.set_objects(Vec::new());
    e.set_property("XPos", "0.000");
    e.set_property("YPos", "0.200");
    e.set_property("ZPos", "0.000");
    e.set_property("XOri", "0");
    e.set_property("YOri", "0");
    e.set_property("ZOri", "0");
    e.set_property("Enabled", "0");
    e.set_property("MisObjID", "1");
    e
}

/// Result of reading a `.Group` back into Template Builder.
#[derive(Clone, Debug)]
pub struct TemplateLoad {
    pub options: TemplateOptions,
    /// True when the file already has Template Builder `Logic` / `Units` names.
    pub native_format: bool,
    /// Dropped MCUs, renamed zones, layout corrections, unmapped events, …
    pub warnings: Vec<String>,
}

/// Template Builder files keep `ENABLE / PULSE IN`, `Zone IN`, `MISSION END`,
/// and a `Units` subgroup. Other groups are rebuilt from units + orders.
pub fn looks_like_generated_template(root: &Il2Entity) -> bool {
    let has_units = root
        .children
        .iter()
        .any(|c| c.block_type == "Group" && c.name() == Some("Units"));
    has_units
        && root.find_by_name("ENABLE / PULSE IN").is_some()
        && root.find_by_name("Zone IN").is_some()
        && root.find_by_name("MISSION END").is_some()
}

/// Fill `TemplateOptions` from a loaded group so the builder can edit it.
///
/// Native files round-trip seats, orders, zones, and bring-up. Any other
/// layout is reconstructed from world objects and command MCUs; proximity
/// logic is rebuilt on the next Generate. `warnings` lists everything that
/// could not be kept or that was corrected.
pub fn load_template(root: &Il2Entity, catalog: &[CatalogUnit]) -> Result<TemplateLoad, String> {
    let native_format = looks_like_generated_template(root);
    let by_index = collect_by_index(root);
    let loaded = collect_loaded_units(root);
    if loaded.is_empty() {
        return Err("that group has no Plane / Vehicle / Train / Ship units to edit.".into());
    }

    let mut warnings = Vec::new();
    let mut consumed: HashSet<i32> = HashSet::new();
    if !native_format {
        warnings.push(
            "This group is not in Template Builder format. Units and orders were kept; Logic, checkzones, and formation layout will be rebuilt on Generate.".into(),
        );
    }

    let mut seats = Vec::new();
    let mut entity_to_seat: HashMap<i32, usize> = HashMap::new();
    for unit in &loaded {
        if let Some(id) = unit.object.index {
            consumed.insert(id);
        }
        if let Some(id) = unit.entity.index {
            consumed.insert(id);
            entity_to_seat.insert(id, seats.len());
        }
        seats.push(seat_from_loaded(unit, catalog));
    }
    apply_loaded_roles(&mut seats, &loaded, &entity_to_seat);

    let mut opts = TemplateOptions::default();
    opts.name = root
        .name()
        .filter(|n| !n.is_empty())
        .unwrap_or("Unit Template")
        .to_string();
    opts.seats = seats;

    read_bring_up(root, &mut opts, &mut consumed, &mut warnings);
    read_zones(root, &mut opts, native_format, &mut consumed, &mut warnings);

    let mut timer_to_order: HashMap<i32, (usize, usize)> = HashMap::new();
    if native_format {
        read_native_orders(
            root,
            &by_index,
            &entity_to_seat,
            &mut opts,
            &mut consumed,
            &mut timer_to_order,
            &mut warnings,
        );
    } else {
        read_foreign_orders(
            root,
            &by_index,
            &entity_to_seat,
            &mut opts,
            &mut consumed,
            &mut warnings,
        );
    }
    read_rtb_orders(root, &entity_to_seat, &mut opts, &mut consumed);
    read_events(
        &loaded,
        &by_index,
        &entity_to_seat,
        &timer_to_order,
        &mut opts,
        &mut consumed,
        &mut warnings,
    );
    for seat in 0..opts.seats.len() {
        if !opts.seats[seat].orders.is_empty() {
            with_flight_events(&mut opts.seats, seat, |orders, events| {
                normalize_order_chain(orders, events, 0)
            });
        }
    }

    read_waypoints_into_opts(root, &mut opts, &mut consumed);
    let reference = root
        .find_by_name("Zone IN")
        .filter(|z| z.block_type == "MCU_TR_Entity" || z.block_type.starts_with("MCU_"))
        .and_then(|z| z.pos_xz());
    // A file written with a repeated slot (two "Red 19"s) would not match
    // its own layout. Number such flights in list order again.
    if flights_repeat_a_slot(&opts.seats) {
        renumber_flights(&mut opts.seats);
        warnings.push(
            "Two aircraft in one flight had the same formation number. They are numbered in list order again; Generate writes each one its own name and tail code.".into(),
        );
    }
    infer_layout(&loaded, reference, &mut opts, &mut warnings);

    collect_dropped(root, &consumed, native_format, &mut warnings);

    Ok(TemplateLoad {
        options: opts,
        native_format,
        warnings,
    })
}

struct LoadedUnit {
    object: Il2Entity,
    entity: Il2Entity,
}

fn visit<'a>(e: &'a Il2Entity, f: &mut impl FnMut(&'a Il2Entity)) {
    f(e);
    for c in &e.children {
        visit(c, f);
    }
}

fn collect_by_index(root: &Il2Entity) -> HashMap<i32, &Il2Entity> {
    let mut map = HashMap::new();
    visit(root, &mut |e| {
        if let Some(id) = e.index {
            map.entry(id).or_insert(e);
        }
    });
    map
}

fn collect_loaded_units(root: &Il2Entity) -> Vec<LoadedUnit> {
    let mut objects = Vec::new();
    if let Some(units) = root
        .children
        .iter()
        .find(|c| c.block_type == "Group" && c.name() == Some("Units"))
    {
        collect_unit_objects(units, &mut objects);
    }
    if objects.is_empty() {
        collect_unit_objects(root, &mut objects);
    }
    objects
        .into_iter()
        .map(|object| {
            let entity = object
                .property("LinkTrId")
                .and_then(|s| s.parse::<i32>().ok())
                .and_then(|id| find_index(root, id))
                .cloned()
                .unwrap_or_else(synthetic_entity);
            LoadedUnit {
                object: object.clone(),
                entity,
            }
        })
        .collect()
}

fn collect_unit_objects<'a>(e: &'a Il2Entity, out: &mut Vec<&'a Il2Entity>) {
    if e.block_type == "Group"
        && e.name()
            .is_some_and(|n| n.eq_ignore_ascii_case("NodeGates"))
    {
        return;
    }
    if matches!(
        e.block_type.as_str(),
        "Plane" | "Vehicle" | "Train" | "Ship"
    ) {
        // Generated with the strike proximity. Not a seat.
        if e.name()
            .is_some_and(|n| n == "Fake Object" || n.starts_with("Fake Object "))
        {
            return;
        }
        out.push(e);
    }
    for c in &e.children {
        collect_unit_objects(c, out);
    }
}

fn kind_from_object(object: &Il2Entity) -> UnitKind {
    let script = object
        .property("Script")
        .map(|s| s.trim_matches('"'))
        .unwrap_or("");
    match object.block_type.as_str() {
        "Plane" => UnitKind::Plane,
        "Train" => UnitKind::Train,
        "Ship" => UnitKind::Ship,
        _ if weapon_range::is_infantry_script(script) => UnitKind::Infantry,
        _ if is_fixed_script(script) => UnitKind::Fixed,
        _ => UnitKind::Vehicle,
    }
}

fn catalog_unit_matching(
    catalog: &[CatalogUnit],
    object: &Il2Entity,
    entity: &Il2Entity,
) -> CatalogUnit {
    let script = object
        .property("Script")
        .map(|s| s.trim_matches('"').to_string())
        .unwrap_or_default();
    if let Some(unit) = catalog
        .iter()
        .find(|u| u.script.eq_ignore_ascii_case(&script))
    {
        return unit.clone();
    }
    let name = object.name().unwrap_or("").to_string();
    let display = display_name(&name, &script);
    CatalogUnit {
        kind: kind_from_object(object),
        name,
        script,
        display,
        object: object.clone(),
        entity: entity.clone(),
    }
}

fn seat_from_loaded(unit: &LoadedUnit, catalog: &[CatalogUnit]) -> TemplateSeat {
    let spec = catalog_unit_matching(catalog, &unit.object, &unit.entity);
    let mut seat = TemplateSeat::new(spec);
    let obj = &unit.object;
    seat.country = prop_i32(obj, "Country", seat.country);
    seat.skill = prop_i32(obj, "AILevel", seat.skill).clamp(0, 4);
    seat.number_in_formation = prop_i32(obj, "NumberInFormation", seat.number_in_formation);
    seat.fuel = prop_f32(obj, "Fuel", seat.fuel).clamp(0.0, 1.0);
    seat.payload_id = prop_i32(obj, "PayloadId", seat.payload_id);
    if obj.property("ModMask").is_some() {
        seat.mod_mask = prop_mod_mask(obj);
    }
    seat.vulnerable = prop_bool(obj, "Vulnerable", seat.vulnerable);
    seat.engageable = prop_bool(obj, "Engageable", seat.engageable);
    seat.limit_ammo = prop_bool(obj, "LimitAmmo", seat.limit_ammo);
    // Files carry `AiRTBDecision 1` without anyone having chosen it.
    seat.ai_rtb = ai_rtb_chosen(obj);
    if seat.unit.is_air() {
        seat.altitude = prop_f32(obj, "YPos", seat.altitude).max(0.0);
        seat.start_type = PlaneStart::stored_for_altitude(
            prop_i32(obj, "StartType", seat.start_type),
            seat.altitude,
        );
    } else {
        seat.altitude = 0.0;
    }
    if seat.unit.is_train() {
        seat.carriages = train_carriages(obj);
    }
    seat
}

fn apply_loaded_roles(
    seats: &mut [TemplateSeat],
    loaded: &[LoadedUnit],
    entity_to_seat: &HashMap<i32, usize>,
) {
    for (i, unit) in loaded.iter().enumerate() {
        let Some(&lead_eid) = unit.entity.targets.first() else {
            continue;
        };
        let Some(&lead) = entity_to_seat.get(&lead_eid) else {
            continue;
        };
        if lead == i {
            continue;
        }
        seats[i].role = FlightRole::Follows(lead);
    }
    for i in 0..seats.len() {
        if seats.iter().any(|s| s.role == FlightRole::Follows(i))
            && seats[i].role == FlightRole::Independent
        {
            seats[i].role = FlightRole::Lead;
        }
    }
}

fn read_bring_up(
    root: &Il2Entity,
    opts: &mut TemplateOptions,
    consumed: &mut HashSet<i32>,
    _warnings: &mut Vec<String>,
) {
    let mut spawn = None;
    let mut activate = None;
    let mut death = None;
    let mut cooldown = None;
    visit(
        root,
        &mut |e| match (e.block_type.as_str(), e.name().unwrap_or("")) {
            ("MCU_Spawner", _) => spawn = Some(e),
            ("MCU_Activate", name)
                if name.eq_ignore_ascii_case("Activate Units")
                    || name.eq_ignore_ascii_case("Activate Unit(s)") =>
            {
                activate = Some(e);
            }
            ("MCU_Counter", "DeathCount") => death = Some(e),
            ("MCU_Timer", "COOLDOWN") => cooldown = Some(e),
            _ => {}
        },
    );
    if let Some(s) = spawn {
        opts.bring_up = BringUp::Spawn;
        mark_consumed(s, consumed);
        if let Some(c) = find_named(root, "SpawnCount") {
            mark_consumed(c, consumed);
        }
    } else if let Some(a) = activate {
        opts.bring_up = BringUp::Activate;
        mark_consumed(a, consumed);
    }
    if opts.bring_up == BringUp::Spawn && death.is_some() {
        opts.allow_multiple_spawns = true;
        if let Some(d) = death {
            mark_consumed(d, consumed);
        }
        for name in [
            "DeathCount ReActivate",
            "DeathCount Deactivate",
            "Reset Counter",
            "Modifier Set Value",
        ] {
            if let Some(e) = find_named(root, name) {
                mark_consumed(e, consumed);
            }
        }
        if let Some(c) = cooldown {
            mark_consumed(c, consumed);
            let secs = prop_f32(c, "Time", 0.0);
            if secs > 0.0 {
                opts.spawn_cooldown_min = (secs / 60.0).max(1.0);
            }
        }
    }
}

fn find_named<'a>(root: &'a Il2Entity, name: &str) -> Option<&'a Il2Entity> {
    root.find_by_name(name)
}

fn mark_consumed(e: &Il2Entity, consumed: &mut HashSet<i32>) {
    if let Some(id) = e.index {
        consumed.insert(id);
    }
}

fn read_zones(
    root: &Il2Entity,
    opts: &mut TemplateOptions,
    native: bool,
    consumed: &mut HashSet<i32>,
    warnings: &mut Vec<String>,
) {
    let mission_end_id = root.find_by_name("MISSION END").and_then(|e| e.index);
    let zone_in = root
        .find_by_name("Zone IN")
        .or_else(|| find_checkzone_named(root, "Zone In"));
    let zone_out = root
        .find_by_name("Zone Out")
        .or_else(|| find_checkzone_named(root, "Zone Out"));
    if let Some(z) = zone_in {
        mark_consumed(z, consumed);
        if let Some(r) = z.property("Zone").and_then(|s| s.parse::<f32>().ok()) {
            opts.zone_in = r.max(200.0);
        }
        opts.zone_coalition = parse_zone_coalition(z.property("PlaneCoalitions").unwrap_or(""));
        if !native && z.name() != Some("Zone IN") {
            warnings.push(format!(
                "Checkzone \"{}\" was mapped to Zone In ({:.0} m).",
                z.name().unwrap_or("Zone In"),
                opts.zone_in
            ));
        }
    } else if let Some(mix) = zone_mix_for_seats(&opts.seats) {
        let (inn, out) = zone_defaults(mix);
        opts.zone_in = inn;
        opts.zone_out = out;
        warnings.push(format!(
            "No Zone In found — using {} defaults ({:.0} / {:.0} m).",
            match mix {
                ZoneMix::Air => "aircraft",
                ZoneMix::Ground => "ground",
                ZoneMix::Train => "train",
            },
            inn,
            out
        ));
    }
    if let Some(z) = zone_out {
        mark_consumed(z, consumed);
        if let Some(r) = z.property("Zone").and_then(|s| s.parse::<f32>().ok()) {
            opts.zone_out = r.max(opts.zone_in + 200.0);
        }
        if !native && z.name() != Some("Zone Out") {
            warnings.push(format!(
                "Checkzone \"{}\" was mapped to Zone Out ({:.0} m).",
                z.name().unwrap_or("Zone Out"),
                opts.zone_out
            ));
        }
        if let Some(end) = mission_end_id {
            opts.zone_out_enabled = z.targets.contains(&end);
        }
    }
    if opts.zone_out < opts.zone_in + 200.0 {
        let old = opts.zone_out;
        opts.zone_out = opts.zone_in + 200.0;
        if old > 0.0 {
            warnings.push(format!(
                "Zone Out ({old:.0} m) was raised to {:.0} m so it stays larger than Zone In.",
                opts.zone_out
            ));
        }
    }
    for name in [
        "ENABLE / PULSE IN",
        "PULSE OUT",
        "Translator Mission Begin",
        "AFTER BRING UP",
        "MISSION BEGIN",
        "SPAWN UNITS",
        "MISSION END",
        "MISSION END ORDERS",
        "DELAYED END ORDERS",
        "DELETE DELAY",
        "Trigger Delete",
        "Deactivate Units",
        "Force Complete - High",
        "Zone Out ReActivate",
        "Zone In ReActivate",
        "RTB DELAY",
        "COOLDOWN",
        ALL_DESTROYED,
    ] {
        if let Some(e) = root.find_by_name(name) {
            mark_consumed(e, consumed);
        }
    }
    visit(root, &mut |e| {
        if e.block_type == "MCU_Counter"
            && e.name().is_some_and(|n| n.starts_with(GO_HOME_ONCE_PREFIX))
        {
            mark_consumed(e, consumed);
        }
        let Some(name) = e.name() else {
            return;
        };
        if name == FAILSAFE_IP
            || name == FAILSAFE_WP2
            || name.starts_with("FAILSAFE IP ")
            || name.starts_with("FAILSAFE WP2 ")
            || name.starts_with(TOT_PROX)
            || name.starts_with(WP2_PROX)
            || name.starts_with("Deactivate FAILSAFE")
            || name.starts_with("Deactivate Time on Target")
            || name.starts_with("Deactivate WP 2 Prox")
            || name.starts_with("Scrub WP")
            || matches!(name, END_ONCE_OFF | END_ONCE_ON)
            // The map writes the shift again.
            || matches!(name, CAP_HEAD_HOME | "CAP Shift" | "Stop Patrol")
            || is_heavy_strike_logic(name)
        {
            mark_consumed(e, consumed);
        }
    });
    consume_named_block(root, "MCU_Deactivate", "Self Deactivate", consumed);
    consume_named_block(root, "MCU_Deactivate", "Deactivate Unit(s)", consumed);
}

fn consume_named_block(root: &Il2Entity, block: &str, name: &str, consumed: &mut HashSet<i32>) {
    visit(root, &mut |e| {
        if e.block_type == block && e.name().is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            if let Some(id) = e.index {
                consumed.insert(id);
            }
        }
    });
}

fn find_checkzone_named<'a>(root: &'a Il2Entity, name: &str) -> Option<&'a Il2Entity> {
    let mut found = None;
    visit(root, &mut |e| {
        if found.is_none()
            && e.block_type == "MCU_CheckZone"
            && e.name().is_some_and(|n| n.eq_ignore_ascii_case(name))
        {
            found = Some(e);
        }
    });
    found
}

fn parse_zone_coalition(raw: &str) -> ZoneCoalition {
    let has1 = raw.contains('1');
    let has2 = raw.contains('2');
    match (has1, has2) {
        (true, true) => ZoneCoalition::Both,
        (true, false) => ZoneCoalition::Eastern,
        _ => ZoneCoalition::Western,
    }
}

/// `(kind, seat, return_to)`. Goto names carry a waypoint, not a seat.
/// `return_to` is set for "Return to WP N". Other timers stay "{label} {seat+1}".
fn classify_order_timer(name: &str) -> Option<(OrderKind, Option<usize>, Option<u32>)> {
    if let Some(n) = name
        .strip_prefix("Return to WP ")
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|n| *n >= 1)
    {
        return Some((OrderKind::GotoWaypoint, None, Some(n)));
    }
    if name
        .strip_prefix("Goto WP ")
        .and_then(|s| s.trim().parse::<u32>().ok())
        .is_some_and(|n| n >= 1)
    {
        return Some((OrderKind::GotoWaypoint, None, None));
    }
    let (label, num) = name.rsplit_once(' ')?;
    let seat = num.parse::<usize>().ok()?.checked_sub(1)?;
    let kind = OrderKind::from_label(label)?;
    if kind == OrderKind::GotoWaypoint {
        return Some((OrderKind::GotoWaypoint, None, None));
    }
    Some((kind, Some(seat), None))
}

/// Seat for a Goto timer: its own Objects, or the waypoint Objects those point at.
fn goto_owner_seats(
    timer: &Il2Entity,
    by_index: &HashMap<i32, &Il2Entity>,
    entity_to_seat: &HashMap<i32, usize>,
    seats: &[TemplateSeat],
) -> Vec<usize> {
    let mut ids = timer.objects.clone();
    if ids.is_empty() {
        for &tid in &timer.targets {
            if let Some(e) = by_index.get(&tid) {
                if e.block_type == "MCU_Waypoint" {
                    ids.extend(e.objects.iter().copied());
                }
            }
        }
    }
    let mut out = Vec::new();
    for id in ids {
        let Some(&si) = entity_to_seat.get(&id) else {
            continue;
        };
        if si >= seats.len() {
            continue;
        }
        let owner = if receives_orders(seats, si) {
            si
        } else {
            flight_lead_of(seats, si)
        };
        if receives_orders(seats, owner) && !out.contains(&owner) {
            out.push(owner);
        }
    }
    out
}

fn parse_wp_number(name: &str) -> Option<u32> {
    name.strip_prefix("WP ")?.trim().parse().ok()
}

fn is_rtb_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("rtb east") || n.starts_with("rtb west") || n == "rtb delay"
}

fn read_native_orders(
    root: &Il2Entity,
    by_index: &HashMap<i32, &Il2Entity>,
    entity_to_seat: &HashMap<i32, usize>,
    opts: &mut TemplateOptions,
    consumed: &mut HashSet<i32>,
    timer_to_order: &mut HashMap<i32, (usize, usize)>,
    warnings: &mut Vec<String>,
) {
    struct Hit<'a> {
        kind: OrderKind,
        seat: Option<usize>,
        return_to: Option<u32>,
        timer: &'a Il2Entity,
    }
    let mut hits: Vec<Hit> = Vec::new();
    visit(root, &mut |e| {
        if e.block_type != "MCU_Timer" {
            return;
        }
        let Some(name) = e.name() else {
            return;
        };
        let Some((kind, seat, return_to)) = classify_order_timer(name) else {
            return;
        };
        if seat.is_some_and(|s| s >= opts.seats.len()) {
            return;
        }
        hits.push(Hit {
            kind,
            seat,
            return_to,
            timer: e,
        });
    });
    // "Return to WP 1" that actually targets WP 1 is the patrol loop, not an
    // order. A timer of that name which targets a later waypoint is the old
    // misnamed hop and stays an order.
    hits.retain(|hit| {
        let Some(back) = hit.return_to else {
            return true;
        };
        let closes_loop = hit.timer.targets.iter().any(|id| {
            by_index.get(id).is_some_and(|e| {
                e.block_type == "MCU_Waypoint" && e.name().and_then(parse_wp_number) == Some(back)
            })
        });
        if closes_loop {
            mark_consumed(hit.timer, consumed);
            false
        } else {
            true
        }
    });
    for hit in &mut hits {
        if hit.seat.is_some() {
            continue;
        }
        let owners = goto_owner_seats(hit.timer, by_index, entity_to_seat, &opts.seats);
        if owners.len() == 1 {
            hit.seat = Some(owners[0]);
        }
    }
    let order_ids: HashSet<i32> = hits.iter().filter_map(|h| h.timer.index).collect();
    loop {
        let known: Vec<(usize, Vec<i32>)> = hits
            .iter()
            .filter_map(|h| {
                let seat = h.seat?;
                let nexts = next_order_timer_ids(h.timer, by_index, &order_ids);
                Some((seat, nexts))
            })
            .collect();
        let mut changed = false;
        for (seat, nexts) in known {
            for next in nexts {
                if let Some(hit) = hits
                    .iter_mut()
                    .find(|h| h.timer.index == Some(next) && h.seat.is_none())
                {
                    hit.seat = Some(seat);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let leads: Vec<usize> = (0..opts.seats.len())
        .filter(|s| receives_orders(&opts.seats, *s))
        .collect();
    if leads.len() == 1 {
        for hit in &mut hits {
            if hit.seat.is_none() {
                hit.seat = Some(leads[0]);
            }
        }
    }
    for hit in &hits {
        if hit.seat.is_none() {
            warnings.push(format!(
                "Dropped {} (could not tell which unit it belongs to).",
                hit.timer.name().unwrap_or("order")
            ));
        }
    }
    let returns: HashMap<i32, u32> = hits
        .iter()
        .filter_map(|h| Some((h.timer.index?, h.return_to?)))
        .collect();
    let timers: Vec<(OrderKind, usize, &Il2Entity)> = hits
        .iter()
        .filter_map(|h| Some((h.kind, h.seat?, h.timer)))
        .collect();
    let mut ids: HashSet<i32> = HashSet::new();
    for (_, _, t) in &timers {
        if let Some(id) = t.index {
            ids.insert(id);
            consumed.insert(id);
        }
    }
    let n_seats = opts.seats.len();
    for seat in 0..n_seats {
        if !receives_orders(&opts.seats, seat) {
            continue;
        }
        let ordered = sort_native_timers(&timers, seat, &ids, by_index, root);
        for (kind, timer) in ordered {
            let mut spec = spec_from_native_timer(
                kind,
                timer,
                by_index,
                entity_to_seat,
                seat,
                opts.waypoint_spacing,
                consumed,
                warnings,
            );
            if let Some(back) = timer.index.and_then(|id| returns.get(&id).copied()) {
                spec.loop_to = Some(back);
            }
            if opts.seats[seat].unit.is_air() && spec.kind == OrderKind::Formation {
                spec.formation_type = editor_air_formation(spec.formation_type);
            }
            let oi = opts.seats[seat].orders.len();
            if let Some(id) = timer.index {
                timer_to_order.insert(id, (seat, oi));
            }
            opts.seats[seat].orders.push(spec);
        }
    }
    // Out of Bombs Stop TOT switches off the Time on Target it leaves early.
    visit(root, &mut |e| {
        let Some(name) = e.name().filter(|_| e.block_type == "MCU_Deactivate") else {
            return;
        };
        let guns = name.starts_with(OUT_OF_AMMO);
        if !(guns || name.starts_with(OUT_OF_BOMBS)) || !name.contains("Stop TOT") {
            return;
        }
        for &tid in &e.targets {
            let Some(&(seat, oi)) = timer_to_order.get(&tid) else {
                continue;
            };
            if opts.seats[seat]
                .orders
                .get(oi)
                .is_some_and(|o| o.kind == OrderKind::TimeOnTarget)
            {
                opts.seats[seat].orders[oi].bingo_exit = true;
                opts.seats[seat].orders[oi].bingo_guns = guns;
            }
        }
    });
    read_special_settings(by_index, timer_to_order, opts);
    // Bombs Away Once pulses a heavy strike's Time on Target.
    visit(root, &mut |e| {
        if e.block_type != "MCU_Counter"
            || !e.name().is_some_and(|n| n.starts_with(BOMBS_AWAY_ONCE))
        {
            return;
        }
        for &tid in &e.targets {
            let Some(&(seat, oi)) = timer_to_order.get(&tid) else {
                continue;
            };
            if opts.seats[seat]
                .orders
                .get(oi)
                .is_some_and(|o| o.kind == OrderKind::TimeOnTarget)
            {
                opts.seats[seat].orders[oi].bombs_start = true;
            }
        }
    });
    visit(root, &mut |e| {
        if e.block_type != "MCU_Proximity" {
            return;
        }
        for &tid in &e.targets {
            let Some(&(seat, oi)) = timer_to_order.get(&tid) else {
                continue;
            };
            if opts.seats[seat]
                .orders
                .get(oi)
                .is_some_and(|o| o.kind == OrderKind::TimeOnTarget)
            {
                opts.seats[seat].orders[oi].proximity_start = true;
            }
        }
    });
    // FAILSAFE IP pulses the Goto home. A flight that has one while a
    // waypoint starts its Time on Target asked for bounded legs.
    visit(root, &mut |e| {
        if e.block_type != "MCU_Timer" || !e.name().is_some_and(|n| n.starts_with(FAILSAFE_IP)) {
            return;
        }
        for tid in &e.targets {
            let Some(&(seat, _)) = timer_to_order.get(tid) else {
                continue;
            };
            for order in &mut opts.seats[seat].orders {
                if order.kind == OrderKind::TimeOnTarget
                    && TotStart::of(order) == TotStart::Waypoint
                {
                    order.leg_failsafes = true;
                }
            }
        }
    });
}

/// Bombs Away radius and failsafe, and how many aircraft a leave-early
/// counter waits for, read back onto their Time on Target.
fn read_special_settings(
    by_index: &HashMap<i32, &Il2Entity>,
    timer_to_order: &HashMap<i32, (usize, usize)>,
    opts: &mut TemplateOptions,
) {
    let named = |name: &str| by_index.values().find(|e| e.name() == Some(name)).copied();
    for e in by_index.values() {
        let Some(name) = e.name() else {
            continue;
        };
        // Bombs Away Once{suffix} → Time on Target; Bombs Away{suffix} and
        // FAILSAFE TARGET{suffix} carry the settings.
        if e.block_type == "MCU_Counter"
            && let Some(suffix) = name.strip_prefix(BOMBS_AWAY_ONCE)
        {
            for tid in &e.targets {
                let Some(&(seat, oi)) = timer_to_order.get(tid) else {
                    continue;
                };
                let attack_s = opts.seats[seat]
                    .orders
                    .iter()
                    .find(|o| o.kind == OrderKind::AttackArea)
                    .map(|o| o.time_s)
                    .unwrap_or(HEAVY_ATTACK_S);
                let Some(tot) = opts.seats[seat].orders.get_mut(oi) else {
                    continue;
                };
                if let Some(ct) = named(&format!("{BOMBS_AWAY}{suffix}")) {
                    tot.bombs_radius_m = prop_f32(ct, "Radius", tot.bombs_radius_m);
                }
                if let Some(f) = named(&format!("{FAILSAFE_TARGET}{suffix}")) {
                    let t = prop_f32(f, "Time", attack_s + tot.bombs_failsafe_s);
                    tot.bombs_failsafe_s = (t - attack_s.max(1.0)).max(0.0);
                }
            }
        }
        // Out of Bombs / Out of Ammo{suffix} → Stop TOT → Time on Target.
        if e.block_type == "MCU_Deactivate" && name.contains("Stop TOT") {
            let label = if name.starts_with(OUT_OF_AMMO) {
                OUT_OF_AMMO
            } else if name.starts_with(OUT_OF_BOMBS) {
                OUT_OF_BOMBS
            } else {
                continue;
            };
            let suffix = name
                .strip_prefix(label)
                .and_then(|r| r.strip_prefix(" Stop TOT"))
                .unwrap_or("");
            let Some(count) = named(&format!("{label}{suffix}")) else {
                continue;
            };
            let need = prop_i32(count, "Counter", 0).max(0) as u32;
            let size = (1..=64)
                .take_while(|k| named(&format!("{label} {k}{suffix}")).is_some())
                .count() as u32;
            for tid in &e.targets {
                if let Some(&(seat, oi)) = timer_to_order.get(tid)
                    && let Some(tot) = opts.seats[seat].orders.get_mut(oi)
                {
                    tot.bingo_count = if need >= size { 0 } else { need };
                }
            }
        }
    }
}

/// Bombs Away and abort MCUs. Generate writes them again from the Time on
/// Target and the lead's abort setting, so load consumes them.
fn is_heavy_strike_logic(name: &str) -> bool {
    name == FLIGHTS_HOME
        || name.starts_with(FLIGHT_DONE)
        || name.starts_with(FLIGHT_LOST)
        || name.starts_with(FLIGHT_FORCE)
        || name.starts_with(FLIGHT_CLEANUP)
        || name.starts_with(FLIGHT_DEACTIVATE)
        || name.starts_with(BOMBS_AWAY)
        || name.starts_with("Arm Bombs Away")
        || name.starts_with("Deactivate Bombs Away")
        || name.starts_with(FAILSAFE_TARGET)
        || name.starts_with("Deactivate FAILSAFE TARGET")
        || name == ABORT
        || name.starts_with("ABORT ")
        || name.starts_with("Abort ")
        || name.starts_with("Deactivate ABORT")
        || name.starts_with(ABORT_DROP)
        || name.starts_with(ABORT_SCRUB)
        || name.starts_with("Activate Abort")
        || name.starts_with("Deactivate Abort")
        || name.starts_with(OUT_OF_BOMBS)
        || name.starts_with("Deactivate Out of Bombs")
        || name.starts_with(OUT_OF_AMMO)
        || name.starts_with("Deactivate Out of Ammo")
        || name.starts_with("Engage ")
        || name == ENGAGE
        || name.starts_with("ENGAGE ")
        || name.starts_with("Deactivate Engage")
}

fn sort_native_timers<'a>(
    timers: &[(OrderKind, usize, &'a Il2Entity)],
    seat: usize,
    order_ids: &HashSet<i32>,
    by_index: &HashMap<i32, &Il2Entity>,
    root: &Il2Entity,
) -> Vec<(OrderKind, &'a Il2Entity)> {
    let mine: Vec<(OrderKind, &Il2Entity)> = timers
        .iter()
        .filter(|(_, s, _)| *s == seat)
        .map(|(k, _, t)| (*k, *t))
        .collect();
    if mine.is_empty() {
        return Vec::new();
    }
    let mine_ids: HashSet<i32> = mine.iter().filter_map(|(_, t)| t.index).collect();
    let mut incoming: HashMap<i32, usize> = HashMap::new();
    for id in &mine_ids {
        incoming.insert(*id, 0);
    }
    for (_, t) in &mine {
        for next in next_order_timer_ids(t, by_index, order_ids) {
            if mine_ids.contains(&next) {
                *incoming.entry(next).or_insert(0) += 1;
            }
        }
    }
    // Events that Then an order timer are the real predecessor. Without this,
    // Mission Complete looks like a chain start (nothing in the timer graph
    // points at it) and load puts it before AttackArea / Cover.
    visit(root, &mut |e| {
        if e.block_type != "OnEvent" {
            return;
        }
        let tar = prop_i32(e, "TarId", -1);
        let tar = go_home_once_timer(by_index, tar).unwrap_or(tar);
        if mine_ids.contains(&tar) {
            *incoming.entry(tar).or_insert(0) += 1;
        }
    });
    // A report timer is not targeted by the previous order timer. OnReport
    // names the command it waits on. Without that edge, OnAreaAttacked looks
    // like a second chain start and its home Goto is ordered before AttackArea.
    let mut report_next: HashMap<i32, Vec<i32>> = HashMap::new();
    visit(root, &mut |e| {
        if e.block_type != "OnReport" {
            return;
        }
        let tar = prop_i32(e, "TarId", -1);
        let cmd = prop_i32(e, "CmdId", -1);
        if !mine_ids.contains(&tar) {
            return;
        }
        let Some(pred) = mine
            .iter()
            .find_map(|(_, t)| t.index.filter(|_| t.targets.contains(&cmd)))
        else {
            return;
        };
        let nexts = report_next.entry(pred).or_default();
        if !nexts.contains(&tar) {
            nexts.push(tar);
            *incoming.entry(tar).or_insert(0) += 1;
        }
    });
    // A proximity starts Time on Target when the flight is over the target.
    // That timer has no order-timer predecessor, so without this edge load
    // treats it as a second chain and puts it before the attack.
    let mut attack_then_tot: HashMap<i32, Vec<i32>> = HashMap::new();
    let attack_ids: Vec<i32> = mine
        .iter()
        .filter_map(|(kind, timer)| {
            if matches!(kind, OrderKind::Attack | OrderKind::AttackArea) {
                timer.index
            } else {
                None
            }
        })
        .collect();
    if attack_ids.len() == 1 {
        let attack_id = attack_ids[0];
        visit(root, &mut |e| {
            // Bombs Away Once starts a heavy strike's Time on Target the
            // same way the proximity starts a strike's.
            let starts_tot = e.block_type == "MCU_Proximity"
                || (e.block_type == "MCU_Counter"
                    && e.name().is_some_and(|n| n.starts_with(BOMBS_AWAY_ONCE)));
            if !starts_tot {
                return;
            }
            for &tid in &e.targets {
                if !mine_ids.contains(&tid) {
                    continue;
                }
                let is_tot = mine.iter().any(|(kind, timer)| {
                    timer.index == Some(tid) && *kind == OrderKind::TimeOnTarget
                });
                if !is_tot {
                    continue;
                }
                let nexts = attack_then_tot.entry(attack_id).or_default();
                if !nexts.contains(&tid) {
                    nexts.push(tid);
                    *incoming.entry(tid).or_insert(0) += 1;
                }
            }
        });
    }
    let mut frontier: Vec<i32> = Vec::new();
    if let Some(after) = root.find_by_name("AFTER BRING UP") {
        for &id in &after.targets {
            if mine_ids.contains(&id) && !frontier.contains(&id) {
                frontier.push(id);
            }
        }
    }
    for (_, t) in &mine {
        let Some(id) = t.index else {
            continue;
        };
        if incoming.get(&id).copied().unwrap_or(0) == 0 && !frontier.contains(&id) {
            frontier.push(id);
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    while !frontier.is_empty() {
        let id = frontier.remove(0);
        if !seen.insert(id) {
            continue;
        }
        let Some((kind, timer)) = mine.iter().find(|(_, t)| t.index == Some(id)) else {
            continue;
        };
        out.push((*kind, *timer));
        let mut nexts = next_order_timer_ids(timer, by_index, order_ids);
        let reports = report_next.get(&id).cloned().unwrap_or_default();
        for &n in &reports {
            if !nexts.contains(&n) {
                nexts.push(n);
            }
        }
        let stacked = attack_then_tot.get(&id).cloned().unwrap_or_default();
        for &n in &stacked {
            if !nexts.contains(&n) {
                nexts.push(n);
            }
        }
        // A report waits on this command. Emit it before a sibling Time on
        // Target that the waypoint already queued, so load keeps AttackArea,
        // OnAreaAttacked, Time on Target.
        for next in nexts {
            if mine_ids.contains(&next) && !seen.contains(&next) && !frontier.contains(&next) {
                if reports.contains(&next) {
                    frontier.insert(0, next);
                } else {
                    frontier.push(next);
                }
            }
        }
    }
    for (kind, t) in mine {
        if t.index.is_some_and(|id| !seen.contains(&id)) {
            out.push((kind, t));
        }
    }
    out
}

fn next_order_timer_ids(
    timer: &Il2Entity,
    by_index: &HashMap<i32, &Il2Entity>,
    order_ids: &HashSet<i32>,
) -> Vec<i32> {
    let mut out = Vec::new();
    for &tid in &timer.targets {
        if order_ids.contains(&tid) {
            out.push(tid);
            continue;
        }
        if let Some(e) = by_index.get(&tid) {
            if e.block_type == "MCU_Waypoint" {
                for &wid in &e.targets {
                    if order_ids.contains(&wid) {
                        out.push(wid);
                    }
                }
            }
        }
    }
    out
}

fn spec_from_native_timer(
    kind: OrderKind,
    timer: &Il2Entity,
    by_index: &HashMap<i32, &Il2Entity>,
    entity_to_seat: &HashMap<i32, usize>,
    owner: usize,
    spacing_m: f32,
    consumed: &mut HashSet<i32>,
    warnings: &mut Vec<String>,
) -> OrderSpec {
    let mut spec = OrderSpec::default();
    spec.kind = kind;
    spec.delay_s = prop_f32(timer, "Time", BAKED_ORDER_DELAY as f32);
    if kind == OrderKind::TimeOnTarget || kind == OrderKind::Timer {
        spec.time_s = spec.delay_s;
    }
    for &tid in &timer.targets {
        let Some(e) = by_index.get(&tid) else {
            continue;
        };
        if e.block_type.starts_with("MCU_CMD_") {
            mark_consumed(e, consumed);
            fill_spec_from_cmd(&mut spec, e, entity_to_seat, owner, warnings);
        } else if e.block_type == "MCU_Waypoint" {
            mark_consumed(e, consumed);
            if let Some(n) = e.name().and_then(parse_wp_number) {
                spec.waypoint = n;
                spec.priority = prop_i32(e, "Priority", spec.priority);
                // A hop Area other than the plane / ground default (heavy IP
                // and bomb run) stays on the hop.
                let area = prop_f32(e, "Area", 0.0);
                let plane_area: f32 = PLANE_WAYPOINT_AREA_M.parse().unwrap_or(300.0);
                let ground_area: f32 = GROUND_WAYPOINT_AREA_M.parse().unwrap_or(100.0);
                if area > 0.0 && (area - plane_area).abs() > 0.5 && (area - ground_area).abs() > 0.5
                {
                    spec.wp_area_m = Some(area);
                }
                let y = prop_f32(e, "YPos", 0.0);
                if y > 0.0 {
                    spec.altitude = y;
                }
                let x = prop_f32(e, "XPos", ORIGIN_X as f32);
                let z = prop_f32(e, "ZPos", ORIGIN_Z as f32);
                let line_x = ORIGIN_X as f32 + n as f32 * spacing_m;
                if (x - line_x).abs() > 1.0 || (z - ORIGIN_Z as f32).abs() > 1.0 {
                    spec.wp_north_m = Some(x - ORIGIN_X as f32);
                    spec.wp_east_m = Some(z - ORIGIN_Z as f32);
                }
                for &tid in &e.targets {
                    let Some(other) = by_index.get(&tid) else {
                        continue;
                    };
                    if other.block_type == "MCU_Waypoint" {
                        if let Some(back) = other.name().and_then(parse_wp_number) {
                            spec.loop_to = Some(back);
                        }
                    } else if other.block_type == "MCU_Timer" {
                        if let Some(back) = other
                            .name()
                            .and_then(|n| n.strip_prefix("Return to WP "))
                            .and_then(|s| s.trim().parse().ok())
                        {
                            spec.loop_to = Some(back);
                            mark_consumed(other, consumed);
                        }
                    }
                }
            }
        }
    }
    spec
}

fn fill_spec_from_cmd(
    spec: &mut OrderSpec,
    cmd: &Il2Entity,
    entity_to_seat: &HashMap<i32, usize>,
    owner: usize,
    warnings: &mut Vec<String>,
) {
    if spec.kind == OrderKind::AttackArea || cmd.block_type == "MCU_CMD_AttackArea" {
        if spec.kind == OrderKind::AttackArea {
            spec.attack_ground = prop_bool(cmd, "AttackGround", spec.attack_ground);
            spec.attack_air = prop_bool(cmd, "AttackAir", spec.attack_air);
            spec.attack_g_targets = prop_bool(cmd, "AttackGTargets", spec.attack_g_targets);
            spec.attack_area = prop_f32(cmd, "AttackArea", spec.attack_area);
            spec.time_s = prop_f32(cmd, "Time", spec.time_s);
        }
    }
    spec.priority = prop_i32(cmd, "Priority", spec.priority);
    spec.formation_type = prop_i32(cmd, "FormationType", spec.formation_type);
    spec.behaviour_filter = prop_i32(cmd, "Filter", spec.behaviour_filter);
    spec.flare_color = prop_i32(cmd, "Color", spec.flare_color);
    if cmd.block_type == "MCU_CMD_Effect" {
        spec.effect_start = !prop_bool(cmd, "ActionType", false);
    }
    if cmd.block_type == "MCU_CMD_ForceComplete" {
        spec.emergency_drop = prop_bool(cmd, "EmergencyOrdnanceDrop", false);
    }
    spec.attack_group = prop_bool(cmd, "AttackGroup", spec.attack_group);
    spec.shared_with = cmd
        .objects
        .iter()
        .filter_map(|id| entity_to_seat.get(id).copied())
        .filter(|&si| si != owner)
        .collect();
    if spec.kind == OrderKind::Cover {
        spec.cover_lead = cmd
            .targets
            .first()
            .and_then(|id| entity_to_seat.get(id).copied())
            .filter(|&si| si != owner);
        if spec.cover_lead.is_none() && !cmd.targets.is_empty() {
            warnings.push(format!(
                "Cover order on seat {} had a target that is not a unit in this group.",
                owner + 1
            ));
        }
    }
    if spec.kind == OrderKind::Attack {
        spec.attack_seat = cmd
            .targets
            .first()
            .and_then(|id| entity_to_seat.get(id).copied())
            .filter(|&si| si != owner);
    }
}

fn read_foreign_orders(
    root: &Il2Entity,
    by_index: &HashMap<i32, &Il2Entity>,
    entity_to_seat: &HashMap<i32, usize>,
    opts: &mut TemplateOptions,
    consumed: &mut HashSet<i32>,
    warnings: &mut Vec<String>,
) {
    let mut cmds = Vec::new();
    visit(root, &mut |e| {
        if !e.block_type.starts_with("MCU_CMD_") {
            return;
        }
        if e.name() == Some("Force Complete - High") {
            return;
        }
        let Some(kind) = OrderKind::from_block_type(&e.block_type) else {
            return;
        };
        if kind == OrderKind::ForceComplete {
            warnings.push(format!(
                "Force Complete \"{}\" was treated as MISSION END cleanup, not a unit order.",
                e.name().unwrap_or("Force Complete")
            ));
            mark_consumed(e, consumed);
            return;
        }
        cmds.push(e);
    });
    let mut used_cmd = HashSet::new();
    for cmd in cmds {
        let Some(id) = cmd.index else {
            continue;
        };
        if !used_cmd.insert(id) {
            continue;
        }
        let Some(kind) = OrderKind::from_block_type(&cmd.block_type) else {
            continue;
        };
        let owner = cmd
            .objects
            .iter()
            .find_map(|oid| entity_to_seat.get(oid).copied())
            .or_else(|| {
                opts.seats
                    .iter()
                    .enumerate()
                    .find(|(i, _)| receives_orders(&opts.seats, *i))
                    .map(|(i, _)| i)
            });
        let Some(owner) = owner else {
            warnings.push(format!(
                "Dropped {} \"{}\" (not linked to a unit).",
                kind.label(),
                cmd.name().unwrap_or("command")
            ));
            continue;
        };
        if !receives_orders(&opts.seats, owner) {
            continue;
        }
        mark_consumed(cmd, consumed);
        let mut spec = OrderSpec::for_kind(opts.seats[owner].unit.kind);
        spec.kind = kind;
        fill_spec_from_cmd(&mut spec, cmd, entity_to_seat, owner, warnings);
        if let Some(timer) = unique_predecessor_timer(root, id, by_index) {
            let wait = prop_f32(timer, "Time", 0.0);
            if wait >= 1.0 {
                spec.delay_s = wait;
                warnings.push(format!(
                    "Timer \"{}\" ({wait:.0} s) became the delay before {} on seat {}.",
                    timer.name().unwrap_or("timer"),
                    kind.label(),
                    owner + 1
                ));
            }
            mark_consumed(timer, consumed);
        }
        if cmd.name().is_some_and(|n| n != kind.label()) {
            warnings.push(format!(
                "{} \"{}\" was imported as a {} order on seat {}.",
                cmd.block_type,
                cmd.name().unwrap_or("command"),
                kind.label(),
                owner + 1
            ));
        }
        if opts.seats[owner].unit.is_air() && spec.kind == OrderKind::Formation {
            spec.formation_type = editor_air_formation(spec.formation_type);
        }
        opts.seats[owner].orders.push(spec);
    }

    let mut path_wps: Vec<&Il2Entity> = Vec::new();
    visit(root, &mut |e| {
        if e.block_type == "MCU_Waypoint" {
            if e.name().is_some_and(is_rtb_name) {
                return;
            }
            path_wps.push(e);
        }
    });
    path_wps.sort_by_key(|w| w.name().and_then(parse_wp_number).unwrap_or(u32::MAX));
    if path_wps
        .iter()
        .all(|w| parse_wp_number(w.name().unwrap_or("")).is_none())
    {
        path_wps.sort_by(|a, b| {
            let ax = a.pos_xz().map(|p| p.0).unwrap_or(0.0);
            let bx = b.pos_xz().map(|p| p.0).unwrap_or(0.0);
            ax.partial_cmp(&bx).unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    for (i, wp) in path_wps.iter().enumerate() {
        mark_consumed(wp, consumed);
        let n = parse_wp_number(wp.name().unwrap_or("")).unwrap_or((i as u32) + 1);
        let owners: Vec<usize> = wp
            .objects
            .iter()
            .filter_map(|id| entity_to_seat.get(id).copied())
            .filter(|&si| receives_orders(&opts.seats, si))
            .collect();
        let targets = if owners.is_empty() {
            order_seat_indexes(&opts.seats)
        } else {
            owners
        };
        for owner in targets {
            if opts.seats[owner]
                .orders
                .iter()
                .any(|o| o.kind == OrderKind::GotoWaypoint && o.waypoint == n)
            {
                continue;
            }
            let mut spec = OrderSpec::default();
            spec.kind = OrderKind::GotoWaypoint;
            spec.waypoint = n;
            spec.priority = prop_i32(wp, "Priority", 1);
            let y = prop_f32(wp, "YPos", 0.0);
            if y > 0.0 {
                spec.altitude = y;
            }
            let idx = opts.seats[owner]
                .orders
                .iter()
                .take_while(|o| o.kind == OrderKind::GotoWaypoint)
                .count();
            opts.seats[owner].orders.insert(idx, spec);
            warnings.push(format!(
                "Waypoint \"{}\" became Goto WP {n} on seat {}.",
                wp.name().unwrap_or("waypoint"),
                owner + 1
            ));
        }
    }

    read_foreign_reports(root, entity_to_seat, opts, warnings);
}

fn unique_predecessor_timer<'a>(
    root: &'a Il2Entity,
    cmd_id: i32,
    _by_index: &HashMap<i32, &Il2Entity>,
) -> Option<&'a Il2Entity> {
    let mut found = None;
    let mut count = 0;
    visit(root, &mut |e| {
        if e.block_type == "MCU_Timer" && e.targets.contains(&cmd_id) {
            count += 1;
            found = Some(e);
        }
    });
    if count == 1 { found } else { None }
}

fn read_foreign_reports(
    root: &Il2Entity,
    entity_to_seat: &HashMap<i32, usize>,
    opts: &mut TemplateOptions,
    warnings: &mut Vec<String>,
) {
    visit(root, &mut |e| {
        if e.block_type != "MCU_TR_Entity" {
            return;
        }
        let Some(&seat) = e.index.and_then(|id| entity_to_seat.get(&id)) else {
            return;
        };
        if !receives_orders(&opts.seats, seat) {
            return;
        }
        for wrap in &e.children {
            if wrap.block_type != "OnReports" {
                continue;
            }
            for r in &wrap.children {
                if r.block_type != "OnReport" {
                    continue;
                }
                let typ = prop_i32(r, "Type", -1);
                let kind = match typ {
                    0 => OrderKind::OnSpawned,
                    1 => OrderKind::OnTargetAttacked,
                    2 => OrderKind::OnAreaAttacked,
                    3 => OrderKind::OnTookOff,
                    4 => OrderKind::OnLanded,
                    _ => {
                        warnings.push(format!("Dropped OnReport Type {typ} on seat {}.", seat + 1));
                        continue;
                    }
                };
                if opts.seats[seat].orders.iter().any(|o| o.kind == kind) {
                    continue;
                }
                opts.seats[seat].orders.push(OrderSpec {
                    kind,
                    ..OrderSpec::default()
                });
            }
        }
    });
}

fn read_rtb_orders(
    root: &Il2Entity,
    entity_to_seat: &HashMap<i32, usize>,
    opts: &mut TemplateOptions,
    consumed: &mut HashSet<i32>,
) {
    let mut rtb = Vec::new();
    visit(root, &mut |e| {
        if e.block_type == "MCU_Waypoint" && e.name().is_some_and(is_rtb_name) {
            rtb.push(e);
        }
    });
    if rtb.is_empty() && root.find_by_name("RTB DELAY").is_none() {
        return;
    }
    let mut owners: HashSet<usize> = HashSet::new();
    for wp in &rtb {
        mark_consumed(wp, consumed);
        for id in &wp.objects {
            if let Some(&si) = entity_to_seat.get(id) {
                let owner = if receives_orders(&opts.seats, si) {
                    si
                } else {
                    flight_lead_of(&opts.seats, si)
                };
                owners.insert(owner);
            }
        }
    }
    if owners.is_empty() {
        owners.extend(order_seat_indexes(&opts.seats));
    }
    for owner in owners {
        if opts.seats[owner]
            .orders
            .iter()
            .any(|o| o.kind == OrderKind::RtbOnZoneOut)
        {
            continue;
        }
        opts.seats[owner].orders.push(OrderSpec {
            kind: OrderKind::RtbOnZoneOut,
            ..OrderSpec::default()
        });
    }
}

/// `Go Home Once` sits between abort events and the Goto timer. Load treats
/// an event aimed at that counter as aimed at the timer it pulses. A CAP with a
/// shift ([`ensure_cap_shift`]) goes home through `CAP Head Home` instead: that
/// stands for the Goto timer of the same waypoint.
fn go_home_once_timer(by_index: &HashMap<i32, &Il2Entity>, tar: i32) -> Option<i32> {
    let node = by_index.get(&tar)?;
    let name = node.name()?;
    if node.block_type != "MCU_Counter" || !name.starts_with(GO_HOME_ONCE_PREFIX) {
        return None;
    }
    let head_home = node
        .targets
        .iter()
        .filter_map(|id| by_index.get(id))
        .find(|e| e.name() == Some(CAP_HEAD_HOME));
    if let Some(home) = head_home.and_then(|e| e.targets.first()) {
        let goto = by_index.values().find(|e| {
            e.block_type == "MCU_Timer"
                && e.name().is_some_and(|n| n.starts_with("Goto WP"))
                && e.targets.contains(home)
        });
        if let Some(goto) = goto {
            return goto.index;
        }
    }
    node.targets.first().copied()
}

fn read_events(
    loaded: &[LoadedUnit],
    by_index: &HashMap<i32, &Il2Entity>,
    entity_to_seat: &HashMap<i32, usize>,
    timer_to_order: &HashMap<i32, (usize, usize)>,
    opts: &mut TemplateOptions,
    consumed: &mut HashSet<i32>,
    warnings: &mut Vec<String>,
) {
    let death_id = by_index
        .values()
        .find(|e| e.name() == Some("DeathCount"))
        .and_then(|e| e.index);
    let wipe_id = by_index
        .values()
        .find(|e| e.name() == Some(ALL_DESTROYED))
        .and_then(|e| e.index);
    let force_id = by_index
        .values()
        .find(|e| e.name() == Some("Force Complete - High"))
        .and_then(|e| e.index);
    for unit in loaded {
        let Some(&si) = unit.entity.index.and_then(|id| entity_to_seat.get(&id)) else {
            continue;
        };
        let unit_name = unit.object.name().unwrap_or("unit");
        for wrap in &unit.entity.children {
            if wrap.block_type != "OnEvents" {
                continue;
            }
            for ev in &wrap.children {
                if ev.block_type != "OnEvent" {
                    continue;
                }
                let typ = prop_i32(ev, "Type", -1);
                let tar = prop_i32(ev, "TarId", -1);
                if death_id == Some(tar) {
                    continue;
                }
                // Bombs Away (BingoBombs) and abort counting are rebuilt by
                // generate from the strike, not kept as hooks.
                if by_index
                    .get(&tar)
                    .and_then(|t| t.name())
                    .is_some_and(is_heavy_strike_logic)
                {
                    continue;
                }
                let order_tar = go_home_once_timer(by_index, tar).unwrap_or(tar);
                let Some(kind) = EntityEvent::from_type_id(typ) else {
                    warnings.push(format!(
                        "Dropped OnEvent Type {typ} on {unit_name} (unknown event)."
                    ));
                    continue;
                };
                let then = if wipe_id == Some(tar) {
                    EventThen::AllDestroyed
                } else if force_id == Some(tar) {
                    EventThen::ForceComplete
                } else if let Some(&(chain_si, oi)) = timer_to_order.get(&order_tar) {
                    let _ = chain_si;
                    EventThen::Order(oi)
                } else if let Some(target) = by_index.get(&tar) {
                    warnings.push(format!(
                        "{} on {unit_name} targeted \"{}\" — dropped (not Force Complete or an order).",
                        kind.label(),
                        target.name().unwrap_or("MCU")
                    ));
                    mark_consumed(target, consumed);
                    continue;
                } else {
                    warnings.push(format!(
                        "{} on {unit_name} targeted missing MCU {tar} — dropped.",
                        kind.label()
                    ));
                    continue;
                };
                opts.seats[si].events.push(EventHook { kind, then });
            }
        }
    }
    read_abort_losses(by_index, entity_to_seat, opts);
    read_engage(by_index, entity_to_seat, opts);
}

/// `Engage Break{suffix}` names the lead; `Engage Near`, `Engage Time` and
/// `Engage Air` hold the distance, fight time and Attack Air radius.
fn read_engage(
    by_index: &HashMap<i32, &Il2Entity>,
    entity_to_seat: &HashMap<i32, usize>,
    opts: &mut TemplateOptions,
) {
    let named = |name: &str, block: &str| {
        by_index
            .values()
            .find(|e| e.block_type == block && e.name() == Some(name))
            .copied()
    };
    for brk in by_index.values() {
        if brk.block_type != "MCU_CMD_ForceComplete" {
            continue;
        }
        let Some(suffix) = brk.name().and_then(|n| n.strip_prefix(ENGAGE_BREAK)) else {
            continue;
        };
        let Some(&seat) = brk.objects.first().and_then(|id| entity_to_seat.get(id)) else {
            continue;
        };
        let Some(near) = named(&format!("{ENGAGE_NEAR}{suffix}"), "MCU_Proximity") else {
            continue;
        };
        if seat >= opts.seats.len() {
            continue;
        }
        let s = &mut opts.seats[seat];
        s.engage_enemy_m = prop_f32(near, "Distance", DEFAULT_ENGAGE_ENEMY_M);
        if let Some(t) = named(&format!("{ENGAGE_TIME}{suffix}"), "MCU_Timer") {
            s.engage_s = prop_f32(t, "Time", DEFAULT_ENGAGE_S);
        }
        s.engage_dump = prop_bool(brk, "EmergencyOrdnanceDrop", false);
        let route_area = named(&format!("{ENGAGE_AIR_ROUTE}{suffix}"), "MCU_CMD_AttackArea");
        s.engage_route_only = route_area.is_some();
        if let Some(a) =
            route_area.or_else(|| named(&format!("{ENGAGE_AIR}{suffix}"), "MCU_CMD_AttackArea"))
        {
            s.engage_area_m = prop_f32(a, "AttackArea", DEFAULT_ENGAGE_AREA_M);
            s.engage_priority = prop_i32(a, "Priority", 1);
        }
    }
}

/// `Emergency Ordnance Drop{suffix}` names the lead; `Abort Losses{suffix}`
/// holds how many losses abort it.
fn read_abort_losses(
    by_index: &HashMap<i32, &Il2Entity>,
    entity_to_seat: &HashMap<i32, usize>,
    opts: &mut TemplateOptions,
) {
    for drop in by_index.values() {
        if drop.block_type != "MCU_CMD_ForceComplete" {
            continue;
        }
        let Some(suffix) = drop.name().and_then(|n| n.strip_prefix(ABORT_DROP)) else {
            continue;
        };
        let Some(&seat) = drop.objects.first().and_then(|id| entity_to_seat.get(id)) else {
            continue;
        };
        let name = format!("{ABORT_LOSSES}{suffix}");
        let Some(count) = by_index
            .values()
            .find(|e| e.block_type == "MCU_Counter" && e.name() == Some(name.as_str()))
        else {
            continue;
        };
        let losses = prop_i32(count, "Counter", 0);
        if losses > 0 && seat < opts.seats.len() {
            opts.seats[seat].abort_losses = losses as u32;
            // OnDamaged into an `Abort Loss n` counter: damage counts too.
            let loss_prefix = ABORT_LOSS.trim_end();
            let on_damage = by_index.values().any(|e| {
                e.block_type == "MCU_TR_Entity"
                    && e.children.iter().flat_map(|c| c.children.iter()).any(|ev| {
                        ev.property("Type") == Some("12")
                            && ev
                                .property("TarId")
                                .and_then(|t| t.parse::<i32>().ok())
                                .and_then(|t| by_index.get(&t))
                                .and_then(|t| t.name())
                                .is_some_and(|n| {
                                    n.starts_with(loss_prefix)
                                        && !n.starts_with(ABORT_LOSSES)
                                        && n.ends_with(suffix)
                                })
                    })
            });
            opts.seats[seat].abort_on_damage = on_damage;
            opts.seats[seat].abort_drop = prop_bool(drop, "EmergencyOrdnanceDrop", true);
            let rtb = format!("{ABORT_RTB}{suffix}");
            if let Some(t) = by_index
                .values()
                .find(|e| e.block_type == "MCU_Timer" && e.name() == Some(rtb.as_str()))
            {
                opts.seats[seat].abort_rtb_s = prop_f32(t, "Time", ABORT_RTB_DELAY_S);
            }
            let near = format!("Abort Enemy Near{suffix}");
            opts.seats[seat].abort_enemy_m = by_index
                .values()
                .find(|e| e.block_type == "MCU_Proximity" && e.name() == Some(near.as_str()))
                .map(|e| prop_f32(e, "Distance", 0.0))
                .unwrap_or(0.0);
        }
    }
}

fn read_waypoints_into_opts(
    root: &Il2Entity,
    opts: &mut TemplateOptions,
    consumed: &mut HashSet<i32>,
) {
    // The template speed is the one most waypoints carry; the others are
    // that hop's own speed.
    let mut speeds: Vec<(i64, usize)> = Vec::new();
    visit(root, &mut |e| {
        if e.block_type == "MCU_Waypoint"
            && e.name().and_then(parse_wp_number).is_some()
            && let Some(v) = e.property("Speed").and_then(|v| v.parse::<f64>().ok())
        {
            let key = v.round() as i64;
            match speeds.iter_mut().find(|(k, _)| *k == key) {
                Some(entry) => entry.1 += 1,
                None => speeds.push((key, 1)),
            }
        }
    });
    if let Some(&(common, _)) = speeds
        .iter()
        .enumerate()
        .max_by(|(ia, a), (ib, b)| a.1.cmp(&b.1).then(ib.cmp(ia)))
        .map(|(_, s)| s)
    {
        opts.waypoint_speed = common as f32;
    }
    let template_speed = opts.waypoint_speed;
    visit(root, &mut |e| {
        if e.block_type != "MCU_Waypoint" {
            return;
        }
        let Some(n) = e.name().and_then(parse_wp_number) else {
            return;
        };
        mark_consumed(e, consumed);
        let hop_speed = prop_f32(e, "Speed", template_speed);
        let hop_speed = ((hop_speed - template_speed).abs() > 0.5).then_some(hop_speed);
        if n == 1 {
            opts.waypoint_priority = prop_i32(e, "Priority", opts.waypoint_priority);
            let y = prop_f32(e, "YPos", 0.0);
            let plane_alt = first_plane_altitude(&opts.seats) as f32;
            if y > 0.0 && (y - plane_alt).abs() > 1.0 {
                opts.waypoint_altitude = y;
            }
        }
        let y = prop_f32(e, "YPos", 0.0);
        let plane_alt = first_plane_altitude(&opts.seats) as f32;
        let hop_alt =
            if y > 0.0 && (y - plane_alt).abs() > 1.0 && (opts.waypoint_altitude - y).abs() > 1.0 {
                y
            } else {
                0.0
            };
        for seat in &mut opts.seats {
            for order in &mut seat.orders {
                if order.kind == OrderKind::GotoWaypoint && order.waypoint.max(1) == n {
                    order.priority = prop_i32(e, "Priority", order.priority);
                    order.wp_speed_kmh = hop_speed;
                    if hop_alt > 0.0 {
                        order.altitude = hop_alt;
                    } else if (y - plane_alt).abs() <= 1.0 {
                        order.altitude = 0.0;
                    }
                }
            }
        }
    });
}

/// A layout matches only when every unit sits within this of its slot. Files
/// the utility writes match to the millimetre; anything further off was
/// placed by hand and is kept as it is.
const LAYOUT_MATCH_M: f64 = 5.0;

fn infer_layout(
    loaded: &[LoadedUnit],
    reference: Option<(f64, f64)>,
    opts: &mut TemplateOptions,
    warnings: &mut Vec<String>,
) {
    let positions: Vec<(f64, f64)> = loaded.iter().filter_map(|u| u.object.pos_xz()).collect();
    if positions.len() < 2 {
        if opts.seats.iter().any(|s| s.unit.is_air()) {
            opts.place_layout = PlaceLayout::InvertedVee;
            opts.per_group = 4;
        } else {
            opts.place_layout = PlaceLayout::Column;
            opts.per_group = opts.seats.len().max(1) as u32;
        }
        return;
    }
    let origin = positions[0];
    let rel: Vec<(f64, f64)> = positions
        .iter()
        .map(|(x, z)| (x - origin.0, z - origin.1))
        .collect();
    let n = rel.len();
    let spacing = PLACEMENT_SPACING as f64;
    let mut best = (f64::MAX, PlaceLayout::Column, n.min(8) as u32, f64::MAX);
    for layout in PlaceLayout::ALL {
        for per in 1..=n.min(layout.max_per_group() as usize) {
            let mut err = 0.0;
            let mut worst: f64 = 0.0;
            for (i, &(dx, dz)) in rel.iter().enumerate() {
                let (ex, ez) = place_offset(layout, i, per, spacing);
                let ddx = dx - ex;
                let ddz = dz - ez;
                err += ddx * ddx + ddz * ddz;
                worst = worst.max(ddx.hypot(ddz));
            }
            if err < best.0 {
                best = (err, layout, per as u32, worst);
            }
        }
    }
    let rms = (best.0 / n as f64).sqrt();
    if best.3 <= LAYOUT_MATCH_M {
        opts.place_layout = best.1;
        opts.per_group = best.2;
        // Generate adds the box's height steps again.
        let per = best.2 as usize;
        for (i, seat) in opts.seats.iter_mut().enumerate() {
            if seat.unit.is_air() && seat.altitude > 0.0 {
                let up = place_height_offset(best.1, i, per) as f32;
                seat.altitude = (seat.altitude - up).max(0.0);
            }
        }
        return;
    }
    // Strike flights spawn turned toward their IP, and the flights of a raid
    // each sit in their own place: fit every flight around its own lead, in
    // the lead's heading.
    if let Some((layout, per, _)) = infer_flight_layout(loaded, opts) {
        opts.place_layout = layout;
        opts.per_group = per;
        for (_, members) in flights_of(&opts.seats) {
            for (k, &i) in members.iter().enumerate() {
                let seat = &mut opts.seats[i];
                if seat.unit.is_air() && seat.altitude > 0.0 {
                    let up = place_height_offset(layout, k, per as usize) as f32;
                    seat.altitude = (seat.altitude - up).max(0.0);
                }
            }
        }
        return;
    }
    if opts.seats.iter().any(|s| s.unit.is_air()) {
        opts.place_layout = PlaceLayout::InvertedVee;
        opts.per_group = 4.min(n as u32).max(1);
    } else {
        opts.place_layout = PlaceLayout::Column;
        opts.per_group = n.min(8) as u32;
    }
    let kept = keep_loaded_places(loaded, reference.unwrap_or(origin), opts);
    warnings.push(format!(
        "Non-standard placement: unit positions match no Template Builder layout (about {rms:.0} m off). {kept} unit(s) keep their positions from the file as moved units; Layout {} is used for units you add or reset.",
        opts.place_layout.label()
    ));
}

/// A non-standard file: every unit keeps where it is as a moved unit.
/// Units are measured from `reference` (the template origin, Zone IN). A
/// strike flight's wingmen are measured from their lead in the lead's
/// heading, because generate turns that flight toward its IP again; the
/// lead follows the Layout from its home. Returns how many units were kept.
fn keep_loaded_places(
    loaded: &[LoadedUnit],
    reference: (f64, f64),
    opts: &mut TemplateOptions,
) -> usize {
    let spacing = f64::from(PLACEMENT_SPACING);
    let per = opts.per_group.max(1) as usize;
    let mut places: Vec<Option<(f32, f32)>> = vec![None; opts.seats.len()];
    for (i, place) in places.iter_mut().enumerate() {
        let Some((x, z)) = loaded.get(i).and_then(|u| u.object.pos_xz()) else {
            continue;
        };
        let lead = if receives_orders(&opts.seats, i) {
            i
        } else {
            flight_lead_of(&opts.seats, i)
        };
        let (home_n, home_e) = strike_spawn_offset(&opts.seats, i);
        let turned = strike_face_ip(&opts.seats, i, home_n, home_e).is_some();
        if turned {
            if lead == i {
                continue;
            }
            let Some((lx, lz)) = loaded.get(lead).and_then(|u| u.object.pos_xz()) else {
                continue;
            };
            let h = loaded[lead]
                .object
                .property("YOri")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0);
            let (rn, re) = rotate_ne(x - lx, z - lz, -h);
            let (ln, le) = place_offset(opts.place_layout, lead, per, spacing);
            *place = Some(((ln + rn) as f32, (le + re) as f32));
        } else {
            *place = Some(((x - reference.0) as f32, (z - reference.1) as f32));
        }
    }
    let mut kept = 0;
    for (seat, place) in opts.seats.iter_mut().zip(places) {
        if place.is_some() {
            seat.custom_place = place;
            kept += 1;
        }
    }
    kept
}

/// Each flight's lead and its aircraft in formation order (lead first,
/// then NumberInFormation). An independent unit is a flight of one.
fn flights_of(seats: &[TemplateSeat]) -> Vec<(usize, Vec<usize>)> {
    let mut out = Vec::new();
    for (i, seat) in seats.iter().enumerate() {
        if matches!(seat.role, FlightRole::Follows(_)) {
            continue;
        }
        let mut members: Vec<usize> = seats
            .iter()
            .enumerate()
            .filter(|(_, s)| s.role == FlightRole::Follows(i))
            .map(|(j, _)| j)
            .collect();
        members.sort_by_key(|&j| (seats[j].number_in_formation, j));
        members.insert(0, i);
        out.push((i, members));
    }
    out
}

/// The layout every flight fits around its lead, turned by the lead's YOri:
/// (layout, units per group = the largest flight, rms metres). `None` when
/// there is no flight of two or more, or no layout is within 25 m.
fn infer_flight_layout(
    loaded: &[LoadedUnit],
    opts: &TemplateOptions,
) -> Option<(PlaceLayout, u32, f64)> {
    let flights: Vec<(usize, Vec<usize>)> = flights_of(&opts.seats)
        .into_iter()
        .filter(|(_, m)| m.len() >= 2)
        .collect();
    let per = flights.iter().map(|(_, m)| m.len()).max()?;
    let spacing = f64::from(PLACEMENT_SPACING);
    // (forward, right) of each wingman from its lead, in the lead's heading.
    let mut rel: Vec<(usize, f64, f64)> = Vec::new();
    for (lead, members) in &flights {
        let lead_unit = loaded.get(*lead)?;
        let (lx, lz) = lead_unit.object.pos_xz()?;
        let h = lead_unit
            .object
            .property("YOri")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
            .to_radians();
        let (fx, fz) = (h.cos(), h.sin());
        let (rx, rz) = (-h.sin(), h.cos());
        for (k, &i) in members.iter().enumerate().skip(1) {
            let (x, z) = loaded.get(i)?.object.pos_xz()?;
            let (dx, dz) = (x - lx, z - lz);
            rel.push((k, dx * fx + dz * fz, dx * rx + dz * rz));
        }
    }
    let mut best: Option<(f64, PlaceLayout, f64)> = None;
    for layout in PlaceLayout::ALL {
        if per > layout.max_per_group() as usize {
            continue;
        }
        let offs: Vec<f64> = rel
            .iter()
            .map(|&(k, f, r)| {
                let (ef, er) = layout_seat(layout, k, per, spacing);
                (f - ef).hypot(r - er)
            })
            .collect();
        let err: f64 = offs.iter().map(|d| d * d).sum();
        let worst = offs.iter().copied().fold(0.0, f64::max);
        if best.is_none_or(|(e, _, _)| err < e) {
            best = Some((err, layout, worst));
        }
    }
    let (err, layout, worst) = best?;
    let rms = (err / rel.len().max(1) as f64).sqrt();
    (worst <= LAYOUT_MATCH_M).then_some((layout, per as u32, rms))
}

fn collect_dropped(
    root: &Il2Entity,
    consumed: &HashSet<i32>,
    native: bool,
    warnings: &mut Vec<String>,
) {
    let mut icons = 0;
    let mut subtitles = 0;
    let mut extra_zones = Vec::new();
    let mut extra_groups = Vec::new();
    let mut extra_cmds = Vec::new();
    let mut extra_other = Vec::new();
    let mut nodegates = false;
    visit(root, &mut |e| {
        if std::ptr::eq(e, root) {
            return;
        }
        if e.block_type == "Group"
            && e.name()
                .is_some_and(|n| n.eq_ignore_ascii_case("NodeGates"))
        {
            nodegates = true;
            return;
        }
        if matches!(e.name(), Some("Logic" | "Units" | "Orders" | "Waypoints")) {
            return;
        }
        if consumed.contains(&e.index.unwrap_or(-1)) {
            return;
        }
        match e.block_type.as_str() {
            "MCU_Icon" => icons += 1,
            "MCU_TR_Subtitle" | "MCU_Subtitle" => subtitles += 1,
            "MCU_CheckZone" => {
                extra_zones.push(e.name().unwrap_or("checkzone").to_string());
            }
            "Group" => {
                if let Some(n) = e.name() {
                    if !matches!(n, "Logic" | "Units" | "Orders" | "Waypoints")
                        && !n.eq_ignore_ascii_case("NodeGates")
                    {
                        extra_groups.push(n.to_string());
                    }
                }
            }
            b if b.starts_with("MCU_CMD_") => {
                extra_cmds.push(format!("{} \"{}\"", b, e.name().unwrap_or("command")));
            }
            "MCU_Timer"
            | "MCU_Counter"
            | "MCU_Activate"
            | "MCU_Deactivate"
            | "MCU_Delete"
            | "MCU_Spawner"
            | "MCU_TR_MissionBegin"
            | "MCU_Waypoint"
            | "MCU_TR_ComplexTrigger"
            | "MCU_Random" => {
                if native || distinctive_drop(e) {
                    extra_other.push(format!(
                        "{} \"{}\"",
                        e.block_type,
                        e.name().unwrap_or("MCU")
                    ));
                }
            }
            "Plane" | "Vehicle" | "Train" | "Ship" | "MCU_TR_Entity" | "OnEvents" | "OnEvent"
            | "OnReports" | "OnReport" | "Carriages" => {}
            _ => {
                if e.index.is_some() && distinctive_drop(e) {
                    extra_other.push(format!(
                        "{} \"{}\"",
                        e.block_type,
                        e.name().unwrap_or("block")
                    ));
                }
            }
        }
    });
    if nodegates {
        warnings.push("Dropped NodeGates (fighter-pack link logic).".into());
    }
    if icons > 0 {
        warnings.push(format!(
            "Dropped {icons} map icon{}.",
            if icons == 1 { "" } else { "s" }
        ));
    }
    if subtitles > 0 {
        warnings.push(format!(
            "Dropped {subtitles} subtitle{}.",
            if subtitles == 1 { "" } else { "s" }
        ));
    }
    extra_zones.sort();
    extra_zones.dedup();
    for name in extra_zones {
        warnings.push(format!("Dropped checkzone \"{name}\"."));
    }
    extra_groups.sort();
    extra_groups.dedup();
    for name in extra_groups {
        warnings.push(format!(
            "Dropped subgroup \"{name}\" (custom logic is not imported)."
        ));
    }
    for cmd in extra_cmds {
        warnings.push(format!("Dropped command {cmd}."));
    }
    extra_other.sort();
    extra_other.dedup();
    const MAX_OTHER: usize = 12;
    let extra_n = extra_other.len();
    for item in extra_other.into_iter().take(MAX_OTHER) {
        warnings.push(format!("Dropped {item}."));
    }
    if extra_n > MAX_OTHER {
        warnings.push(format!(
            "Dropped {} more custom MCU(s).",
            extra_n - MAX_OTHER
        ));
    }
}

fn distinctive_drop(e: &Il2Entity) -> bool {
    let name = e.name().unwrap_or("");
    if name.is_empty() {
        return false;
    }
    !matches!(
        name,
        "Self Deactivate"
            | "Translator Mission Begin"
            | "Trigger Delete"
            | "Deactivate Units"
            | "Deactivate Unit(s)"
            | "Activate Units"
            | "Activate Unit(s)"
            | "Trigger Activate"
            | "Trigger Deactivate"
            | "Trigger Timer"
            | "Trigger Check Zone"
            | "Force Complete"
            | "ORDERS"
            | "2s"
            | "3s"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::{parse_group_file, parse_il2_document};
    use crate::serialize::serialize_group;

    fn at(block: &str, name: &str, x: f64, z: f64) -> Il2Entity {
        let mut e = Il2Entity::new(block);
        if !name.is_empty() {
            e.set_name(name);
        }
        e.set_property("XPos", format!("{x:.3}"));
        e.set_property("ZPos", format!("{z:.3}"));
        e
    }

    /// A plane, an AttackArea, and Mission Complete. No gun, so the army
    /// classifier would call it artillery.
    fn strike_fixture(name: &str, country: &str) -> Il2Entity {
        let mut plane = at("Plane", "Lead", 1000.0, 2000.0);
        plane.set_property("Country", country);
        plane.set_property("NumberInFormation", "0");
        let mut area = at("MCU_CMD_AttackArea", "Attack", 5000.0, 6000.0);
        area.set_property("AttackGround", "1");
        let mut g = Il2Entity::new("Group");
        g.set_name(name);
        g.children = vec![
            plane,
            at("MCU_CheckZone", "Zone IN", 5000.0, 6000.0),
            at("MCU_Waypoint", "WP 1", 3000.0, 4000.0),
            area,
            at("MCU_Timer", "Mission Complete 1", 0.0, 0.0),
        ];
        g
    }

    #[test]
    fn loaded_strike_is_a_mission_not_artillery() {
        let strike = strike_fixture("Il-10 Strike", "501");
        assert_eq!(
            crate::weapon_range::classify_army_unit(&strike),
            crate::weapon_range::ArmyUnitKind::Artillery
        );
        let taken = take_strike_missions(strike).expect("a strike comes back as a mission");
        assert!(!taken.packed);
        let layout = strike_layout(&taken.groups[0], false).unwrap();
        assert_eq!(layout.name, "Il-10 Strike");
        assert!(!layout.western);
        assert_eq!(layout.target, (5000.0, 6000.0));
        assert_eq!(layout.start, (1000.0, 2000.0));
        assert_eq!(layout.ip, (3000.0, 4000.0));

        let mut gun = at("Vehicle", "Gun", 10.0, 20.0);
        gun.set_property("Script", r#"LuaScripts\WorldObjects\fixedobjects\ml20.txt"#);
        let mut area = at("MCU_CMD_AttackArea", "Attack", 10.0, 20.0);
        area.set_property("AttackGround", "1");
        let mut arty = Il2Entity::new("Group");
        arty.set_name("Battery");
        arty.children = vec![gun, area];
        assert!(take_strike_missions(arty).is_err());

        let mut pack = Il2Entity::new("Group");
        pack.set_name("Exclusive Activation");
        pack.children = vec![
            strike_fixture("Il-10 Strike [1]", "501"),
            strike_fixture("F-80 Strike [2]", "601"),
            at("Group", "NodeGates", 0.0, 0.0),
        ];
        let taken = take_strike_missions(pack).unwrap();
        assert!(taken.packed);
        assert_eq!(taken.groups.len(), 2);
        assert_eq!(
            strike_layout(&taken.groups[0], true).unwrap().name,
            "Il-10 Strike"
        );
        assert!(strike_layout(&taken.groups[1], true).unwrap().western);

        let f80 = parse_group_file(include_str!(
            "../TemplateExamples/Historical1950/1950_US_F80_HVAR_Strike_4ship.Group"
        ))
        .unwrap();
        assert_eq!(strike_side(&f80), Some(true));
        assert!(take_strike_missions(f80).is_ok());

        let mut cap = Il2Entity::new("Group");
        cap.set_name("NATO CAP 2");
        cap.children = vec![
            at("MCU_Waypoint", "WP 4", 1.0, 1.0),
            at("MCU_Waypoint", "WP 5", 2.0, 2.0),
            at("MCU_Timer", "Return to WP 1", 0.0, 0.0),
        ];
        let mut tasking = Il2Entity::new("Group");
        tasking.set_name("Air Tasking");
        tasking.children = vec![cap, at("Group", "Air Tasking Logic", 0.0, 0.0)];
        let taken = take_strike_missions(tasking).unwrap();
        assert_eq!(taken.groups.len(), 1);
        assert!(is_cap_group(&taken.groups[0]));
    }

    fn four_migs() -> TemplateOptions {
        let mig = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.seats = (0..4)
            .map(|i| {
                let mut seat = TemplateSeat::new(mig.clone());
                seat.role = if i == 0 {
                    FlightRole::Lead
                } else {
                    FlightRole::Follows(0)
                };
                if i == 0 {
                    seat.orders = vec![
                        OrderSpec {
                            kind: OrderKind::Formation,
                            formation_type: AIR_COLUMN_PAIRS,
                            ..OrderSpec::default()
                        },
                        OrderSpec {
                            kind: OrderKind::AttackArea,
                            ..OrderSpec::default()
                        },
                    ];
                }
                seat.number_in_formation = i as i32;
                seat.country = 501;
                seat.skill = 2;
                seat.altitude = 1000.0;
                seat
            })
            .collect();
        opts
    }

    fn one_mig() -> TemplateOptions {
        let mig = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.seats = vec![TemplateSeat::new(mig)];
        opts.waypoint_count = 0;
        opts
    }

    #[test]
    fn finger_four_has_distinct_seats() {
        let pts: Vec<_> = (0..4).map(|i| finger_four_offset(i, 150.0)).collect();
        for (i, a) in pts.iter().enumerate() {
            for (j, b) in pts.iter().enumerate() {
                if i != j {
                    assert!(
                        (a.0 - b.0).abs() > 1.0 || (a.1 - b.1).abs() > 1.0,
                        "seats {i} and {j} overlap"
                    );
                }
            }
        }
        assert_eq!(pts[0], (0.0, 0.0));
        assert!(pts[1].1 > 0.0, "seat 2 is right of lead (east / +Z)");
        assert!(pts[2].1 < 0.0, "seat 3 is left of lead");
        let next = finger_four_offset(4, 150.0);
        assert!(next.0 < pts[0].0, "second flight sits behind the first");
    }

    #[test]
    fn catalog_reads_kind_subgroups() {
        let src = r#"Group
{
  Name = "Unit Catalog";
  Index = 1;
  Group
  {
    Name = "Planes";
    Index = 2;
    Plane
    {
      Name = "MiG";
      Index = 3;
      LinkTrId = 4;
      Script = "LuaScripts\WorldObjects\Planes\mig15bis.txt";
      Model = "graphics\planes\mig15bis\mig15bis.mgm";
    }
    MCU_TR_Entity
    {
      Index = 4;
      Name = "Plane entity";
      MisObjID = 3;
      Enabled = 0;
    }
  }
  Group
  {
    Name = "Vehicles";
    Index = 5;
    Vehicle
    {
      Name = "T-34";
      Index = 6;
      LinkTrId = 7;
      Script = "LuaScripts\WorldObjects\Vehicles\t34.txt";
    }
    MCU_TR_Entity
    {
      Index = 7;
      Name = "Vehicle entity";
      MisObjID = 6;
      Enabled = 0;
    }
  }
}
"#;
        let root = parse_group_file(src).unwrap();
        let cat = load_catalog(&root);
        assert_eq!(cat.len(), 2);
        assert_eq!(cat[0].kind, UnitKind::Plane);
        assert_eq!(cat[0].name, "MiG");
        assert_eq!(cat[1].kind, UnitKind::Vehicle);
        assert_eq!(cat[1].name, "T-34");
    }

    #[test]
    fn catalog_reads_all_trains_from_model_types() {
        let root = parse_il2_document(include_str!("../assets/Models.Group")).unwrap();
        let cat = load_catalog(&root);
        assert!(cat.iter().any(|u| u.kind == UnitKind::Plane));
        assert!(cat.iter().any(|u| u.kind == UnitKind::Vehicle));
        assert!(
            cat.iter().any(|u| u.kind == UnitKind::Train),
            "All Trains prototypes should load as Train units"
        );
        assert!(cat.iter().any(|u| u.kind == UnitKind::Ship));
        let train = cat
            .iter()
            .find(|u| u.kind == UnitKind::Train)
            .expect("train prototype");
        let cars = train.prototype_carriages();
        assert!(
            cars.iter()
                .any(|s| s.to_ascii_lowercase().contains("carbox")),
            "catalog train should list rail cars, got {cars:?}"
        );
        let tender = train.default_carriages();
        assert_eq!(
            tender.len(),
            1,
            "default consist is the tender, got {tender:?}"
        );
        assert!(script_type_id(&tender[0]).contains("tender"));
        assert!(tender.len() < cars.len());
    }

    #[test]
    fn bundled_catalog_splits_infantry_by_country() {
        let cat = bundled_catalog();
        let infantry: Vec<_> = cat
            .iter()
            .filter(|u| u.kind == UnitKind::Infantry)
            .collect();
        assert_eq!(infantry.len(), 9, "nine Korea squads");
        assert!(
            !cat.iter().any(|u| u.kind == UnitKind::Vehicle
                && weapon_range::is_infantry_script(&u.script)),
            "infantry scripts must not stay under Vehicles"
        );
        let mut countries: Vec<i32> = infantry.iter().map(|u| u.country()).collect();
        countries.sort();
        countries.dedup();
        assert_eq!(countries, vec![502, 503, 601], "PRC, DPRK, USA");
        let dprk = infantry.iter().filter(|u| u.country() == 503).count();
        let prc = infantry.iter().filter(|u| u.country() == 502).count();
        let usa = infantry.iter().filter(|u| u.country() == 601).count();
        assert_eq!((dprk, prc, usa), (3, 3, 3));
    }

    #[test]
    fn generate_train_writes_selected_carriages_in_order() {
        let train = bundled_catalog()
            .into_iter()
            .find(|u| u.kind == UnitKind::Train)
            .expect("train in catalog");
        let cars = train.prototype_carriages();
        let box_car = cars
            .iter()
            .find(|s| script_type_id(s) == "carbox")
            .cloned()
            .expect("box car");
        let tank = cars
            .iter()
            .find(|s| script_type_id(s) == "cartank")
            .cloned()
            .expect("tank car");
        let mut seat = TemplateSeat::new(train);
        let tender = seat.carriages.clone();
        assert_eq!(tender.len(), 1);
        seat.carriages = vec![tender[0].clone(), box_car.clone(), tank.clone()];
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        opts.per_group = 1;
        opts.seats = vec![seat];
        let pack = generate_template(&opts).unwrap();
        assert_eq!(pack.count_block_type("Train"), 1);
        let mut written = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "Train" {
                written = train_carriages(e);
            }
        });
        assert_eq!(written, vec![tender[0].clone(), box_car, tank]);
        let text = serialize_group(&pack);
        assert!(text.contains("carbox.txt"));
        assert!(text.contains("cartank.txt"));
        assert!(
            !text.contains("carpassenger.txt"),
            "unselected cars must not be written"
        );
        pack.for_each(&mut |e| {
            if e.block_type == "Train" {
                assert_eq!(
                    e.property("ModMask"),
                    Some("0"),
                    "stock train ModMask is 0, not aircraft 1"
                );
            }
        });
    }

    #[test]
    fn generate_train_writes_selected_carriage_mod_mask() {
        let train = bundled_catalog()
            .into_iter()
            .find(|u| u.kind == UnitKind::Train)
            .expect("train in catalog");
        let box_car = train
            .prototype_carriages()
            .into_iter()
            .find(|s| script_type_id(s) == "carbox")
            .expect("box car");
        let mut seat = TemplateSeat::new(train);
        assert_eq!(seat.mod_mask, "0");
        seat.carriages.push(box_car);
        seat.mod_mask = "100".into();
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        opts.per_group = 1;
        opts.seats = vec![seat];
        let pack = generate_template(&opts).unwrap();
        pack.for_each(&mut |e| {
            if e.block_type == "Train" {
                assert_eq!(e.property("ModMask"), Some("100"));
            }
        });
    }

    #[test]
    fn generate_vehicle_writes_stock_mod_mask_zero() {
        let gaz = bundled_catalog()
            .into_iter()
            .find(|u| u.script.to_ascii_lowercase().contains("gaz63.txt"))
            .expect("GAZ-63 in catalog");
        let mut seat = TemplateSeat::new(gaz);
        assert_eq!(seat.mod_mask, "0");
        seat.mod_mask = "100".into();
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        opts.per_group = 1;
        opts.seats = vec![seat];
        let pack = generate_template(&opts).unwrap();
        pack.for_each(&mut |e| {
            if e.block_type == "Vehicle" {
                assert_eq!(e.property("ModMask"), Some("100"));
            }
        });
        let stock = bundled_catalog()
            .into_iter()
            .find(|u| u.script.to_ascii_lowercase().contains("gaz63.txt"))
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        opts.per_group = 1;
        opts.seats = vec![TemplateSeat::new(stock)];
        let pack = generate_template(&opts).unwrap();
        pack.for_each(&mut |e| {
            if e.block_type == "Vehicle" {
                assert_eq!(
                    e.property("ModMask"),
                    Some("0"),
                    "stock vehicle ModMask is 0, not aircraft 1"
                );
            }
        });
    }

    #[test]
    fn usa_rifle_squad_catalog_model_is_unsuffixed() {
        let root = parse_il2_document(include_str!("../assets/Models.Group")).unwrap();
        let cat = load_catalog(&root);
        let unit = cat
            .iter()
            .find(|u| {
                u.script
                    .to_ascii_lowercase()
                    .contains("squad-rifle-1950-usa")
            })
            .expect("USA rifle squad");
        let model = unit.object.property("Model").unwrap().trim_matches('"');
        assert_eq!(
            model,
            r"graphics\vehicles\infantry\squad-rifle-1950-usa.mgm"
        );
    }

    #[test]
    fn bundled_catalog_includes_fixed_and_user_added() {
        let cat = bundled_catalog();
        assert!(
            cat.iter().any(|u| u.kind == UnitKind::Fixed
                && u.script.to_ascii_lowercase().contains("fixedobjects")),
            "Fixed Objects group should load as Fixed Units"
        );
        assert!(
            !cat.iter().any(|u| u.kind == UnitKind::UserAdded),
            "User Added stays empty until the user appends a group"
        );
        let src = include_str!("../assets/Models.Group");
        let expected: Vec<String> = src
            .lines()
            .filter_map(|line| {
                let t = line.trim();
                let rest = t.strip_prefix("Script = \"")?;
                let path = rest.strip_suffix("\";")?;
                if path.to_ascii_lowercase().contains("fixedobjects") {
                    Some(path.to_string())
                } else {
                    None
                }
            })
            .collect();
        assert!(
            !expected.is_empty(),
            "Models.Group should list fixed-object scripts"
        );
        let mut loaded: Vec<String> = cat
            .iter()
            .filter(|u| u.kind == UnitKind::Fixed)
            .map(|u| u.script.clone())
            .collect();
        loaded.sort();
        let mut expected = expected;
        expected.sort();
        expected.dedup();
        loaded.dedup();
        assert_eq!(
            loaded, expected,
            "Fixed Units catalog should include every prototype in Models.Group"
        );
    }

    #[test]
    fn bundled_catalog_units_have_model_specs() {
        for unit in bundled_catalog() {
            assert!(
                crate::model_spec::spec_for(&unit.script).is_some(),
                "missing ModelSpec for {} ({})",
                unit.label(),
                unit.script
            );
        }
    }

    #[test]
    fn ferry_models_are_ship_units() {
        let cat = bundled_catalog();
        let ferry = |script: &str| {
            cat.iter()
                .find(|u| u.script.to_ascii_lowercase().contains(script))
                .unwrap_or_else(|| panic!("{script} missing from the ship catalog"))
        };
        let m2 = ferry("ferrym2");
        let n2p = ferry("ferryn2p");
        assert_eq!(m2.kind, UnitKind::Ship);
        assert_eq!(n2p.kind, UnitKind::Ship);
        assert_eq!(m2.label(), "M2 ferry");
        assert_eq!(n2p.label(), "N2P ferry");
        assert_eq!(m2.country(), 601);
        assert_eq!(n2p.country(), 503);
    }

    #[test]
    fn zone_defaults_follow_air_ground_train_mix() {
        assert_eq!(zone_defaults(ZoneMix::Air), (16_000.0, 35_000.0));
        assert_eq!(zone_defaults(ZoneMix::Ground), (10_000.0, 19_000.0));
        assert_eq!(zone_defaults(ZoneMix::Train), (19_000.0, 30_000.0));
        assert_eq!(visual_range_m(ZoneMix::Air), 16_000.0);
        assert_eq!(visual_range_m(ZoneMix::Ground), 10_000.0);
        assert_eq!(visual_range_m(ZoneMix::Train), 19_000.0);
        assert!(near_visual_range(16_000.0, 16_000.0));
        assert!(near_visual_range(16_400.0, 16_000.0));
        assert!(!near_visual_range(18_000.0, 16_000.0));
        assert!(near_visual_range(10_200.0, 10_000.0));
        assert!(near_visual_range(18_500.0, 19_000.0));
        assert!(zone_mix_for_seats(&[]).is_none());

        let plane = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let vehicle = bundled_catalog()
            .into_iter()
            .find(|u| u.kind == UnitKind::Vehicle)
            .unwrap();
        let train = bundled_catalog()
            .into_iter()
            .find(|u| u.kind == UnitKind::Train)
            .unwrap();
        assert_eq!(
            zone_mix_for_seats(&[TemplateSeat::new(plane.clone())]),
            Some(ZoneMix::Air)
        );
        assert_eq!(
            zone_mix_for_seats(&[TemplateSeat::new(vehicle.clone())]),
            Some(ZoneMix::Ground)
        );
        assert_eq!(
            zone_mix_for_seats(&[TemplateSeat::new(train.clone())]),
            Some(ZoneMix::Train)
        );
        assert_eq!(
            zone_mix_for_seats(&[
                TemplateSeat::new(train.clone()),
                TemplateSeat::new(vehicle.clone()),
            ]),
            Some(ZoneMix::Train)
        );
        assert_eq!(
            zone_mix_for_seats(&[
                TemplateSeat::new(train.clone()),
                TemplateSeat::new(vehicle.clone()),
                TemplateSeat::new(vehicle.clone()),
            ]),
            Some(ZoneMix::Ground)
        );
        assert_eq!(
            zone_mix_for_seats(&[TemplateSeat::new(plane), TemplateSeat::new(train)]),
            Some(ZoneMix::Air)
        );
        let opts = TemplateOptions::default();
        assert!((opts.zone_in - AIR_ZONE_IN_M).abs() < f32::EPSILON);
        assert!((opts.zone_out - AIR_ZONE_OUT_M).abs() < f32::EPSILON);
    }

    #[test]
    fn generate_writes_hooks_other_modes_need() {
        let pack = generate_template(&four_migs()).unwrap();
        assert!(pack.find_by_name("Zone IN").is_some());
        assert!(pack.find_by_name("Zone Out").is_some());
        assert!(pack.find_by_name("ENABLE / PULSE IN").is_some());
        assert!(pack.find_by_name("PULSE OUT").is_some());
        assert!(pack.find_by_name("COOLDOWN").is_some());
        assert!(pack.find_by_name("END").is_none());
        assert!(pack.find_by_name("MISSION END").is_some());
        assert!(pack.find_by_name("MISSION END ORDERS").is_some());
        assert!(pack.find_by_name("DELAYED END ORDERS").is_some());
        assert!(pack.find_by_name("Translator Mission Begin").is_some());
        assert!(pack.find_by_name("NodeGates").is_none());
        let zone_in = pack.find_by_name("Zone IN").unwrap();
        assert_eq!(zone_in.property("Closer"), Some("1"));
        assert_eq!(zone_in.property("PlaneCoalitions"), Some("[2]"));
        let zone_out = pack.find_by_name("Zone Out").unwrap();
        assert_eq!(zone_out.property("Closer"), Some("0"));
        let in_r: f64 = zone_in.property("Zone").unwrap().parse().unwrap();
        let out_r: f64 = zone_out.property("Zone").unwrap().parse().unwrap();
        assert!(out_r > in_r);
        assert!(pack.find_by_name("AttackArea").is_some());
        assert!(pack.find_by_name("WP 1").is_none());
        assert!(pack.find_by_name("WP DELAY").is_none());
        assert_eq!(pack.count_block_type("Plane"), 4);
        assert_eq!(pack.count_block_type("MCU_TR_Entity"), 4);
        let text = serialize_group(&pack);
        let again = parse_group_file(&text).unwrap();
        assert!(again.find_by_name("Zone IN").is_some());
        assert!(text.contains("MCU_CMD_AttackArea"));
        assert!(text.contains("MCU_CMD_Formation"));
        assert!(!text.contains('\u{2013}'));
        assert!(!text.contains("NodeGates"));
        let formation = pack.find_by_name("Formation").unwrap();
        assert_eq!(formation.property("FormationType"), Some("4"));
        assert_eq!(formation.property("FormationDensity"), Some("2"));
        assert_eq!(formation.property("FlightSize"), Some("1"));
    }

    #[test]
    fn empty_units_is_an_error() {
        let opts = TemplateOptions::default();
        assert!(generate_template(&opts).is_err());
    }

    #[test]
    fn mission_end_is_cleanup_hub() {
        let pack = generate_template(&four_migs()).unwrap();
        assert!(
            pack.find_by_name("Trigger Delete").is_none(),
            "Activate keeps the units so the zone can bring them back"
        );
        assert!(pack.find_by_name("DELETE DELAY").is_none());
        let hub = pack.find_by_name("MISSION END").unwrap();
        let end_orders = pack.find_by_name("MISSION END ORDERS").unwrap();
        let delayed = pack.find_by_name("DELAYED END ORDERS").unwrap();
        assert!(hub.targets.contains(&end_orders.index.unwrap()));
        assert!(hub.targets.contains(&delayed.index.unwrap()));
        let force = pack.find_by_name("Force Complete - High").unwrap();
        assert_eq!(force.property("Priority"), Some("2"));
        assert!(end_orders.targets.contains(&force.index.unwrap()));
        assert!(pack.find_by_name("RTB").is_none());
        assert!(pack.find_by_name("RTB DELAY").is_none());
        assert!(
            !end_orders.targets.contains(
                &pack
                    .find_by_name("Deactivate Units")
                    .unwrap()
                    .index
                    .unwrap()
            )
        );
        let deactivate = pack.find_by_name("Deactivate Units").unwrap();
        assert_eq!(delayed.targets, vec![deactivate.index.unwrap()]);
        assert!(pack.find_by_name("Deactivate Units").is_some());
        let info = crate::bombers::inspect_plan(&pack).unwrap();
        assert_eq!(info.suggested_completion, hub.index);
        assert!(
            info.cleanup_warnings.get(&hub.index.unwrap()).is_none(),
            "MISSION END should deactivate every unit, got {:?}",
            info.cleanup_warnings.get(&hub.index.unwrap())
        );
    }

    #[test]
    fn activate_skips_spawner() {
        let pack = generate_template(&four_migs()).unwrap();
        assert_eq!(pack.count_block_type("MCU_Spawner"), 0);
        assert_eq!(pack.count_block_type("MCU_Counter"), 0);
        assert!(pack.find_by_name("Activate Units").is_some());
        let zone_in = pack.find_by_name("Zone IN").unwrap();
        let activate = pack.find_by_name("Activate Units").unwrap();
        assert!(
            !zone_in.targets.contains(&activate.index.unwrap()),
            "Zone IN must not pulse Activate directly"
        );
        let bring = pack.find_by_name("MISSION BEGIN").unwrap();
        assert!(zone_in.targets.contains(&bring.index.unwrap()));
        assert!(bring.targets.contains(&activate.index.unwrap()));
        assert!(pack.find_by_name("STRIKE END").is_none());
    }

    #[test]
    fn zone_in_activates_then_pulses_zone_out() {
        let pack = generate_template(&four_migs()).unwrap();
        let zone_in = pack.find_by_name("Zone IN").unwrap();
        let zone_out = pack.find_by_name("Zone Out").unwrap();
        let react_out = pack.find_by_name("Zone Out ReActivate").unwrap();
        let pulse_out = pack.find_by_name("PULSE OUT").unwrap();
        assert_eq!(pulse_out.block_type, "MCU_Timer");
        assert_eq!(pulse_out.property("Time"), Some("0.10"));
        assert!(zone_in.targets.contains(&react_out.index.unwrap()));
        assert!(zone_in.targets.contains(&pulse_out.index.unwrap()));
        assert!(react_out.targets.contains(&zone_out.index.unwrap()));
        assert!(pulse_out.targets.contains(&zone_out.index.unwrap()));
        assert_eq!(react_out.block_type, "MCU_Activate");
    }

    fn assert_repeat_spawn_graph(root: &Il2Entity) {
        assert!(root.find_by_name("SpawnCount ReActivate").is_none());
        assert!(root.find_by_name("SpawnCount Deactivate").is_none());
        assert!(root.find_by_name("CATCH ALL").is_none());

        let spawn_count = root.find_by_name("SpawnCount").unwrap();
        let spawner = root.find_by_name("Trigger Spawner").unwrap();
        let death = root.find_by_name("DeathCount").unwrap();
        let cooldown = root.find_by_name("COOLDOWN").unwrap();
        let zone_in = root.find_by_name("Zone IN").unwrap();
        let zone_out = root.find_by_name("Zone Out").unwrap();
        let mission_end = root.find_by_name("MISSION END").unwrap();
        let react_in = root.find_by_name("Zone In ReActivate").unwrap();
        let pulse_in = root.find_by_name("ENABLE / PULSE IN").unwrap();
        let death_on = root.find_by_name("DeathCount ReActivate").unwrap();
        let death_off = root.find_by_name("DeathCount Deactivate").unwrap();
        let reset = root.find_by_name("Reset Counter").unwrap();
        let modifier = root.find_by_name("Modifier Set Value").unwrap();

        assert_eq!(spawn_count.property("Dropcount"), Some("1"));
        assert_eq!(spawn_count.targets, vec![spawner.index.unwrap()]);

        assert_eq!(modifier.block_type, "MCU_ModifierSetVal");
        assert_eq!(modifier.property("ParamIndex"), Some("0"));
        assert_eq!(modifier.property("Data0"), Some("0"));
        assert_eq!(modifier.targets, vec![death.index.unwrap()]);
        assert_eq!(reset.block_type, "MCU_Timer");
        assert_eq!(reset.targets, vec![modifier.index.unwrap()]);

        assert_eq!(death.targets, vec![cooldown.index.unwrap()]);
        assert_eq!(cooldown.targets, vec![spawner.index.unwrap()]);
        assert!(
            !death.targets.contains(&mission_end.index.unwrap()),
            "a wipe must not cleanup mid-fight"
        );

        assert!(zone_in.targets.contains(&death_on.index.unwrap()));
        assert!(zone_out.targets.contains(&death_off.index.unwrap()));
        assert!(zone_out.targets.contains(&mission_end.index.unwrap()));
        assert!(zone_out.targets.contains(&react_in.index.unwrap()));
        assert!(zone_out.targets.contains(&pulse_in.index.unwrap()));
        assert!(zone_out.targets.contains(&reset.index.unwrap()));
        assert!(
            !zone_out.targets.contains(&cooldown.index.unwrap()),
            "Zone Out must not start cooldown"
        );
    }

    #[test]
    fn improved_cooldown_logic_example_matches_repeat_spawn_contract() {
        let root = parse_group_file(include_str!(
            "../TemplateExamples/ImprovedCooldownLogic.Group"
        ))
        .expect("parse ImprovedCooldownLogic.Group");
        assert_repeat_spawn_graph(&root);
        let death = root.find_by_name("DeathCount").unwrap();
        let events = entity_events(&root);
        let hits = events
            .iter()
            .filter(|(t, tar)| *t == 4 && *tar == death.index.unwrap())
            .count();
        assert_eq!(hits, 4);
    }

    #[test]
    fn spawn_uses_counter_reset() {
        let mut opts = one_mig();
        opts.bring_up = BringUp::Spawn;
        opts.allow_multiple_spawns = true;
        opts.spawn_cooldown_min = 5.0;
        let pack = generate_template(&opts).unwrap();
        assert_eq!(pack.count_block_type("MCU_Spawner"), 1);
        assert!(pack.find_by_name("Activate Units").is_none());
        let counter = pack.find_by_name("SpawnCount").unwrap();
        assert_eq!(counter.property("Counter"), Some("1"));
        let spawner = pack.find_by_name("Trigger Spawner").unwrap();
        assert_eq!(spawner.objects.len(), 1);
        let mut entities = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "MCU_TR_Entity" {
                entities.push(e.index.unwrap());
            }
        });
        assert_eq!(spawner.objects, entities);
        assert!(pack.find_by_name("SPAWN UNITS").is_some());
        let cooldown = pack.find_by_name("COOLDOWN").unwrap();
        assert_eq!(cooldown.property("Time"), Some("300"));
        let death = pack.find_by_name("DeathCount").unwrap();
        assert_eq!(death.property("Counter"), Some("1"));
        assert_repeat_spawn_graph(&pack);
        let delete = pack.find_by_name("Trigger Delete").unwrap();
        assert_eq!(delete.objects, entities);
        let events = entity_events(&pack);
        assert!(
            events
                .iter()
                .any(|(t, tar)| *t == 13 && *tar == death.index.unwrap()),
            "aircraft OnKilled should pulse DeathCount, got {events:?}"
        );
        let text = serialize_group(&pack);
        assert!(text.contains("MCU_ModifierSetVal"));
        assert!(text.contains("ParamIndex = 0;"));
    }

    #[test]
    fn repeat_spawn_counts_every_destroyed_unit() {
        let mig = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.bring_up = BringUp::Spawn;
        opts.allow_multiple_spawns = true;
        opts.spawn_cooldown_min = 5.0;
        opts.waypoint_count = 0;
        opts.seats = (0..3)
            .map(|_| {
                let mut seat = TemplateSeat::new(mig.clone());
                seat.role = FlightRole::Independent;
                seat
            })
            .collect();
        let pack = generate_template(&opts).unwrap();
        let death = pack.find_by_name("DeathCount").unwrap();
        assert_eq!(death.property("Counter"), Some("3"));
        let death_id = death.index.unwrap();
        let events = entity_events(&pack);
        let hits = events
            .iter()
            .filter(|(t, tar)| *t == 13 && *tar == death_id)
            .count();
        assert_eq!(hits, 3);
        assert_repeat_spawn_graph(&pack);
        let zone_out = pack.find_by_name("Zone Out").unwrap();
        let mission_end = pack.find_by_name("MISSION END").unwrap();
        assert!(zone_out.targets.contains(&mission_end.index.unwrap()));
        assert!(!death.targets.contains(&mission_end.index.unwrap()));
    }

    #[test]
    fn spawn_oneshot_has_no_reset() {
        let mut opts = one_mig();
        opts.bring_up = BringUp::Spawn;
        opts.allow_multiple_spawns = false;
        let pack = generate_template(&opts).unwrap();
        let counter = pack.find_by_name("SpawnCount").unwrap();
        assert_eq!(counter.property("Counter"), Some("1"));
        assert_eq!(counter.property("Dropcount"), Some("0"));
        assert_eq!(
            pack.find_by_name("COOLDOWN").unwrap().property("Time"),
            Some("0")
        );
        assert!(pack.find_by_name("DeathCount").is_none());
        assert!(pack.find_by_name("Reset Counter").is_none());
        assert!(pack.find_by_name("Modifier Set Value").is_none());
        let zone_out = pack.find_by_name("Zone Out").unwrap();
        let cooldown = pack.find_by_name("COOLDOWN").unwrap();
        let mission_end = pack.find_by_name("MISSION END").unwrap();
        assert!(zone_out.targets.contains(&cooldown.index.unwrap()));
        assert!(zone_out.targets.contains(&mission_end.index.unwrap()));
    }

    #[test]
    fn flights_with_wingmen_cannot_spawn() {
        let mut opts = four_migs();
        opts.bring_up = BringUp::Spawn;
        let pack = generate_template(&opts).unwrap();
        assert_eq!(pack.count_block_type("MCU_Spawner"), 0);
        assert!(pack.find_by_name("Activate Units").is_some());
    }

    #[test]
    fn wingmen_target_link_the_flight_lead() {
        let pack = generate_template(&four_migs()).unwrap();
        let mut planes = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                planes.push((
                    e.property("LinkTrId").unwrap().parse::<i32>().unwrap(),
                    e.name().unwrap().to_string(),
                ));
            }
        });
        assert_eq!(planes.len(), 4);
        let mut entity_targets = std::collections::HashMap::new();
        pack.for_each(&mut |e| {
            if e.block_type == "MCU_TR_Entity" {
                entity_targets.insert(e.index.unwrap(), e.targets.clone());
            }
        });
        let lead_entity = planes[0].0;
        let mut wing_links = 0;
        for (eid, _) in planes.iter().skip(1) {
            let targets = entity_targets.get(eid).unwrap();
            assert_eq!(targets, &vec![lead_entity]);
            wing_links += 1;
        }
        assert_eq!(wing_links, 3);
        let lead_targets = entity_targets.get(&lead_entity).unwrap();
        assert!(lead_targets.is_empty());
    }

    #[test]
    fn cover_orders_the_lead_to_cover_another_flight() {
        let mig = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.seats = (0..8)
            .map(|i| {
                let mut seat = TemplateSeat::new(mig.clone());
                seat.role = match i {
                    0 | 4 => FlightRole::Lead,
                    1 | 2 | 3 => FlightRole::Follows(0),
                    _ => FlightRole::Follows(4),
                };
                seat
            })
            .collect();
        opts.seats[0].orders = vec![OrderSpec {
            kind: OrderKind::Cover,
            cover_lead: Some(4),
            ..OrderSpec::default()
        }];
        opts.waypoint_count = 0;
        let pack = generate_template(&opts).unwrap();
        let cover = pack.find_by_name("Cover").unwrap();
        assert_eq!(cover.property("CoverGroup"), Some("1"));
        assert_eq!(cover.objects.len(), 1);
        assert_eq!(cover.targets.len(), 1);
        assert_ne!(cover.objects[0], cover.targets[0]);
        let mut plane_entities = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                plane_entities.push(e.property("LinkTrId").unwrap().parse::<i32>().unwrap());
            }
        });
        assert_eq!(cover.objects[0], plane_entities[0]);
        assert_eq!(cover.targets[0], plane_entities[4]);
    }

    #[test]
    fn independent_units_can_spawn() {
        let mut opts = four_migs();
        for seat in &mut opts.seats {
            seat.role = FlightRole::Independent;
        }
        opts.bring_up = BringUp::Spawn;
        opts.allow_multiple_spawns = false;
        let pack = generate_template(&opts).unwrap();
        assert_eq!(pack.count_block_type("MCU_Spawner"), 1);
        let spawner = pack.find_by_name("Trigger Spawner").unwrap();
        assert_eq!(spawner.objects.len(), 4);
        pack.for_each(&mut |e| {
            if e.block_type == "MCU_TR_Entity" {
                assert!(
                    e.targets.is_empty(),
                    "independent units are not target-linked"
                );
            }
        });
    }

    #[test]
    fn units_sit_in_finger_four() {
        let pack = generate_template(&four_migs()).unwrap();
        let mut xz = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                xz.push(e.pos_xz().unwrap());
            }
        });
        assert_eq!(xz.len(), 4);
        let lead = xz
            .iter()
            .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap())
            .unwrap();
        assert!((lead.0 - ORIGIN_X).abs() < 1.0);
        assert!((lead.1 - ORIGIN_Z).abs() < 1.0);
    }

    #[test]
    fn air_formation_presets_match_export() {
        assert_eq!(AIR_FORMATIONS[0].id, AIR_V_FORM);
        assert_eq!(AIR_FORMATIONS[0].label, "V-Form");
        assert_eq!(
            formation_label(AIR_COLUMN_PAIRS, UnitKind::Plane),
            "Column - Pairs"
        );
        assert_eq!(
            formation_label(AIR_FLIGHTS_WEDGE, UnitKind::Plane),
            "Column - Flights wedge"
        );
        assert_eq!(
            formation_label(AIR_HEAVY_WEDGE, UnitKind::Plane),
            "Heavy - Wedge"
        );
        assert_eq!(editor_air_formation(0), AIR_V_FORM);
        assert_eq!(editor_air_formation(AIR_COLUMN_PAIRS), AIR_COLUMN_PAIRS);
        assert_eq!(editor_air_formation(20), AIR_FLIGHTS_WEDGE);
        assert_eq!(editor_air_formation(23), AIR_HEAVY_WEDGE);
        assert_eq!(editor_air_formation(26), AIR_COMBAT_BOX);
        assert_eq!(editor_air_formation(11), AIR_COMBAT_BOX);
        assert_eq!(
            formation_label(AIR_COMBAT_BOX, UnitKind::Plane),
            "Heavy - Combat box"
        );
        assert_eq!(
            formation_label(4, UnitKind::Vehicle),
            "On Road Column one-way"
        );
        assert_eq!(
            formation_label(18, UnitKind::Vehicle),
            "On Road Column two-way"
        );
        assert_eq!(formation_density(18, UnitKind::Vehicle), 1);
        assert_eq!(editor_ground_formation(4), 4);
        assert_eq!(editor_ground_formation(18), 18);
        assert_eq!(formation_label(26, UnitKind::Vehicle), "Panic Stop");
        assert_ne!(
            formation_label(AIR_COLUMN_PAIRS, UnitKind::Plane),
            formation_label(4, UnitKind::Vehicle)
        );
    }

    #[test]
    fn korea_role_sets_formation_and_density() {
        assert_eq!(air_formation_id(r"Planes\f51d.txt"), AIR_COLUMN_PAIRS);
        assert_eq!(air_formation_density(r"Planes\f51d.txt"), FORMATION_LOOSE);
        assert_eq!(air_formation_id(r"Planes\f84e.txt"), AIR_COLUMN_PAIRS);
        assert_eq!(air_formation_density(r"Planes\f84e.txt"), FORMATION_LOOSE);
        assert_eq!(air_formation_id(r"Planes\il10.txt"), AIR_FLIGHTS_WEDGE);
        assert_eq!(air_formation_density(r"Planes\il10.txt"), FORMATION_SAFE);
        // B-29 raids fly the combat box (26); other bombers keep Heavy - Wedge.
        assert_eq!(air_formation_id(r"Planes\b29.txt"), AIR_COMBAT_BOX);
        assert_eq!(air_formation_id(r"Planes\simpleb29.txt"), AIR_COMBAT_BOX);
        assert_eq!(air_formation_density(r"Planes\b29.txt"), FORMATION_SAFE);
        assert_eq!(air_formation_density(r"Planes\tu2.txt"), FORMATION_DENSE);
        assert_eq!(air_formation_id(r"Planes\tu2.txt"), AIR_HEAVY_WEDGE);

        let catalog = bundled_catalog();
        let il10 = catalog
            .iter()
            .find(|u| u.script.to_ascii_lowercase().contains("il10"))
            .expect("Il-10")
            .clone();
        let b29 = catalog
            .iter()
            .find(|u| {
                let script = u.script.to_ascii_lowercase();
                script.contains("\\b29.txt") || script.contains("/b29.txt")
            })
            .expect("B-29")
            .clone();

        let mut attack = TemplateOptions::default();
        attack.seats = vec![TemplateSeat::new(il10)];
        attack.waypoint_count = 0;
        attack.seats[0].orders = vec![OrderSpec::for_unit(&attack.seats[0].unit)];
        assert_eq!(attack.seats[0].orders[0].formation_type, AIR_FLIGHTS_WEDGE);
        let attack_pack = generate_template(&attack).unwrap();
        let attack_form = attack_pack.find_by_name("Formation").unwrap();
        assert_eq!(attack_form.property("FormationType"), Some("5"));
        assert_eq!(attack_form.property("FormationDensity"), Some("1"));
        assert!(!attack_form.objects.is_empty());

        let mut heavy = TemplateOptions::default();
        heavy.waypoint_count = 0;
        let mut seat = TemplateSeat::new(b29);
        seat.orders = vec![OrderSpec::for_unit(&seat.unit)];
        assert_eq!(seat.orders[0].formation_type, AIR_COMBAT_BOX);
        heavy.seats = vec![seat];
        let heavy_pack = generate_template(&heavy).unwrap();
        let heavy_form = heavy_pack.find_by_name("Formation").unwrap();
        assert_eq!(heavy_form.property("FormationType"), Some("26"));
        assert_eq!(heavy_form.property("FormationDensity"), Some("1"));
    }

    #[test]
    fn inverted_vee_matches_finger_four() {
        for i in 0..8 {
            assert_eq!(
                place_offset(PlaceLayout::InvertedVee, i, 4, 150.0),
                finger_four_offset(i, 150.0)
            );
        }
    }

    #[test]
    fn combat_box_defaults_to_one_box_of_sixteen() {
        assert_eq!(PlaceLayout::CombatBox.default_per_group(), 16);
        assert_eq!(PlaceLayout::CombatBox.max_per_group(), 16);
        assert_eq!(PlaceLayout::InvertedVee.max_per_group(), 8);
        assert_eq!(PlaceLayout::InvertedVee.default_per_group(), 4);
        assert_eq!(
            PlaceLayout::ALL
                .iter()
                .filter(|l| **l == PlaceLayout::CombatBox)
                .count(),
            1
        );
    }

    #[test]
    fn combat_box_six_are_distinct_with_lead_forward() {
        let spacing = 150.0;
        let mut pts = Vec::new();
        for i in 0..6 {
            pts.push(place_offset(PlaceLayout::CombatBox, i, 6, spacing));
        }
        for i in 0..6 {
            for j in (i + 1)..6 {
                assert_ne!(pts[i], pts[j], "seats {i} and {j} overlap");
            }
        }
        let lead = pts[0];
        assert!((lead.0).abs() < 1e-9 && (lead.1).abs() < 1e-9);
        for &(x, _) in &pts[1..] {
            assert!(x < lead.0, "wingmen must sit behind the lead");
        }
        let second = place_offset(PlaceLayout::CombatBox, 6, 6, spacing);
        assert_ne!(second, lead);
        assert!(second.0 < lead.0);
    }

    #[test]
    fn combat_box_groups_form_the_black_thursday_diamond() {
        for (box_n, &(fwd, right)) in BLACK_THURSDAY_BOXES.iter().enumerate() {
            let lead = place_offset(PlaceLayout::CombatBox, box_n * 16, 16, 150.0);
            assert!((lead.0 - fwd).abs() < 0.5 && (lead.1 - right).abs() < 0.5, "box {box_n}");
            // A wingman sits in its slot around its own box lead.
            let wing = place_offset(PlaceLayout::CombatBox, box_n * 16 + 5, 16, 150.0);
            let (sf, sr, _) = BLACK_THURSDAY_BOX[5];
            assert!((wing.0 - lead.0 - sf).abs() < 0.5 && (wing.1 - lead.1 - sr).abs() < 0.5);
        }
        // Left box left of the lead, right box right, slot box last.
        let x = |g: usize| place_offset(PlaceLayout::CombatBox, g * 16, 16, 150.0);
        assert!(x(1).1 < 0.0 && x(2).1 > 0.0);
        assert!(x(3).0 < x(1).0 && x(3).0 < x(2).0);
    }

    fn plane_points(pack: &Il2Entity) -> Vec<(String, f64, f64, f64)> {
        let mut out = Vec::new();
        pack.for_each(&mut |e| {
            if matches!(e.block_type.as_str(), "Plane" | "Vehicle") {
                let f = |k: &str| e.property(k).unwrap().parse::<f64>().unwrap();
                out.push((e.name().unwrap().to_string(), f("XPos"), f("YPos"), f("ZPos")));
            }
        });
        out
    }

    fn same_points(a: &[(String, f64, f64, f64)], b: &[(String, f64, f64, f64)]) {
        assert_eq!(a.len(), b.len());
        for (p, q) in a.iter().zip(b) {
            assert!(
                (p.1 - q.1).abs() < 0.05 && (p.2 - q.2).abs() < 0.05 && (p.3 - q.3).abs() < 0.05,
                "{} moved: {p:?} → {q:?}",
                p.0
            );
        }
    }

    #[test]
    fn hand_placed_ground_units_load_back_where_they_were() {
        let truck = bundled_catalog()
            .into_iter()
            .find(|u| u.kind == UnitKind::Vehicle)
            .expect("a vehicle");
        let mut opts = TemplateOptions::default();
        opts.place_layout = PlaceLayout::Column;
        opts.per_group = 4;
        opts.waypoint_count = 0;
        opts.seats = (0..4).map(|_| TemplateSeat::new(truck.clone())).collect();
        // Standard: loads back as Column, nothing moved.
        let pack = generate_template(&opts).unwrap();
        let loaded = load_template(&pack, &bundled_catalog()).unwrap();
        assert_eq!(loaded.options.place_layout, PlaceLayout::Column);
        assert_eq!(moved_seat_count(&loaded.options.seats), 0);
        // Two dragged off the column for some variety.
        opts.seats[1].custom_place = Some((-90.0, 240.0));
        opts.seats[3].custom_place = Some((35.0, -410.0));
        let pack = generate_template(&opts).unwrap();
        let before = plane_points(&pack);
        let (_, x, _, z) = &before[1];
        assert!((x - (ORIGIN_X - 90.0)).abs() < 0.01 && (z - (ORIGIN_Z + 240.0)).abs() < 0.01);
        let loaded = load_template(&pack, &bundled_catalog()).unwrap();
        assert!(
            loaded.warnings.iter().any(|w| w.starts_with("Non-standard placement")),
            "{:?}",
            loaded.warnings
        );
        assert_eq!(moved_seat_count(&loaded.options.seats), 4);
        let again = generate_template(&loaded.options).unwrap();
        same_points(&before, &plane_points(&again));
    }

    #[test]
    fn a_hand_placed_strike_wingman_loads_back_where_it_was() {
        let il10 = bundled_catalog()
            .into_iter()
            .find(|u| crate::model_spec::script_id(&u.script) == "il10")
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.per_group = 4;
        append_seat(&mut opts.seats, il10.clone(), 4);
        opts.seats[0].role = FlightRole::Lead;
        for _ in 1..4 {
            append_seat(&mut opts.seats, il10.clone(), 4);
        }
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 8_000.0).unwrap();
        // Wingman 3 pulled out wide; the flight still turns toward its IP.
        opts.seats[2].custom_place = Some((-300.0, -600.0));
        let pack = generate_template(&opts).unwrap();
        let before = plane_points(&pack);
        let loaded = load_template(&pack, &bundled_catalog()).unwrap();
        assert!(loaded.warnings.iter().any(|w| w.starts_with("Non-standard placement")));
        let again = generate_template(&loaded.options).unwrap();
        same_points(&before, &plane_points(&again));
    }

    #[test]
    fn a_turned_strike_flight_loads_back_as_its_layout() {
        // A B-29 box placed in Combat Box and turned toward its IP.
        let b29 = bundled_catalog()
            .into_iter()
            .find(|u| crate::model_spec::script_id(&u.script) == "simpleb29")
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.place_layout = PlaceLayout::CombatBox;
        opts.per_group = 16;
        append_seat(&mut opts.seats, b29.clone(), 16);
        opts.seats[0].role = FlightRole::Lead;
        for _ in 1..16 {
            append_seat(&mut opts.seats, b29.clone(), 16);
        }
        assert!(opts.seats[1..].iter().all(|s| s.role == FlightRole::Follows(0)));
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 8_000.0).unwrap();
        let pack = generate_template(&opts).unwrap();
        let loaded = load_template(&pack, &bundled_catalog()).unwrap();
        assert_eq!(loaded.options.place_layout, PlaceLayout::CombatBox);
        assert_eq!(loaded.options.per_group, 16);
        assert!(
            !loaded.warnings.iter().any(|w| w.contains("Non-standard placement")),
            "{:?}",
            loaded.warnings
        );
        assert!(
            loaded
                .options
                .seats
                .iter()
                .all(|s| (s.altitude - HEAVY_STRIKE_ALTITUDE_M).abs() < 0.5),
            "box steps taken back off the loaded heights"
        );

        // Scatter the wingmen: the load says so instead of guessing quietly.
        let mut scrambled = pack.clone();
        let mut k = 0.0;
        scrambled.for_each_mut(&mut |e| {
            if e.block_type == "Plane" && e.property("NumberInFormation") != Some("0") {
                k += 1.0;
                let x: f64 = e.property("XPos").unwrap().parse().unwrap();
                e.set_property("XPos", format!("{:.3}", x + 400.0 * k));
            }
        });
        let loaded = load_template(&scrambled, &bundled_catalog()).unwrap();
        assert!(
            loaded.warnings.iter().any(|w| w.contains("Non-standard placement")),
            "{:?}",
            loaded.warnings
        );
    }

    #[test]
    fn a_goto_can_fly_its_own_speed_and_it_loads_back() {
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        opts.waypoint_speed = 320.0;
        let b29 = bundled_catalog()
            .into_iter()
            .find(|u| crate::model_spec::script_id(&u.script) == "simpleb29")
            .unwrap();
        opts.seats = vec![TemplateSeat::new(b29)];
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 8_000.0).unwrap();
        let ip = opts.seats[0]
            .orders
            .iter()
            .position(|o| o.kind == OrderKind::GotoWaypoint)
            .unwrap();
        opts.seats[0].orders[ip].wp_speed_kmh = Some(280.0);
        let ip_wp = opts.seats[0].orders[ip].waypoint;
        let pack = generate_template(&opts).unwrap();
        let mut speeds = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "MCU_Waypoint" {
                speeds.push((e.name().unwrap().to_string(), e.property("Speed").unwrap().to_string()));
            }
        });
        for (name, speed) in &speeds {
            let want = if *name == format!("WP {ip_wp}") { "280" } else { "320" };
            assert_eq!(speed, want, "{name}");
        }
        let detail = order_chip_detail(&opts.seats[0].orders[ip], UnitKind::Plane);
        assert!(detail.contains("280 km/h"), "{detail}");
        let loaded = load_template(&pack, &bundled_catalog()).unwrap();
        assert!((loaded.options.waypoint_speed - 320.0).abs() < 0.5);
        let hops: Vec<Option<f32>> = loaded.options.seats[0]
            .orders
            .iter()
            .filter(|o| o.kind == OrderKind::GotoWaypoint)
            .map(|o| o.wp_speed_kmh)
            .collect();
        assert_eq!(hops.iter().filter(|h| **h == Some(280.0)).count(), 1, "{hops:?}");
        assert_eq!(hops.iter().filter(|h| h.is_none()).count(), hops.len() - 1);
    }

    #[test]
    fn a_repeated_slot_in_a_sixteen_ship_box_is_renumbered() {
        // Erik's B29_VirginGroup: the 16th wingman carried slot 8, so it was
        // written as a second "Red 19" with Red 19's tail code, and slot 15
        // was never used.
        let b29 = bundled_catalog()
            .into_iter()
            .find(|u| crate::model_spec::script_id(&u.script) == "simpleb29")
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.place_layout = PlaceLayout::CombatBox;
        opts.per_group = PlaceLayout::CombatBox.default_per_group();
        opts.waypoint_count = 0;
        append_seat(&mut opts.seats, b29.clone(), 16);
        opts.seats[0].role = FlightRole::Lead;
        for _ in 1..16 {
            append_seat(&mut opts.seats, b29.clone(), 16);
        }
        assert!(
            opts.seats[1..]
                .iter()
                .all(|s| s.role == FlightRole::Follows(0))
        );
        for seat in &mut opts.seats {
            seat.altitude = 8_000.0;
            seat.start_type = PlaneStart::Air.as_i32();
        }
        opts.seats[15].number_in_formation = 8;
        let pack = generate_template(&opts).unwrap();
        let mut slots = Vec::new();
        let mut names = std::collections::HashSet::new();
        let mut codes = std::collections::HashSet::new();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                let n: usize = e.property("NumberInFormation").unwrap().parse().unwrap();
                slots.push(n);
                assert!(names.insert(e.name().unwrap().to_string()), "repeated name");
                assert!(
                    codes.insert(e.property("TCode").unwrap().to_string()),
                    "repeated TCode"
                );
                // The slot is the place the layout put it.
                let (x, z) = e.pos_xz().unwrap();
                let (fwd, right, _) = BLACK_THURSDAY_BOX[n];
                assert!(
                    (x - (ORIGIN_X + fwd)).abs() < 1.0 && (z - (ORIGIN_Z + right)).abs() < 1.0,
                    "slot {n} at ({x}, {z})"
                );
            }
        });
        assert_eq!(slots, (0..16).collect::<Vec<_>>());
    }

    #[test]
    fn a_file_with_a_repeated_slot_loads_as_its_combat_box() {
        // Erik's B29_VirginGroup (2026-12-14), written before the fix: the
        // 16th B-29 is a second "Red 19" in slot 8, which also kept the file
        // from loading back as Combat Box.
        let text = include_str!("../TemplateExamples/BomberMissions/B29_RepeatedSlot.Group");
        let root = crate::parser::parse_group_file(text).unwrap();
        let loaded = load_template(&root, &bundled_catalog()).unwrap();
        assert_eq!(loaded.options.place_layout, PlaceLayout::CombatBox);
        assert_eq!(loaded.options.per_group, 16);
        assert!(
            loaded
                .warnings
                .iter()
                .any(|w| w.contains("same formation number"))
        );
        let pack = generate_template(&loaded.options).unwrap();
        let mut planes = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                planes.push((
                    e.name().unwrap().to_string(),
                    e.property("NumberInFormation").unwrap().to_string(),
                ));
            }
        });
        let want: Vec<(String, String)> = (0..16)
            .map(|n| (format!("Red {}", 11 + n), n.to_string()))
            .collect();
        assert_eq!(planes, want);
    }

    #[test]
    fn renumbering_follows_seat_order_for_each_lead() {
        let b29 = bundled_catalog()
            .into_iter()
            .find(|u| crate::model_spec::script_id(&u.script) == "simpleb29")
            .unwrap();
        let mut seats: Vec<TemplateSeat> = (0..6).map(|_| TemplateSeat::new(b29.clone())).collect();
        seats[0].role = FlightRole::Lead;
        seats[1].role = FlightRole::Follows(0);
        seats[2].role = FlightRole::Follows(0);
        seats[3].role = FlightRole::Lead;
        seats[4].role = FlightRole::Follows(3);
        seats[5].role = FlightRole::Follows(0);
        for (i, n) in [5, 2, 2, 7, 1, 1].into_iter().enumerate() {
            seats[i].number_in_formation = n;
        }
        renumber_flights(&mut seats);
        let got: Vec<i32> = seats.iter().map(|s| s.number_in_formation).collect();
        assert_eq!(got, vec![0, 1, 2, 0, 1, 3]);
    }

    #[test]
    fn units_sit_in_combat_box() {
        // Sixteen seats, Combat Box: the developers' Black Thursday box,
        // diamonds stepped in height, and the box loads back as Combat Box
        // without the steps doubling.
        let b29 = bundled_catalog()
            .into_iter()
            .find(|u| crate::model_spec::script_id(&u.script) == "simpleb29")
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.place_layout = PlaceLayout::CombatBox;
        opts.per_group = PlaceLayout::CombatBox.default_per_group();
        opts.waypoint_count = 0;
        for _ in 0..16 {
            append_seat(&mut opts.seats, b29.clone(), 16);
        }
        for seat in &mut opts.seats {
            seat.altitude = 7_000.0;
            seat.start_type = PlaneStart::Air.as_i32();
        }
        let pack = generate_template(&opts).unwrap();
        let mut planes = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                planes.push(e.clone());
            }
        });
        assert_eq!(planes.len(), 16);
        assert_eq!(opts.per_group, 16);
        for p in &planes {
            let n: usize = p.property("NumberInFormation").unwrap().parse().unwrap();
            let (x, z) = p.pos_xz().unwrap();
            let y: f64 = p.property("YPos").unwrap().parse().unwrap();
            let (fwd, right, up) = BLACK_THURSDAY_BOX[n];
            assert!(
                (x - (ORIGIN_X + fwd)).abs() < 1.0 && (z - (ORIGIN_Z + right)).abs() < 1.0,
                "seat {n} at ({x}, {z})"
            );
            assert!((y - (7_000.0 + up)).abs() < 0.5, "seat {n} height {y}");
        }
        let loaded = load_template(&pack, &bundled_catalog()).unwrap();
        assert_eq!(loaded.options.place_layout, PlaceLayout::CombatBox);
        assert_eq!(loaded.options.per_group, 16);
        assert!(
            loaded
                .options
                .seats
                .iter()
                .all(|s| (s.altitude - 7_000.0).abs() < 0.5),
            "loaded heights are the flight height, not the stepped placement"
        );
    }

    #[test]
    fn attack_writes_attack_target_links() {
        let mig = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        let mut a = TemplateSeat::new(mig.clone());
        let mut b = TemplateSeat::new(mig);
        b.country = 601;
        a.orders = vec![OrderSpec {
            kind: OrderKind::Attack,
            attack_seat: Some(1),
            attack_group: true,
            priority: 1,
            ..OrderSpec::default()
        }];
        opts.seats = vec![a, b];
        let pack = generate_template(&opts).unwrap();
        let attack = pack.find_by_name("Attack").unwrap();
        assert_eq!(attack.block_type, "MCU_CMD_AttackTarget");
        assert_eq!(attack.property("AttackGroup"), Some("1"));
        assert_eq!(attack.property("Priority"), Some("1"));
        assert_eq!(attack.objects.len(), 1);
        assert_eq!(attack.targets.len(), 1);
        assert_ne!(attack.objects[0], attack.targets[0]);
        let text = serialize_group(&pack);
        assert!(text.contains("MCU_CMD_AttackTarget"));
        assert!(!text.contains("MCU_CMD_Attack\n") && !text.contains("MCU_CMD_Attack {"));
        let mut countries = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                countries.push(e.property("Country").unwrap().to_string());
            }
        });
        assert_eq!(countries, vec!["501".to_string(), "601".to_string()]);
    }

    #[test]
    fn shared_attack_area_uses_one_mcu_for_several_units() {
        let vehicle = catalog_vehicle();
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        let mut a = TemplateSeat::new(vehicle.clone());
        let b = TemplateSeat::new(vehicle.clone());
        let c = TemplateSeat::new(vehicle);
        a.orders = vec![OrderSpec {
            kind: OrderKind::AttackArea,
            attack_ground: true,
            attack_air: false,
            shared_with: vec![1, 2],
            ..OrderSpec::default()
        }];
        opts.seats = vec![a, b, c];
        let pack = generate_template(&opts).unwrap();
        assert_eq!(pack.count_block_type("MCU_CMD_AttackArea"), 1);
        let area = pack.find_by_name("AttackArea").unwrap();
        assert_eq!(area.objects.len(), 3);
        let mut entities = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "MCU_TR_Entity" {
                entities.push(e.index.unwrap());
            }
        });
        for id in &area.objects {
            assert!(
                entities.contains(id),
                "AttackArea object {id} should be a unit entity"
            );
        }
    }

    #[test]
    fn goto_waypoint_pulses_wp_without_cmd() {
        let mut opts = one_mig();
        opts.waypoint_count = 2;
        opts.seats[0].orders = vec![OrderSpec {
            kind: OrderKind::GotoWaypoint,
            waypoint: 2,
            ..OrderSpec::default()
        }];
        let pack = generate_template(&opts).unwrap();
        assert!(pack.find_by_name("Attack").is_none());
        let wp1 = pack.find_by_name("WP 1").unwrap();
        let wp2 = pack.find_by_name("WP 2").unwrap();
        let goto = pack.find_by_name("Goto WP 2").unwrap();
        assert_eq!(goto.block_type, "MCU_Timer");
        assert!(goto.targets.contains(&wp2.index.unwrap()));
        assert!(!goto.targets.contains(&wp1.index.unwrap()));
        let after = pack.find_by_name("AFTER BRING UP").unwrap();
        assert!(after.targets.contains(&goto.index.unwrap()));
        assert_eq!(wp2.objects.len(), 1);
        assert!(wp1.objects.is_empty());
        assert_eq!(pack.count_block_type("MCU_CMD_AttackTarget"), 0);
    }

    #[test]
    fn timer_order_pauses_the_chain() {
        let mut opts = one_mig();
        opts.waypoint_count = 0;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::Formation,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::Timer,
                time_s: 12.0,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                attack_air: true,
                attack_ground: false,
                attack_g_targets: false,
                ..OrderSpec::default()
            },
        ];
        let pack = generate_template(&opts).unwrap();
        let pause = pack.find_by_name("Timer 1").unwrap();
        assert_eq!(pause.block_type, "MCU_Timer");
        assert_eq!(pause.property("Time"), Some("12"));
        let form = pack.find_by_name("Formation 1").unwrap();
        let area = pack.find_by_name("AttackArea 1").unwrap();
        assert!(form.targets.contains(&pause.index.unwrap()));
        assert!(pause.targets.contains(&area.index.unwrap()));
        assert_eq!(pack.count_block_type("MCU_CMD_AttackArea"), 1);
    }

    #[test]
    fn attack_area_writes_exclusive_target_mode_and_priority() {
        let mut opts = one_mig();
        opts.waypoint_count = 0;
        opts.seats[0].orders = vec![OrderSpec {
            kind: OrderKind::AttackArea,
            attack_air: false,
            attack_ground: false,
            attack_g_targets: true,
            priority: 2,
            ..OrderSpec::default()
        }];
        let pack = generate_template(&opts).unwrap();
        let area = pack.find_by_name("AttackArea").unwrap();
        assert_eq!(area.property("AttackAir"), Some("0"));
        assert_eq!(area.property("AttackGround"), Some("0"));
        assert_eq!(area.property("AttackGTargets"), Some("1"));
        assert_eq!(area.property("Priority"), Some("2"));
    }

    #[test]
    fn cover_and_force_complete_use_order_priority() {
        let mig = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        let mut a = TemplateSeat::new(mig.clone());
        let b = TemplateSeat::new(mig);
        a.orders = vec![
            OrderSpec {
                kind: OrderKind::Cover,
                cover_lead: Some(1),
                priority: 0,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::ForceComplete,
                priority: 1,
                ..OrderSpec::default()
            },
        ];
        opts.seats = vec![a, b];
        let pack = generate_template(&opts).unwrap();
        let cover = pack.find_by_name("Cover").unwrap();
        assert_eq!(cover.property("Priority"), Some("0"));
        let force = pack
            .find_by_name("Force Complete")
            .expect("seat Force Complete MCU");
        assert_eq!(force.property("Priority"), Some("1"));
    }

    #[test]
    fn order_chip_detail_summarizes_attack_area() {
        let mut order = OrderSpec {
            kind: OrderKind::AttackArea,
            attack_air: false,
            attack_ground: true,
            attack_g_targets: false,
            attack_area: 1000.0,
            time_s: 600.0,
            priority: 1,
            ..OrderSpec::default()
        };
        let text = order_chip_detail(&order, UnitKind::Plane);
        assert!(text.contains("Ground"), "{text}");
        assert!(text.contains("1km") || text.contains("1000"), "{text}");
        assert!(text.contains("Medium"), "{text}");
        order.kind = OrderKind::Timer;
        order.time_s = 12.0;
        assert_eq!(order_chip_detail(&order, UnitKind::Plane), "12s");
        order.kind = OrderKind::GotoWaypoint;
        order.waypoint = 2;
        order.altitude = 0.0;
        order.priority = 2;
        assert_eq!(order_chip_detail(&order, UnitKind::Plane), "WP 2 · High");
    }

    fn catalog_plane(script_part: &str) -> CatalogUnit {
        builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains(script_part))
            .expect("plane in builtin catalog")
    }

    fn catalog_script(script_part: &str) -> CatalogUnit {
        bundled_catalog()
            .into_iter()
            .find(|u| u.script.to_ascii_lowercase().contains(script_part))
            .expect("unit in bundled catalog")
    }

    #[test]
    fn airstart_defaults_to_1500_for_every_aircraft() {
        for script in ["mig15bis", "f86a5", "f51d", "b29", "il10"] {
            let mut seat = TemplateSeat::new(catalog_script(script));
            seat.altitude = 0.0;
            seat.start_type = PlaneStart::Running.as_i32();
            apply_plane_start(&mut seat, PlaneStart::Air);
            assert_eq!(seat.altitude, AIR_START_ALTITUDE_M, "{script}");
            assert_eq!(seat.start_type, PlaneStart::Air.as_i32(), "{script}");
        }
    }

    #[test]
    fn airstart_keeps_an_existing_height() {
        let mut seat = TemplateSeat::new(catalog_plane("mig15bis"));
        seat.altitude = 2200.0;
        seat.start_type = PlaneStart::Air.as_i32();
        apply_plane_start(&mut seat, PlaneStart::Air);
        assert_eq!(seat.altitude, 2200.0);
        assert_eq!(seat.start_type, PlaneStart::Air.as_i32());
    }

    #[test]
    fn ground_start_clears_altitude() {
        let mut seat = TemplateSeat::new(catalog_plane("f86a5"));
        seat.altitude = AIR_START_ALTITUDE_M;
        apply_plane_start(&mut seat, PlaneStart::Cold);
        assert_eq!(seat.altitude, 0.0);
        assert_eq!(seat.start_type, PlaneStart::Cold.as_i32());
    }

    #[test]
    fn plane_start_leaves_ground_units_alone() {
        let mut seat = TemplateSeat::new(catalog_vehicle());
        let start = seat.start_type;
        apply_plane_start(&mut seat, PlaneStart::Air);
        assert_eq!(seat.altitude, 0.0);
        assert_eq!(seat.start_type, start);
    }

    #[test]
    fn per_seat_altitude_and_formation_index() {
        let mut opts = four_migs();
        opts.seats[0].altitude = 1200.0;
        opts.seats[1].altitude = 1250.0;
        opts.seats[2].altitude = 1180.0;
        opts.seats[3].altitude = 1210.0;
        opts.seats[2].number_in_formation = 2;
        let pack = generate_template(&opts).unwrap();
        let mut planes = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                planes.push((
                    e.property("YPos").unwrap().to_string(),
                    e.property("NumberInFormation").unwrap().to_string(),
                ));
            }
        });
        assert_eq!(planes[0].0, "1200.000");
        assert_eq!(planes[1].0, "1250.000");
        assert_eq!(planes[0].1, "0");
        assert_eq!(planes[2].1, "2");
    }

    #[test]
    fn ground_units_have_no_altitude() {
        let cat = bundled_catalog();
        let vehicle = cat
            .iter()
            .find(|u| u.kind == UnitKind::Vehicle)
            .cloned()
            .expect("vehicle in catalog");
        let mut opts = TemplateOptions::default();
        opts.place_layout = PlaceLayout::Column;
        opts.per_group = 1;
        opts.waypoint_count = 0;
        let mut seat = TemplateSeat::new(vehicle);
        seat.altitude = 999.0;
        opts.seats = vec![seat];
        let pack = generate_template(&opts).unwrap();
        pack.for_each(&mut |e| {
            if e.block_type == "Vehicle" {
                let y: f64 = e.property("YPos").unwrap().parse().unwrap();
                assert!(y.abs() < 0.01, "ground YPos should be 0, got {y}");
            }
        });
    }

    fn catalog_vehicle() -> CatalogUnit {
        bundled_catalog()
            .into_iter()
            .find(|u| u.kind == UnitKind::Vehicle)
            .expect("vehicle in catalog")
    }

    #[test]
    fn ground_vehicles_omit_plane_only_keys() {
        let vehicle = catalog_vehicle();
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        opts.seats = (0..3)
            .map(|i| {
                let mut seat = TemplateSeat::new(vehicle.clone());
                seat.role = if i == 0 {
                    FlightRole::Lead
                } else {
                    FlightRole::Follows(0)
                };
                seat.number_in_formation = i as i32;
                if i == 0 {
                    seat.orders = vec![OrderSpec {
                        kind: OrderKind::Formation,
                        formation_type: 18,
                        ..OrderSpec::default()
                    }];
                }
                seat
            })
            .collect();
        let pack = generate_template(&opts).unwrap();
        assert_eq!(pack.count_block_type("Vehicle"), 3);
        assert_eq!(pack.count_block_type("MCU_TR_Entity"), 3);
        let mut numbers = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "Vehicle" {
                assert!(
                    e.property("AiRTBDecision").is_none(),
                    "vehicles must not write AiRTBDecision"
                );
                assert!(
                    e.property("StartType").is_none(),
                    "vehicles must not write StartType"
                );
                assert_eq!(e.property("PinToTerrain"), Some("1"));
                numbers.push(e.property("NumberInFormation").unwrap().to_string());
            }
        });
        assert_eq!(numbers, vec!["0", "1", "2"]);
        let text = serialize_group(&pack);
        assert!(!text.contains("AiRTBDecision"));
        assert!(!text.contains("StartType"));
        let formation = pack.find_by_name("Formation").unwrap();
        assert_eq!(formation.property("FormationType"), Some("18"));
        assert_eq!(formation.property("FormationDensity"), Some("1"));
        let activate = pack.find_by_name("Activate Units").unwrap();
        assert_eq!(activate.objects.len(), 3);
    }

    #[test]
    fn reference_vehicle_column_has_no_plane_keys() {
        let root = parse_il2_document(include_str!(
            "../TemplateExamples/Simple Vehicle Formation 2 way column.Group"
        ))
        .unwrap();
        let mut vehicles = 0;
        root.for_each(&mut |e| {
            if e.block_type == "Vehicle" {
                vehicles += 1;
                assert!(e.property("AiRTBDecision").is_none());
                assert!(e.property("StartType").is_none());
                assert_eq!(e.property("PinToTerrain"), Some("1"));
            }
        });
        assert_eq!(vehicles, 5);
        let form = root.find_by_name("Command Formation").unwrap();
        assert_eq!(form.property("FormationType"), Some("18"));
        assert_eq!(form.property("FormationDensity"), Some("1"));
    }

    #[test]
    fn append_seat_follows_lead_and_numbers_formation() {
        let vehicle = catalog_vehicle();
        let mut seats = Vec::new();
        append_seat(&mut seats, vehicle.clone(), 4);
        seats[0].role = FlightRole::Lead;
        append_seat(&mut seats, vehicle.clone(), 4);
        append_seat(&mut seats, vehicle, 4);
        assert_eq!(seats[0].role, FlightRole::Lead);
        assert_eq!(seats[1].role, FlightRole::Follows(0));
        assert_eq!(seats[2].role, FlightRole::Follows(0));
        assert_eq!(seats[0].number_in_formation, 0);
        assert_eq!(seats[1].number_in_formation, 1);
        assert_eq!(seats[2].number_in_formation, 2);
    }

    #[test]
    fn copy_seat_attributes_clones_flags_not_role() {
        let vehicle = catalog_vehicle();
        let mut seats = vec![
            TemplateSeat::new(vehicle.clone()),
            TemplateSeat::new(vehicle),
        ];
        seats[0].role = FlightRole::Lead;
        seats[0].country = 601;
        seats[0].skill = 4;
        seats[0].vulnerable = false;
        seats[1].role = FlightRole::Follows(0);
        seats[1].country = 501;
        copy_seat_attributes(&mut seats, 0);
        assert_eq!(seats[1].country, 601);
        assert_eq!(seats[1].skill, 4);
        assert!(!seats[1].vulnerable);
        assert_eq!(seats[1].role, FlightRole::Follows(0));
        assert_eq!(seats[0].role, FlightRole::Lead);
    }

    #[test]
    fn copy_seat_attributes_caps_altitude_at_each_ceiling() {
        let mut seats = vec![
            TemplateSeat::new(catalog_plane("f86a5")),
            TemplateSeat::new(catalog_script("il10")),
            TemplateSeat::new(catalog_plane("mig15bis")),
        ];
        seats[0].altitude = 12_000.0;
        copy_seat_attributes(&mut seats, 0);
        assert_eq!(seats[1].altitude, 6950.0, "IL-10 capped at its ceiling");
        assert_eq!(seats[2].altitude, 12_000.0, "MiG ceiling is above 12000 m");
        assert_eq!(seats[1].start_type, PlaneStart::Air.as_i32());
    }

    #[test]
    fn copy_and_append_inherit_payload_mods_on_same_type() {
        let mig = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let sabre = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("f86a5"))
            .unwrap();
        let mut seats = vec![
            TemplateSeat::new(mig.clone()),
            TemplateSeat::new(mig.clone()),
            TemplateSeat::new(sabre.clone()),
        ];
        seats[0].payload_id = 2;
        seats[0].mod_mask = "11".into();
        seats[0].country = 601;
        copy_seat_attributes(&mut seats, 0);
        assert_eq!(seats[1].payload_id, 2);
        assert_eq!(seats[1].mod_mask, "11");
        assert_eq!(seats[1].country, 601);
        assert_eq!(seats[2].payload_id, 0, "different type keeps its payload");
        assert_eq!(seats[2].mod_mask, "1");
        assert_eq!(seats[2].country, 601);

        append_seat(&mut seats, mig, 4);
        let last = seats.last().unwrap();
        assert_eq!(last.payload_id, 2);
        assert_eq!(last.mod_mask, "11");
        append_seat(&mut seats, sabre, 4);
        let last = seats.last().unwrap();
        assert_eq!(last.payload_id, 0);
        assert_eq!(last.mod_mask, "1");
    }

    #[test]
    fn generated_plane_writes_payload_and_mod_mask() {
        let mig = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        let mut seat = TemplateSeat::new(mig);
        seat.payload_id = 2;
        seat.mod_mask = "10101".into();
        opts.seats = vec![seat];
        let pack = generate_template(&opts).unwrap();
        let mut seen = false;
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                assert_eq!(e.property("PayloadId"), Some("2"));
                assert_eq!(e.property("ModMask"), Some("10101"));
                seen = true;
            }
        });
        assert!(seen);
        let text = crate::serialize::serialize_group(&pack);
        assert!(text.contains("PayloadId = 2;"));
        assert!(text.contains("ModMask = 10101;"));
    }

    #[test]
    fn move_seat_swaps_and_remaps_follows() {
        let vehicle = catalog_vehicle();
        let mut seats = Vec::new();
        append_seat(&mut seats, vehicle.clone(), 4);
        seats[0].role = FlightRole::Lead;
        append_seat(&mut seats, vehicle.clone(), 4);
        append_seat(&mut seats, vehicle, 4);
        seats[0].orders.push(OrderSpec {
            kind: OrderKind::Attack,
            attack_seat: Some(1),
            shared_with: vec![2],
            ..OrderSpec::default()
        });
        let dest = move_seat(&mut seats, 0, 1).unwrap();
        assert_eq!(dest, 1);
        assert_eq!(seats[1].role, FlightRole::Lead);
        assert_eq!(seats[0].role, FlightRole::Follows(1));
        assert_eq!(seats[2].role, FlightRole::Follows(1));
        assert_eq!(seats[1].orders[0].attack_seat, Some(0));
        assert_eq!(seats[1].orders[0].shared_with, vec![2]);
    }

    #[test]
    fn for_unit_sets_attack_area_from_mg_range() {
        let mut unit = catalog_vehicle();
        unit.script = "fixedobjects\\squad-mg-1950-dprk.txt".into();
        let spec = OrderSpec::for_unit(&unit);
        assert_eq!(spec.kind, OrderKind::AttackArea);
        assert!((spec.attack_area - 1000.0).abs() < 0.5);
        let mut seats = vec![TemplateSeat::new(unit)];
        seats[0].orders.push(OrderSpec::for_kind(UnitKind::Vehicle));
        assert!((seats[0].orders[0].attack_area - 3000.0).abs() < 0.5);
        apply_suggested_attack_area(&mut seats, 0, 0);
        assert!((seats[0].orders[0].attack_area - 1000.0).abs() < 0.5);
    }

    #[test]
    fn rtb_on_zone_out_is_optional_and_per_coalition() {
        let mig = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let mut east = TemplateSeat::new(mig.clone());
        east.country = 501;
        east.orders = vec![OrderSpec {
            kind: OrderKind::RtbOnZoneOut,
            ..OrderSpec::default()
        }];
        let mut west = TemplateSeat::new(mig);
        west.country = 601;
        west.orders = vec![OrderSpec {
            kind: OrderKind::RtbOnZoneOut,
            ..OrderSpec::default()
        }];
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        opts.seats = vec![east, west];
        let pack = generate_template(&opts).unwrap();
        assert!(pack.find_by_name("RTB East 1").is_some());
        assert!(pack.find_by_name("RTB West 1").is_some());
        assert!(pack.find_by_name("RTB DELAY").is_some());
        assert!(pack.find_by_name("RTB").is_none());
        let delayed = pack.find_by_name("DELAYED END ORDERS").unwrap();
        assert_eq!(delayed.property("Time"), Some("60"));
        let end_orders = pack.find_by_name("MISSION END ORDERS").unwrap();
        let rtb_wait = pack.find_by_name("RTB DELAY").unwrap();
        assert!(end_orders.targets.contains(&rtb_wait.index.unwrap()));
        assert!(
            !end_orders
                .targets
                .contains(&pack.find_by_name("RTB East 1").unwrap().index.unwrap())
        );
        assert!(pack.find_by_name("Trigger Delete").is_none());
        let deactivate = pack.find_by_name("Deactivate Units").unwrap();
        assert_eq!(deactivate.objects.len(), 2);
    }

    #[test]
    fn checkzone_coalition_is_explicit() {
        let mut opts = one_mig();
        opts.zone_coalition = ZoneCoalition::Both;
        let pack = generate_template(&opts).unwrap();
        assert_eq!(
            pack.find_by_name("Zone IN")
                .unwrap()
                .property("PlaneCoalitions"),
            Some("[1, 2]")
        );
        assert_eq!(
            pack.find_by_name("Zone Out")
                .unwrap()
                .property("PlaneCoalitions"),
            Some("[1, 2]")
        );
    }

    #[test]
    fn logic_mcus_sit_on_the_requested_grid() {
        let pack = generate_template(&four_migs()).unwrap();
        let zone = pack.find_by_name("Zone IN").unwrap().pos_xz().unwrap();
        assert!((zone.0 - ORIGIN_X).abs() < 0.1);
        assert!((zone.1 - ORIGIN_Z).abs() < 0.1);
        let begin = pack
            .find_by_name("Translator Mission Begin")
            .unwrap()
            .pos_xz()
            .unwrap();
        assert!((begin.0 - (ORIGIN_X + 150.0)).abs() < 0.1);
        assert!((begin.1 - ORIGIN_Z).abs() < 0.1);
        let pulse = pack
            .find_by_name("ENABLE / PULSE IN")
            .unwrap()
            .pos_xz()
            .unwrap();
        assert!((pulse.0 - ORIGIN_X).abs() < 0.1);
        assert!((pulse.1 - ORIGIN_Z).abs() < 0.1);
        let deact = pack
            .find_by_name("Zone Out ReActivate")
            .unwrap()
            .pos_xz()
            .unwrap();
        assert!((deact.0 - ORIGIN_X).abs() < 0.1);
        assert!((deact.1 - ORIGIN_Z).abs() < 0.1);
        let bring = pack
            .find_by_name("MISSION BEGIN")
            .unwrap()
            .pos_xz()
            .unwrap();
        assert!((bring.1 - (ORIGIN_Z - 150.0)).abs() < 0.1);
        let activate = pack
            .find_by_name("Activate Units")
            .unwrap()
            .pos_xz()
            .unwrap();
        assert!((activate.1 - (ORIGIN_Z - 300.0)).abs() < 0.1);
        let force = pack
            .find_by_name("Force Complete - High")
            .unwrap()
            .pos_xz()
            .unwrap();
        assert!((force.1 - (ORIGIN_Z + 300.0)).abs() < 0.1);
        let deactivate_units = pack
            .find_by_name("Deactivate Units")
            .unwrap()
            .pos_xz()
            .unwrap();
        assert!((deactivate_units.1 - (ORIGIN_Z + 300.0)).abs() < 0.1);
        assert!(pack.find_by_name("Trigger Delete").is_none());
        let form = pack.find_by_name("Formation").unwrap().pos_xz().unwrap();
        let form_tm = pack.find_by_name("Formation 1").unwrap().pos_xz().unwrap();
        assert!((form.1 - (form_tm.1 - 150.0)).abs() < 0.1);
        let cooldown = pack.find_by_name("COOLDOWN").unwrap();
        assert_eq!(cooldown.property("Time"), Some("0"));
        let cool_xz = cooldown.pos_xz().unwrap();
        assert!((cool_xz.0 - ORIGIN_X).abs() < 0.1);
        assert!((cool_xz.1 - ORIGIN_Z).abs() < 0.1);
    }

    fn entity_reports(pack: &Il2Entity) -> Vec<(i32, i32, i32)> {
        let mut out = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type != "MCU_TR_Entity" {
                return;
            }
            for wrap in &e.children {
                if wrap.block_type != "OnReports" {
                    continue;
                }
                for r in &wrap.children {
                    if r.block_type != "OnReport" {
                        continue;
                    }
                    let t: i32 = r.property("Type").unwrap().parse().unwrap();
                    let c: i32 = r.property("CmdId").unwrap().parse().unwrap();
                    let tar: i32 = r.property("TarId").unwrap().parse().unwrap();
                    out.push((t, c, tar));
                }
            }
        });
        out
    }

    fn entity_events(pack: &Il2Entity) -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type != "MCU_TR_Entity" {
                return;
            }
            for wrap in &e.children {
                if wrap.block_type != "OnEvents" {
                    continue;
                }
                for ev in &wrap.children {
                    if ev.block_type != "OnEvent" {
                        continue;
                    }
                    let t: i32 = ev.property("Type").unwrap().parse().unwrap();
                    let tar: i32 = ev.property("TarId").unwrap().parse().unwrap();
                    out.push((t, tar));
                }
            }
        });
        out
    }

    #[test]
    fn on_spawned_report_uses_spawner_and_starts_next_order() {
        let mut opts = one_mig();
        opts.bring_up = BringUp::Spawn;
        opts.waypoint_count = 0;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::OnSpawned,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::Formation,
                formation_type: AIR_COLUMN_PAIRS,
                ..OrderSpec::default()
            },
        ];
        let pack = generate_template(&opts).unwrap();
        let spawner = pack.find_by_name("Trigger Spawner").unwrap();
        let timer = pack.find_by_name("OnSpawned 1").unwrap();
        let form_delay = pack.find_by_name("Formation 1").unwrap();
        let after = pack.find_by_name("AFTER BRING UP").unwrap();
        assert!(!after.targets.contains(&timer.index.unwrap()));
        assert!(timer.targets.contains(&form_delay.index.unwrap()));
        let reports = entity_reports(&pack);
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].0, 0);
        assert_eq!(reports[0].1, spawner.index.unwrap());
        assert_eq!(reports[0].2, timer.index.unwrap());
        assert!(entity_events(&pack).is_empty());
    }

    #[test]
    fn on_target_attacked_waits_for_attack_not_timer_chain() {
        let mig = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 2;
        let mut a = TemplateSeat::new(mig.clone());
        let b = TemplateSeat::new(mig);
        a.orders = vec![
            OrderSpec {
                kind: OrderKind::Attack,
                attack_seat: Some(1),
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::OnTargetAttacked,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
        ];
        opts.seats = vec![a, b];
        let pack = generate_template(&opts).unwrap();
        let attack = pack.find_by_name("Attack").unwrap();
        let atk_delay = pack.find_by_name("Attack 1").unwrap();
        let report_tm = pack.find_by_name("OnTargetAttacked 1").unwrap();
        let goto = pack.find_by_name("Goto WP 1").unwrap();
        assert!(!atk_delay.targets.contains(&report_tm.index.unwrap()));
        assert!(atk_delay.targets.contains(&attack.index.unwrap()));
        assert!(report_tm.targets.contains(&goto.index.unwrap()));
        let reports = entity_reports(&pack);
        assert!(
            reports.iter().any(|(t, c, tar)| {
                *t == 1 && *c == attack.index.unwrap() && *tar == report_tm.index.unwrap()
            }),
            "expected OnTargetAttacked report, got {reports:?}"
        );
    }

    #[test]
    fn vehicle_on_killed_event_targets_force_complete() {
        let vehicle = catalog_vehicle();
        let mut opts = TemplateOptions::default();
        opts.waypoint_count = 0;
        let mut seat = TemplateSeat::new(vehicle);
        seat.events = vec![EventHook {
            kind: EntityEvent::OnKilled,
            then: EventThen::ForceComplete,
        }];
        opts.seats = vec![seat];
        let pack = generate_template(&opts).unwrap();
        let force = pack.find_by_name("Force Complete - High").unwrap();
        let events = entity_events(&pack);
        assert_eq!(events, vec![(13, force.index.unwrap())]);
    }

    #[test]
    fn aircraft_events_append_and_on_took_off_report() {
        let mut opts = one_mig();
        opts.bring_up = BringUp::Activate;
        opts.waypoint_count = 0;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::TakeOff,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::OnTookOff,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::Formation,
                formation_type: AIR_COLUMN_PAIRS,
                ..OrderSpec::default()
            },
        ];
        opts.seats[0].events = vec![
            EventHook {
                kind: EntityEvent::OnPlaneDestroyed,
                then: EventThen::ForceComplete,
            },
            EventHook {
                kind: EntityEvent::OnPilotKilled,
                then: EventThen::Order(2),
            },
        ];
        let pack = generate_template(&opts).unwrap();
        assert_eq!(pack.count_block_type("MCU_CMD_TakeOff"), 1);
        let takeoff = pack.find_by_name("Take Off").unwrap();
        let took_tm = pack.find_by_name("OnTookOff 1").unwrap();
        let reports = entity_reports(&pack);
        assert!(reports.iter().any(|(t, c, tar)| {
            *t == 3 && *c == takeoff.index.unwrap() && *tar == took_tm.index.unwrap()
        }));
        let force = pack.find_by_name("Force Complete - High").unwrap();
        let form_tm = pack.find_by_name("Formation 1").unwrap();
        let events = entity_events(&pack);
        assert!(events.contains(&(4, force.index.unwrap())));
        assert!(events.contains(&(0, form_tm.index.unwrap())));
    }

    #[test]
    fn normalize_puts_spawned_first_and_attack_report_after_attack() {
        let mut orders = vec![
            OrderSpec {
                kind: OrderKind::Formation,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::OnTargetAttacked,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::OnSpawned,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::Attack,
                ..OrderSpec::default()
            },
        ];
        let mut events = vec![EventHook {
            kind: EntityEvent::OnKilled,
            then: EventThen::Order(3),
        }];
        let keep = normalize_order_chain(&mut orders, &mut events, 3);
        assert_eq!(orders[0].kind, OrderKind::OnSpawned);
        assert_eq!(orders[1].kind, OrderKind::Formation);
        assert_eq!(orders[2].kind, OrderKind::Attack);
        assert_eq!(orders[3].kind, OrderKind::OnTargetAttacked);
        assert_eq!(keep, 2);
        assert_eq!(events[0].then, EventThen::Order(2));
    }

    #[test]
    fn ground_events_include_trailer_and_radar() {
        let ids: Vec<_> = EntityEvent::available(UnitKind::Vehicle)
            .iter()
            .map(|e| e.type_id())
            .collect();
        assert!(ids.contains(&12));
        assert!(ids.contains(&13));
        assert!(ids.contains(&74));
        assert!(ids.contains(&80));
        assert!(ids.contains(&85));
        assert!(
            !EntityEvent::available(UnitKind::Plane)
                .iter()
                .any(|e| *e == EntityEvent::OnTrailerKilled)
        );
        assert!(OrderKind::available(UnitKind::Vehicle).contains(&OrderKind::OnSpawned));
        assert!(!OrderKind::available(UnitKind::Vehicle).contains(&OrderKind::OnTookOff));
        assert!(OrderKind::available(UnitKind::Plane).contains(&OrderKind::OnTookOff));
        assert!(OrderKind::available(UnitKind::Plane).contains(&OrderKind::TakeOff));
        assert!(OrderKind::available(UnitKind::Plane).contains(&OrderKind::TimeOnTarget));
        assert!(OrderKind::Attack.has_priority());
        assert!(OrderKind::AttackArea.has_priority());
        assert!(OrderKind::Cover.has_priority());
        assert!(OrderKind::ForceComplete.has_priority());
        assert!(OrderKind::Land.has_priority());
        assert!(OrderKind::GotoWaypoint.has_priority());
        assert!(!OrderKind::Timer.has_priority());
        assert!(OrderKind::available(UnitKind::Plane).contains(&OrderKind::MissionComplete));
        assert!(!OrderKind::available(UnitKind::Plane).contains(&OrderKind::RtbOnZoneOut));
        assert!(!OrderKind::available(UnitKind::Vehicle).contains(&OrderKind::RtbOnZoneOut));
        assert!(OrderKind::available(UnitKind::Vehicle).contains(&OrderKind::TimeOnTarget));
        assert!(OrderKind::available(UnitKind::Vehicle).contains(&OrderKind::Timer));
        assert!(OrderKind::available(UnitKind::Vehicle).contains(&OrderKind::MissionComplete));
    }

    #[test]
    fn path_waypoints_use_300m_area_for_planes_and_attack_area_defaults_to_3000() {
        let mut opts = four_migs();
        opts.seats[0].orders.insert(
            0,
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
        );
        let pack = generate_template(&opts).unwrap();
        let wp1 = pack.find_by_name("WP 1").unwrap();
        assert_eq!(wp1.property("Area"), Some("300"));
        let area = pack.find_by_name("AttackArea").unwrap();
        assert_eq!(area.property("AttackArea"), Some("3000"));
    }

    #[test]
    fn ground_path_waypoints_use_100m_area() {
        let vehicle = catalog_vehicle();
        let mut seat = TemplateSeat::new(vehicle);
        seat.orders = vec![OrderSpec {
            kind: OrderKind::GotoWaypoint,
            waypoint: 1,
            ..OrderSpec::default()
        }];
        let mut opts = TemplateOptions::default();
        opts.seats = vec![seat];
        let pack = generate_template(&opts).unwrap();
        let wp1 = pack.find_by_name("WP 1").unwrap();
        assert_eq!(wp1.property("Area"), Some("100"));
        assert_eq!(wp1.property("YPos"), Some("0.000"));
        assert_eq!(wp1.property("Priority"), Some("1"));
    }

    #[test]
    fn ground_waypoint_speed_and_priority_are_unclamped() {
        let vehicle = catalog_vehicle();
        let mut seat = TemplateSeat::new(vehicle);
        seat.orders = vec![OrderSpec {
            kind: OrderKind::GotoWaypoint,
            waypoint: 1,
            priority: 0,
            ..OrderSpec::default()
        }];
        let mut opts = TemplateOptions::default();
        opts.seats = vec![seat];
        opts.waypoint_speed = 5.0;
        opts.waypoint_altitude = 0.0;
        opts.waypoint_priority = 2;
        let pack = generate_template(&opts).unwrap();
        let wp1 = pack.find_by_name("WP 1").unwrap();
        assert_eq!(wp1.property("Speed"), Some("5"));
        assert_eq!(wp1.property("Priority"), Some("0"));
        assert_eq!(wp1.property("YPos"), Some("0.000"));
        assert_eq!(
            path_waypoint_display_m(&opts.seats, 0.0),
            0.0,
            "ground-only waypoints display 0 m, not a plane fallback"
        );
    }

    #[test]
    fn airborne_plane_writes_airstart_even_if_ground_start_was_selected() {
        let mut opts = one_mig();
        opts.seats[0].altitude = 2500.0;
        opts.seats[0].start_type = PlaneStart::Cold.as_i32();
        let pack = generate_template(&opts).unwrap();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                assert_eq!(e.property("StartType"), Some("0"));
                assert_eq!(e.property("YPos").unwrap(), "2500.000");
            }
        });
    }

    #[test]
    fn ground_plane_writes_cold_warm_or_running_start() {
        for (start, expected) in [
            (PlaneStart::Running, "1"),
            (PlaneStart::Cold, "2"),
            (PlaneStart::Warm, "3"),
            (PlaneStart::Air, "1"),
        ] {
            let mut opts = one_mig();
            opts.seats[0].altitude = 0.0;
            opts.seats[0].start_type = start.as_i32();
            let pack = generate_template(&opts).unwrap();
            pack.for_each(&mut |e| {
                if e.block_type == "Plane" {
                    assert_eq!(
                        e.property("StartType"),
                        Some(expected),
                        "start {start:?} should write {expected}"
                    );
                    assert_eq!(e.property("YPos").unwrap(), "0.000");
                }
            });
        }
    }

    #[test]
    fn waypoint_target_links_attack_delay_not_mcu() {
        let mut opts = one_mig();
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                attack_ground: true,
                attack_air: false,
                ..OrderSpec::default()
            },
        ];
        let pack = generate_template(&opts).unwrap();
        let wp1 = pack.find_by_name("WP 1").unwrap();
        let attack = pack.find_by_name("AttackArea").unwrap();
        let goto = pack.find_by_name("Goto WP 1").unwrap();
        let atk_delay = pack.find_by_name("AttackArea 1").unwrap();
        assert!(wp1.targets.contains(&atk_delay.index.unwrap()));
        assert!(!wp1.targets.contains(&attack.index.unwrap()));
        assert!(atk_delay.targets.contains(&attack.index.unwrap()));
        assert!(goto.targets.contains(&wp1.index.unwrap()));
        assert!(!goto.targets.contains(&atk_delay.index.unwrap()));
        assert!(pack.find_by_name("WP 2").is_none());
        assert!(pack.find_by_name("WP DELAY").is_none());
    }

    #[test]
    fn consecutive_gotos_link_via_next_delay_not_wp_mcu() {
        let mut opts = one_mig();
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 2,
                ..OrderSpec::default()
            },
        ];
        let pack = generate_template(&opts).unwrap();
        let wp1 = pack.find_by_name("WP 1").unwrap();
        let wp2 = pack.find_by_name("WP 2").unwrap();
        let goto1 = pack.find_by_name("Goto WP 1").unwrap();
        assert!(goto1.targets.contains(&wp1.index.unwrap()));
        assert!(!goto1.targets.contains(&wp2.index.unwrap()));
        assert!(!wp1.targets.contains(&wp2.index.unwrap()));
        let wp2_id = wp2.index.unwrap();
        let mut hop = None;
        pack.for_each(&mut |e| {
            if e.block_type == "MCU_Timer" && e.targets.contains(&wp2_id) {
                hop = e.index;
            }
        });
        let hop = hop.expect("second Goto WP delay should pulse WP 2");
        assert_ne!(hop, goto1.index.unwrap());
        assert!(wp1.targets.contains(&hop));
    }

    #[test]
    fn ground_attack_area_mcu_sits_on_group_origin() {
        let mut opts = one_mig();
        opts.waypoint_count = 0;
        opts.seats[0].unit = catalog_vehicle();
        opts.seats[0].orders = vec![OrderSpec {
            kind: OrderKind::AttackArea,
            attack_ground: true,
            attack_air: false,
            attack_g_targets: true,
            ..OrderSpec::default()
        }];
        let pack = generate_template(&opts).unwrap();
        let area = pack.find_by_name("AttackArea").unwrap();
        let p = area.pos_xz().unwrap();
        assert!((p.0 - ORIGIN_X).abs() < 0.1);
        assert!((p.1 - ORIGIN_Z).abs() < 0.1);
    }

    #[test]
    fn time_on_target_is_pulsed_from_wp_then_continues_chain() {
        let mut opts = one_mig();
        opts.waypoint_count = 3;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 2,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                attack_ground: true,
                attack_air: false,
                attack_g_targets: true,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::TimeOnTarget,
                time_s: DEFAULT_TIME_ON_TARGET_S,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 3,
                ..OrderSpec::default()
            },
        ];
        let pack = generate_template(&opts).unwrap();
        let wp2 = pack.find_by_name("WP 2").unwrap();
        let wp3 = pack.find_by_name("WP 3").unwrap();
        let attack = pack.find_by_name("AttackArea").unwrap();
        let atk_delay = pack.find_by_name("AttackArea 1").unwrap();
        let tot = pack.find_by_name("Time on Target 1").unwrap();
        let goto2 = pack.find_by_name("Goto WP 2").unwrap();
        assert_eq!(tot.property("Time"), Some("180"));
        assert!(wp2.targets.contains(&atk_delay.index.unwrap()));
        assert!(!wp2.targets.contains(&attack.index.unwrap()));
        assert!(atk_delay.targets.contains(&attack.index.unwrap()));
        assert!(wp2.targets.contains(&tot.index.unwrap()));
        assert!(
            !wp2.targets.contains(&wp3.index.unwrap()),
            "TOT hop must not auto-link the next WP, got {:?}",
            wp2.targets
        );
        assert!(!goto2.targets.contains(&tot.index.unwrap()));
        let tot_targets = tot.targets.clone();
        let wp3_id = wp3.index.unwrap();
        let mut next_pulses_wp3 = false;
        pack.for_each(&mut |e| {
            if e.block_type == "MCU_Timer" && tot_targets.contains(&e.index.unwrap()) {
                next_pulses_wp3 |= e.targets.contains(&wp3_id);
            }
        });
        assert!(next_pulses_wp3, "TOT should pulse the next Goto WP timer");
    }

    #[test]
    fn mission_complete_in_chain_pulses_mission_end() {
        let mut opts = one_mig();
        opts.waypoint_count = 1;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::TimeOnTarget,
                time_s: 60.0,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::MissionComplete,
                ..OrderSpec::default()
            },
        ];
        let pack = generate_template(&opts).unwrap();
        let wp1 = pack.find_by_name("WP 1").unwrap();
        let tot = pack.find_by_name("Time on Target 1").unwrap();
        let done = pack.find_by_name("Mission Complete 1").unwrap();
        let hub = pack.find_by_name("MISSION END").unwrap();
        assert!(wp1.targets.contains(&tot.index.unwrap()));
        assert!(tot.targets.contains(&done.index.unwrap()));
        assert!(done.targets.contains(&hub.index.unwrap()));
        assert!(pack.find_by_name("WP DELAY").is_none());
    }

    #[test]
    fn time_on_target_before_attack_is_parallel_from_wp() {
        let mut opts = one_mig();
        opts.waypoint_count = 2;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::TimeOnTarget,
                time_s: DEFAULT_TIME_ON_TARGET_S,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                attack_ground: true,
                attack_air: false,
                attack_g_targets: true,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 2,
                ..OrderSpec::default()
            },
        ];
        let pack = generate_template(&opts).unwrap();
        let wp1 = pack.find_by_name("WP 1").unwrap();
        let wp2 = pack.find_by_name("WP 2").unwrap();
        let atk_delay = pack.find_by_name("AttackArea 1").unwrap();
        let tot = pack.find_by_name("Time on Target 1").unwrap();
        let goto1 = pack.find_by_name("Goto WP 1").unwrap();
        assert!(wp1.targets.contains(&atk_delay.index.unwrap()));
        assert!(wp1.targets.contains(&tot.index.unwrap()));
        assert!(!tot.targets.contains(&atk_delay.index.unwrap()));
        assert!(!goto1.targets.contains(&tot.index.unwrap()));
        assert!(!goto1.targets.contains(&atk_delay.index.unwrap()));
        let tot_targets = tot.targets.clone();
        let wp2_id = wp2.index.unwrap();
        let mut next_pulses_wp2 = false;
        pack.for_each(&mut |e| {
            if e.block_type == "MCU_Timer" && tot_targets.contains(&e.index.unwrap()) {
                next_pulses_wp2 |= e.targets.contains(&wp2_id);
            }
        });
        assert!(
            next_pulses_wp2,
            "TOT should skip the sibling attack and pulse the next Goto WP timer"
        );
    }

    #[test]
    fn added_time_on_target_joins_the_attack_not_the_end() {
        let mut orders = vec![
            kind_order(OrderKind::Formation),
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            kind_order(OrderKind::AttackArea),
            kind_order(OrderKind::OnAreaAttacked),
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 2,
                priority: 2,
                ..OrderSpec::default()
            },
            kind_order(OrderKind::MissionComplete),
        ];
        let mut events = vec![EventHook {
            kind: EntityEvent::OnPlaneBingoBombs,
            then: EventThen::Order(4),
        }];
        let mut tot = OrderSpec::default();
        tot.kind = OrderKind::TimeOnTarget;
        tot.time_s = 120.0;
        let oi = append_tree_order(&mut orders, &mut events, tot);
        let oi = normalize_order_chain(&mut orders, &mut events, oi);
        assert_eq!(orders[oi].kind, OrderKind::TimeOnTarget);
        assert_eq!(
            orders.iter().map(|o| o.kind).collect::<Vec<_>>(),
            vec![
                OrderKind::Formation,
                OrderKind::GotoWaypoint,
                OrderKind::AttackArea,
                OrderKind::OnAreaAttacked,
                OrderKind::TimeOnTarget,
                OrderKind::GotoWaypoint,
                OrderKind::MissionComplete,
            ]
        );
        assert_eq!(events[0].then, EventThen::Order(5));
    }

    #[test]
    fn time_on_target_beside_area_report_still_starts_home() {
        let mut opts = one_mig();
        opts.waypoint_count = 2;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                attack_ground: true,
                attack_air: false,
                attack_g_targets: true,
                time_s: 120.0,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::OnAreaAttacked,
                delay_s: 0.0,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::TimeOnTarget,
                time_s: 120.0,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 2,
                priority: 2,
                ..OrderSpec::default()
            },
        ];
        opts.seats[0].events = vec![EventHook {
            kind: EntityEvent::OnPlaneBingoBombs,
            then: EventThen::Order(4),
        }];
        let pack = generate_template(&opts).unwrap();
        let wp1 = pack.find_by_name("WP 1").unwrap();
        let attack = pack.find_by_name("AttackArea").unwrap();
        let atk_delay = pack.find_by_name("AttackArea 1").unwrap();
        let tot = pack.find_by_name("Time on Target 1").unwrap();
        let report = pack.find_by_name("OnAreaAttacked 1").unwrap();
        let home_goto = pack.find_by_name("Goto WP 2").unwrap();
        let home = pack.find_by_name("WP 2").unwrap();
        let force = pack
            .find_by_name("Force Complete - High")
            .unwrap()
            .index
            .unwrap();
        assert!(wp1.targets.contains(&atk_delay.index.unwrap()));
        assert!(
            wp1.targets.contains(&tot.index.unwrap()),
            "OnAreaAttacked between the attack and Time on Target must not leave TOT unpulsed, got {:?}",
            wp1.targets
        );
        assert!(!wp1.targets.contains(&attack.index.unwrap()));
        assert!(!atk_delay.targets.contains(&tot.index.unwrap()));
        assert!(report.targets.contains(&home_goto.index.unwrap()));
        assert!(
            tot.targets.contains(&home_goto.index.unwrap()),
            "Time on Target must still start the home Goto when abort events Then it, got {:?}",
            tot.targets
        );
        assert!(home_goto.targets.contains(&force));
        assert!(home_goto.targets.contains(&home.index.unwrap()));
    }

    #[test]
    fn mission_complete_after_goto_is_pulsed_from_waypoint() {
        let mut opts = one_mig();
        opts.waypoint_count = 1;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::MissionComplete,
                ..OrderSpec::default()
            },
        ];
        let pack = generate_template(&opts).unwrap();
        let wp1 = pack.find_by_name("WP 1").unwrap();
        let goto = pack.find_by_name("Goto WP 1").unwrap();
        let done = pack.find_by_name("Mission Complete 1").unwrap();
        let hub = pack.find_by_name("MISSION END").unwrap();
        assert!(goto.targets.contains(&wp1.index.unwrap()));
        assert!(
            !goto.targets.contains(&done.index.unwrap()),
            "Goto timer must not start Mission Complete before arrival, got {:?}",
            goto.targets
        );
        assert!(wp1.targets.contains(&done.index.unwrap()));
        assert!(done.targets.contains(&hub.index.unwrap()));
    }

    #[test]
    fn events_break_attack_area_chain_to_mission_complete() {
        let mut opts = one_mig();
        opts.bring_up = BringUp::Spawn;
        opts.waypoint_count = 0;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::OnSpawned,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                attack_air: true,
                attack_ground: false,
                attack_g_targets: false,
                attack_area: 18_000.0,
                time_s: 600.0,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::MissionComplete,
                ..OrderSpec::default()
            },
        ];
        opts.seats[0].events = vec![
            EventHook {
                kind: EntityEvent::OnPlaneCriticalDamage,
                then: EventThen::Order(2),
            },
            EventHook {
                kind: EntityEvent::OnPilotWounded,
                then: EventThen::Order(2),
            },
            EventHook {
                kind: EntityEvent::OnPlaneBingoMainMG,
                then: EventThen::Order(2),
            },
            EventHook {
                kind: EntityEvent::OnPlaneBingoFuel,
                then: EventThen::Order(2),
            },
        ];
        let pack = generate_template(&opts).unwrap();
        let spawn_tm = pack.find_by_name("OnSpawned 1").unwrap();
        let atk_delay = pack.find_by_name("AttackArea 1").unwrap();
        let attack = pack.find_by_name("AttackArea").unwrap();
        let done = pack.find_by_name("Mission Complete 1").unwrap();
        let hub = pack.find_by_name("MISSION END").unwrap();
        assert!(spawn_tm.targets.contains(&atk_delay.index.unwrap()));
        assert!(atk_delay.targets.contains(&attack.index.unwrap()));
        assert!(
            !atk_delay.targets.contains(&done.index.unwrap()),
            "AttackArea timer must not start Mission Complete when events Then it, got {:?}",
            atk_delay.targets
        );
        assert!(done.targets.contains(&hub.index.unwrap()));
        let events = entity_events(&pack);
        let done_id = done.index.unwrap();
        for ty in [3, 1, 8, 7] {
            assert!(
                events.iter().any(|(t, tar)| *t == ty && *tar == done_id),
                "expected OnEvent type {ty} → Mission Complete, got {events:?}"
            );
        }
        let loaded = load_template(&pack, &builtin_plane_catalog()).unwrap();
        let kinds: Vec<_> = loaded.options.seats[0]
            .orders
            .iter()
            .map(|o| o.kind)
            .collect();
        assert_eq!(
            kinds,
            vec![
                OrderKind::OnSpawned,
                OrderKind::AttackArea,
                OrderKind::MissionComplete,
            ]
        );
        assert!(
            loaded.options.seats[0]
                .events
                .iter()
                .all(|e| { e.then == EventThen::Order(2) })
        );
    }

    #[test]
    fn order_tree_stacks_tot_with_attack() {
        let orders = vec![
            OrderSpec {
                kind: OrderKind::Formation,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::TimeOnTarget,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::MissionComplete,
                ..OrderSpec::default()
            },
        ];
        assert_eq!(
            order_tree_columns(&orders),
            vec![vec![0], vec![1], vec![2, 3], vec![4]]
        );
        let after_attack = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::TimeOnTarget,
                ..OrderSpec::default()
            },
        ];
        assert_eq!(order_tree_columns(&after_attack), vec![vec![0], vec![1, 2]]);
        let events = vec![
            EventHook {
                kind: EntityEvent::OnPlaneBingoBombs,
                then: EventThen::Order(1),
            },
            EventHook {
                kind: EntityEvent::OnKilled,
                then: EventThen::ForceComplete,
            },
        ];
        assert_eq!(
            order_tree_layout(&after_attack, &events),
            vec![
                vec![OrderTreeNode::Event(0), OrderTreeNode::Order(0)],
                vec![OrderTreeNode::Order(1), OrderTreeNode::Order(2)],
                vec![OrderTreeNode::Event(1)],
            ]
        );
        let after_tot_then_wp = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::TimeOnTarget,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 2,
                ..OrderSpec::default()
            },
        ];
        let bingo_next = vec![EventHook {
            kind: EntityEvent::OnPlaneBingoBombs,
            then: EventThen::Order(3),
        }];
        assert_eq!(
            order_tree_layout(&after_tot_then_wp, &bingo_next),
            vec![
                vec![OrderTreeNode::Order(0)],
                vec![
                    OrderTreeNode::Event(0),
                    OrderTreeNode::Order(1),
                    OrderTreeNode::Order(2),
                ],
                vec![OrderTreeNode::Order(3)],
            ]
        );
        let takeoff_then = vec![
            OrderSpec {
                kind: OrderKind::TakeOff,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::Formation,
                ..OrderSpec::default()
            },
        ];
        let took_off = vec![EventHook {
            kind: EntityEvent::OnPlaneTookOff,
            then: EventThen::Order(1),
        }];
        assert_eq!(
            order_tree_layout(&takeoff_then, &took_off),
            vec![
                vec![OrderTreeNode::Event(0), OrderTreeNode::Order(0)],
                vec![OrderTreeNode::Order(1)],
            ]
        );
        let two_events = vec![
            EventHook {
                kind: EntityEvent::OnPlaneBingoBombs,
                then: EventThen::Order(3),
            },
            EventHook {
                kind: EntityEvent::OnPlaneCriticalDamage,
                then: EventThen::Order(3),
            },
        ];
        assert_eq!(
            order_tree_layout(&after_tot_then_wp, &two_events),
            vec![
                vec![OrderTreeNode::Order(0)],
                vec![
                    OrderTreeNode::Event(1),
                    OrderTreeNode::Event(0),
                    OrderTreeNode::Order(1),
                    OrderTreeNode::Order(2),
                ],
                vec![OrderTreeNode::Order(3)],
            ]
        );
    }

    #[test]
    fn order_tree_stacks_reports_above_commands() {
        let spawned_then_form = vec![
            OrderSpec {
                kind: OrderKind::OnSpawned,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::Formation,
                ..OrderSpec::default()
            },
        ];
        assert_eq!(
            order_tree_columns(&spawned_then_form),
            vec![vec![0], vec![1]]
        );
        assert_eq!(
            order_tree_layout(&spawned_then_form, &[]),
            vec![vec![OrderTreeNode::Order(0)], vec![OrderTreeNode::Order(1)],]
        );
        let takeoff_report = vec![
            OrderSpec {
                kind: OrderKind::TakeOff,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::OnTookOff,
                ..OrderSpec::default()
            },
        ];
        assert_eq!(
            order_tree_layout(&takeoff_report, &[]),
            vec![vec![OrderTreeNode::Order(1), OrderTreeNode::Order(0)]]
        );
        let attack_report = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::OnAreaAttacked,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::TimeOnTarget,
                ..OrderSpec::default()
            },
        ];
        assert_eq!(
            order_tree_layout(&attack_report, &[]),
            vec![
                vec![OrderTreeNode::Order(0)],
                vec![
                    OrderTreeNode::Order(2),
                    OrderTreeNode::Order(1),
                    OrderTreeNode::Order(3),
                ],
            ]
        );
        let spawned_and_area = vec![
            OrderSpec {
                kind: OrderKind::OnSpawned,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::OnAreaAttacked,
                ..OrderSpec::default()
            },
        ];
        assert_eq!(
            order_tree_layout(&spawned_and_area, &[]),
            vec![
                vec![OrderTreeNode::Order(0)],
                vec![OrderTreeNode::Order(2), OrderTreeNode::Order(1)],
            ]
        );
        let bingo = vec![EventHook {
            kind: EntityEvent::OnPlaneBingoBombs,
            then: EventThen::Order(1),
        }];
        assert_eq!(
            order_tree_layout(&attack_report, &bingo),
            vec![
                vec![OrderTreeNode::Event(0), OrderTreeNode::Order(0)],
                vec![
                    OrderTreeNode::Order(2),
                    OrderTreeNode::Order(1),
                    OrderTreeNode::Order(3),
                ],
            ]
        );
    }

    fn kind_order(kind: OrderKind) -> OrderSpec {
        OrderSpec {
            kind,
            ..OrderSpec::default()
        }
    }

    #[test]
    fn shift_report_moves_onto_the_neighbor_column() {
        let mut orders = vec![
            kind_order(OrderKind::TakeOff),
            kind_order(OrderKind::OnTookOff),
            kind_order(OrderKind::Formation),
        ];
        let mut events = vec![EventHook {
            kind: EntityEvent::OnPilotKilled,
            then: EventThen::Order(0),
        }];
        assert!(tree_order_can_shift(&orders, 1, 1));
        let moved = shift_tree_order(&mut orders, &mut events, 1, 1).unwrap();
        assert_eq!(
            orders.iter().map(|o| o.kind).collect::<Vec<_>>(),
            vec![
                OrderKind::TakeOff,
                OrderKind::Formation,
                OrderKind::OnTookOff,
            ]
        );
        assert_eq!(moved, 2);
        assert_eq!(order_tree_columns(&orders), vec![vec![0], vec![1, 2]]);
        assert_eq!(events[0].then, EventThen::Order(0));
        let back = shift_tree_order(&mut orders, &mut events, moved, -1).unwrap();
        assert_eq!(back, 0);
        assert_eq!(orders[back].kind, OrderKind::OnTookOff);
        assert_eq!(order_tree_columns(&orders), vec![vec![0, 1], vec![2]]);
        assert_eq!(events[0].then, EventThen::Order(1));
    }

    #[test]
    fn shift_command_carries_the_report_stacked_on_it() {
        let mut orders = vec![
            kind_order(OrderKind::TakeOff),
            kind_order(OrderKind::OnTookOff),
            kind_order(OrderKind::Formation),
        ];
        let mut events = vec![EventHook {
            kind: EntityEvent::OnPilotKilled,
            then: EventThen::Order(0),
        }];
        let moved = shift_tree_order(&mut orders, &mut events, 0, 1).unwrap();
        assert_eq!(
            orders.iter().map(|o| o.kind).collect::<Vec<_>>(),
            vec![
                OrderKind::Formation,
                OrderKind::TakeOff,
                OrderKind::OnTookOff,
            ]
        );
        assert_eq!(moved, 1);
        assert_eq!(order_tree_columns(&orders), vec![vec![0], vec![1, 2]]);
        assert_eq!(events[0].then, EventThen::Order(1));
        assert!(!tree_order_can_shift(&orders, 2, 1));
        assert!(shift_tree_order(&mut orders, &mut events, 2, 1).is_none());
    }

    #[test]
    fn shift_lone_order_swaps_with_the_next_column() {
        let mut orders = vec![
            kind_order(OrderKind::GotoWaypoint),
            kind_order(OrderKind::AttackArea),
        ];
        let moved = shift_tree_order(&mut orders, &mut [], 0, 1).unwrap();
        assert_eq!(moved, 1);
        assert_eq!(orders[0].kind, OrderKind::AttackArea);
        assert_eq!(orders[1].kind, OrderKind::GotoWaypoint);
        assert!(shift_tree_order(&mut orders, &mut [], 0, -1).is_none());
    }

    #[test]
    fn order_tree_puts_onspawned_left_and_events_on_mission_complete() {
        let orders = vec![
            OrderSpec {
                kind: OrderKind::OnSpawned,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::MissionComplete,
                ..OrderSpec::default()
            },
        ];
        assert_eq!(order_tree_columns(&orders), vec![vec![0], vec![1], vec![2]]);
        let events = vec![
            EventHook {
                kind: EntityEvent::OnPlaneCriticalDamage,
                then: EventThen::Order(2),
            },
            EventHook {
                kind: EntityEvent::OnPilotWounded,
                then: EventThen::Order(2),
            },
        ];
        assert_eq!(
            order_tree_layout(&orders, &events),
            vec![
                vec![OrderTreeNode::Order(0)],
                vec![
                    OrderTreeNode::Event(0),
                    OrderTreeNode::Event(1),
                    OrderTreeNode::Order(1),
                ],
                vec![OrderTreeNode::Order(2)],
            ]
        );
        assert!(event_triggers_order(&events, 2));
        assert!(!event_triggers_order(&events, 1));
    }

    #[test]
    fn waypoint_uses_template_and_hop_altitude() {
        let mut opts = one_mig();
        opts.waypoint_altitude = 2500.0;
        opts.seats[0].altitude = 1000.0;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                altitude: 0.0,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 2,
                altitude: 3200.0,
                ..OrderSpec::default()
            },
        ];
        let pack = generate_template(&opts).unwrap();
        let wp1 = pack.find_by_name("WP 1").unwrap();
        let wp2 = pack.find_by_name("WP 2").unwrap();
        assert_eq!(wp1.property("YPos").unwrap(), "2500.000");
        assert_eq!(wp2.property("YPos").unwrap(), "3200.000");
    }

    #[test]
    fn waypoint_display_follows_plane_until_overridden() {
        let mut opts = one_mig();
        opts.waypoint_altitude = 0.0;
        opts.seats[0].altitude = 4200.0;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                altitude: 0.0,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 2,
                altitude: 1800.0,
                ..OrderSpec::default()
            },
        ];
        assert_eq!(
            path_waypoint_display_m(&opts.seats, opts.waypoint_altitude),
            4200.0
        );
        assert_eq!(
            waypoint_display_altitude(&opts.seats, 1, opts.waypoint_altitude),
            4200.0
        );
        assert_eq!(
            waypoint_display_altitude(&opts.seats, 2, opts.waypoint_altitude),
            1800.0
        );
        opts.waypoint_altitude = 900.0;
        assert_eq!(
            waypoint_display_altitude(&opts.seats, 1, opts.waypoint_altitude),
            900.0
        );
        assert_eq!(
            waypoint_display_altitude(&opts.seats, 2, opts.waypoint_altitude),
            1800.0
        );
        let pack = generate_template(&opts).unwrap();
        assert_eq!(
            pack.find_by_name("WP 1").unwrap().property("YPos").unwrap(),
            "900.000"
        );
        assert_eq!(
            pack.find_by_name("WP 2").unwrap().property("YPos").unwrap(),
            "1800.000"
        );
    }

    #[test]
    fn ground_spawn_stores_engine_running() {
        assert_eq!(
            PlaneStart::stored_for_altitude(PlaneStart::Air.as_i32(), 0.0),
            PlaneStart::Running.as_i32()
        );
        assert_eq!(
            PlaneStart::stored_for_altitude(PlaneStart::Cold.as_i32(), 0.0),
            PlaneStart::Cold.as_i32()
        );
        assert_eq!(
            PlaneStart::stored_for_altitude(PlaneStart::Running.as_i32(), 2500.0),
            PlaneStart::Air.as_i32()
        );
    }

    #[test]
    fn insert_goto_waypoint_after_numbers_next_hop() {
        let mig = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("mig15bis"))
            .unwrap();
        let mut a = TemplateSeat::new(mig);
        a.orders = vec![OrderSpec {
            kind: OrderKind::GotoWaypoint,
            waypoint: 1,
            ..OrderSpec::default()
        }];
        a.events = vec![EventHook {
            kind: EntityEvent::OnKilled,
            then: EventThen::Order(0),
        }];
        let mut seats = vec![a];
        let idx = insert_goto_waypoint_after(&mut seats, 0, 0);
        assert_eq!(idx, 1);
        assert_eq!(seats[0].orders.len(), 2);
        assert_eq!(seats[0].orders[1].kind, OrderKind::GotoWaypoint);
        assert_eq!(seats[0].orders[1].waypoint, 2);
        assert_eq!(used_waypoint_count(&seats), 2);
        assert_eq!(seats[0].events[0].then, EventThen::Order(0));
    }

    #[test]
    fn load_round_trips_generated_four_migs() {
        let src = four_migs();
        let pack = generate_template(&src).unwrap();
        let loaded = load_template(&pack, &builtin_plane_catalog()).unwrap();
        assert!(loaded.native_format);
        assert!(
            loaded.warnings.is_empty(),
            "unexpected warnings: {:?}",
            loaded.warnings
        );
        let opts = loaded.options;
        assert_eq!(opts.seats.len(), 4);
        assert_eq!(opts.seats[0].role, FlightRole::Lead);
        assert_eq!(opts.seats[1].role, FlightRole::Follows(0));
        assert_eq!(opts.seats[2].role, FlightRole::Follows(0));
        assert_eq!(opts.seats[3].role, FlightRole::Follows(0));
        assert_eq!(opts.bring_up, BringUp::Activate);
        assert_eq!(opts.zone_coalition, ZoneCoalition::Western);
        assert!((opts.zone_in - AIR_ZONE_IN_M).abs() < 1.0);
        assert!((opts.zone_out - AIR_ZONE_OUT_M).abs() < 1.0);
        assert_eq!(opts.place_layout, PlaceLayout::InvertedVee);
        assert_eq!(opts.per_group, 4);
        let kinds: Vec<_> = opts.seats[0].orders.iter().map(|o| o.kind).collect();
        assert_eq!(kinds, vec![OrderKind::Formation, OrderKind::AttackArea]);
        assert_eq!(opts.seats[0].orders[0].formation_type, AIR_COLUMN_PAIRS);
        assert!(opts.seats[1].orders.is_empty());
        assert!(opts.seats[0].unit.script.contains("mig15bis"));
        assert_eq!(opts.seats[0].country, 501);
        assert!((opts.seats[0].altitude - 1000.0).abs() < 0.5);
    }

    #[test]
    fn load_round_trips_spawn_goto_and_rtb() {
        let mut opts = one_mig();
        opts.bring_up = BringUp::Spawn;
        opts.allow_multiple_spawns = true;
        opts.spawn_cooldown_min = 5.0;
        opts.seats[0].orders = vec![
            OrderSpec {
                kind: OrderKind::OnSpawned,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::GotoWaypoint,
                waypoint: 1,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::AttackArea,
                attack_area: 2000.0,
                time_s: 120.0,
                ..OrderSpec::default()
            },
            OrderSpec {
                kind: OrderKind::RtbOnZoneOut,
                ..OrderSpec::default()
            },
        ];
        opts.seats[0].events = vec![EventHook {
            kind: EntityEvent::OnPlaneDestroyed,
            then: EventThen::ForceComplete,
        }];
        let pack = generate_template(&opts).unwrap();
        let loaded = load_template(&pack, &builtin_plane_catalog()).unwrap();
        assert!(loaded.native_format);
        let got = loaded.options;
        assert_eq!(got.bring_up, BringUp::Spawn);
        assert!(got.allow_multiple_spawns);
        assert!((got.spawn_cooldown_min - 5.0).abs() < 0.1);
        let kinds: Vec<_> = got.seats[0].orders.iter().map(|o| o.kind).collect();
        assert!(kinds.contains(&OrderKind::OnSpawned));
        assert!(kinds.contains(&OrderKind::GotoWaypoint));
        assert!(kinds.contains(&OrderKind::AttackArea));
        assert!(kinds.contains(&OrderKind::RtbOnZoneOut));
        let area = got.seats[0]
            .orders
            .iter()
            .find(|o| o.kind == OrderKind::AttackArea)
            .unwrap();
        assert!((area.attack_area - 2000.0).abs() < 0.5);
        assert!(got.seats[0].events.iter().any(|e| {
            e.kind == EntityEvent::OnPlaneDestroyed && e.then == EventThen::ForceComplete
        }));
    }

    #[test]
    fn load_foreign_tank_platoon_rebuilds_from_units_and_orders() {
        let text = include_str!("../TemplateExamples/GroundUnits/DropIns/DPRK Tank Platoon.Group");
        let root = parse_group_file(text).unwrap();
        assert!(!looks_like_generated_template(&root));
        let loaded = load_template(&root, &bundled_catalog()).unwrap();
        assert!(!loaded.native_format);
        assert_eq!(loaded.options.seats.len(), 3);
        assert!(
            loaded
                .options
                .seats
                .iter()
                .all(|s| s.unit.script.contains("t34-85"))
        );
        assert_eq!(loaded.options.seats[0].country, 503);
        let area = loaded.options.seats[0]
            .orders
            .iter()
            .find(|o| o.kind == OrderKind::AttackArea)
            .expect("AttackArea kept");
        assert!((area.attack_area - 1500.0).abs() < 0.5);
        assert_eq!(area.shared_with, vec![1, 2]);
        assert!((loaded.options.zone_in - 7500.0).abs() < 1.0);
        assert!((loaded.options.zone_out - 8500.0).abs() < 1.0);
        assert_eq!(loaded.options.zone_coalition, ZoneCoalition::Both);
        assert_eq!(loaded.options.bring_up, BringUp::Activate);
        assert!(
            loaded
                .warnings
                .iter()
                .any(|w| w.contains("not in Template Builder format")),
            "{:?}",
            loaded.warnings
        );
        assert!(
            loaded.warnings.iter().any(|w| w.contains("icon")),
            "expected dropped icons, got {:?}",
            loaded.warnings
        );
        assert!(
            loaded
                .warnings
                .iter()
                .any(|w| w.contains("OnKilled") || w.contains("Damaged")),
            "expected dropped OnKilled → Damaged Counter, got {:?}",
            loaded.warnings
        );
        let rebuilt = generate_template(&loaded.options).unwrap();
        assert!(looks_like_generated_template(&rebuilt));
        assert!(rebuilt.find_by_name("ENABLE / PULSE IN").is_some());
        assert_eq!(rebuilt.count_block_type("Vehicle"), 3);
    }

    #[test]
    fn load_empty_group_is_an_error() {
        let mut root = Il2Entity::new("Group");
        root.set_name("Empty");
        assert!(load_template(&root, &[]).is_err());
    }

    fn targets_of(pack: &Il2Entity, id: i32) -> Vec<i32> {
        let mut out = None;
        pack.for_each(&mut |e| {
            if e.index == Some(id) {
                out = Some(e.targets.clone());
            }
        });
        out.unwrap_or_default()
    }

    #[test]
    fn cap_diamond_loops_at_low_priority_until_abort() {
        let mut opts = one_mig();
        let wing = opts.seats[0].clone();
        opts.seats[0].role = FlightRole::Lead;
        opts.seats.push(wing);
        opts.seats[1].role = FlightRole::Follows(0);
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Cap, 4_000.0).unwrap();
        // V-Form first, then the four corners and home.
        assert_eq!(opts.seats[0].orders.len(), 6);
        assert_eq!(opts.seats[0].orders[0].kind, OrderKind::Formation);
        assert_eq!(opts.seats[0].orders[0].formation_type, AIR_V_FORM);
        assert_eq!(opts.seats[0].orders[1].priority, 0);
        assert_eq!(opts.seats[0].orders[4].loop_to, Some(1));
        assert_eq!(opts.seats[0].orders[5].priority, 2);
        assert_eq!(opts.seats[1].orders.len(), 0);
        assert_eq!(opts.seats[1].events.len(), 5);
        assert!(
            opts.seats[1]
                .events
                .iter()
                .filter(|e| e.then != EventThen::AllDestroyed)
                .all(|e| e.then == EventThen::Order(5))
        );
        assert!(
            opts.seats[1]
                .events
                .iter()
                .any(|e| { e.kind == EntityEvent::OnKilled && e.then == EventThen::AllDestroyed })
        );

        let pack = generate_template(&opts).unwrap();
        let wp1 = pack.find_by_name("WP 1").unwrap();
        let wp4 = pack.find_by_name("WP 4").unwrap();
        let wp5 = pack.find_by_name("WP 5").unwrap();
        let goto4 = pack.find_by_name("Goto WP 4").unwrap();
        let ret = pack.find_by_name("Return to WP 1").unwrap();
        assert_eq!(wp1.property("Priority"), Some("0"));
        assert_eq!(wp5.property("Priority"), Some("2"));
        assert!(goto4.targets.contains(&wp4.index.unwrap()));
        assert!(!goto4.targets.contains(&wp1.index.unwrap()));
        assert!(wp4.targets.contains(&ret.index.unwrap()));
        assert!(!wp4.targets.contains(&wp1.index.unwrap()));
        assert_eq!(ret.targets, vec![wp1.index.unwrap()]);
        assert!(!wp1.targets.contains(&wp5.index.unwrap()));
        assert!(pack.find_by_name("Goto WP 1").is_some());
        assert!(pack.find_by_name("Goto WP 2").is_some());
        assert!(pack.find_by_name("Goto WP 3").is_some());
        assert!(pack.find_by_name("Goto WP 5").is_some());
        let (north, east) = (
            opts.seats[0].orders[2].wp_north_m.unwrap(),
            opts.seats[0].orders[2].wp_east_m.unwrap(),
        );
        let wp2 = pack.find_by_name("WP 2").unwrap();
        let x: f64 = wp2.property("XPos").unwrap().parse().unwrap();
        let z: f64 = wp2.property("ZPos").unwrap().parse().unwrap();
        assert!((x - (40_000.0 + f64::from(north))).abs() < 1.0);
        assert!((z - (40_000.0 + f64::from(east))).abs() < 1.0);
        assert!((east - 4_000.0).abs() < 1.0, "east point of the diamond");

        let force = pack
            .find_by_name("Force Complete - High")
            .unwrap()
            .index
            .unwrap();
        let once = pack.find_by_name("Go Home Once 1").unwrap();
        assert_eq!(once.block_type, "MCU_Counter");
        assert_eq!(once.property("Counter"), Some("1"));
        assert_eq!(once.property("Dropcount"), Some("0"));
        let home_goto = pack.find_by_name("Goto WP 5").unwrap();
        assert_eq!(once.targets, vec![home_goto.index.unwrap()]);
        let abort = entity_events(&pack)
            .into_iter()
            .find(|(ty, _)| *ty == 8)
            .expect("bingo guns")
            .1;
        assert_eq!(abort, once.index.unwrap());
        assert!(home_goto.targets.contains(&force));
        assert!(home_goto.targets.contains(&wp5.index.unwrap()));

        let loaded = load_template(&pack, &builtin_plane_catalog()).unwrap();
        assert!(loaded.native_format);
        let orders = &loaded.options.seats[0].orders;
        assert_eq!(orders.len(), 6);
        assert_eq!(orders[0].kind, OrderKind::Formation);
        assert_eq!(orders[0].formation_type, AIR_V_FORM);
        assert_eq!(orders[1].kind, OrderKind::GotoWaypoint);
        assert_eq!(orders[1].waypoint, 1);
        assert_eq!(orders[1].priority, 0);
        assert_eq!(orders[1].loop_to, None);
        assert_eq!(orders[2].waypoint, 2);
        assert_eq!(orders[2].loop_to, None);
        assert_eq!(orders[3].waypoint, 3);
        assert_eq!(orders[4].waypoint, 4);
        assert_eq!(orders[4].loop_to, Some(1));
        assert_eq!(orders[4].priority, 0);
        assert_eq!(orders[5].waypoint, 5);
        assert_eq!(orders[5].priority, 2);
        assert_eq!(orders[5].loop_to, None);
        // WP 1 sits on the default north line, so it keeps no explicit offset.
        // The east and south corners do not, and must come back.
        assert!((orders[2].wp_east_m.unwrap() - 4_000.0).abs() < 1.0);
        assert!(orders[3].wp_north_m.unwrap() < -1_000.0);
        // Lead and wingman both go home on WP 5 after loading.
        for seat in &loaded.options.seats {
            assert!(seat.events.iter().any(|e| {
                e.kind == EntityEvent::OnPlaneBingoMainMG && e.then == EventThen::Order(5)
            }));
            assert!(seat.events.iter().any(|e| {
                e.kind == EntityEvent::OnPlaneBingoFuel && e.then == EventThen::Order(5)
            }));
        }
    }

    #[test]
    fn an_order_added_to_a_lead_moves_its_wingmens_events_too() {
        // Erik's F86A5_CAP: a Formation added on top of the CAP left the
        // wingmen's Go Home on Goto WP 4.
        let mut opts = one_mig();
        let wing = opts.seats[0].clone();
        opts.seats[0].role = FlightRole::Lead;
        opts.seats.push(wing);
        opts.seats[1].role = FlightRole::Follows(0);
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Cap, 4_000.0).unwrap();
        // Take the Formation out and add it back the way the tree does.
        let form = opts.seats[0].orders[0].clone();
        with_flight_events(&mut opts.seats, 0, |orders, events| {
            orders.remove(0);
            for hook in events.iter_mut() {
                remap_event_then(&mut hook.then, 0);
            }
        });
        assert!(
            opts.seats[1]
                .events
                .iter()
                .any(|e| e.then == EventThen::Order(4))
        );
        // Put it back on top, as in Erik's package.
        with_flight_events(&mut opts.seats, 0, |orders, events| {
            orders.insert(0, form);
            for hook in events.iter_mut() {
                if let EventThen::Order(i) = &mut hook.then {
                    *i += 1;
                }
            }
            normalize_order_chain(orders, events, 0)
        });
        assert_eq!(opts.seats[0].orders[0].kind, OrderKind::Formation);
        for seat in &opts.seats {
            assert!(
                seat.events
                    .iter()
                    .filter(|e| e.then != EventThen::AllDestroyed)
                    .all(|e| e.then == EventThen::Order(5)),
                "{:?}",
                seat.events
            );
        }
        let pack = generate_template(&opts).unwrap();
        let wp3 = pack.find_by_name("WP 3").unwrap();
        let goto4 = pack.find_by_name("Goto WP 4").unwrap();
        assert!(
            wp3.targets.contains(&goto4.index.unwrap()),
            "the patrol goes on to WP 4"
        );
        assert!(pack.find_by_name("Go Home Once 1 WP 4").is_none());
    }

    #[test]
    fn nato_cap_zone_watches_dprk() {
        let plane = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("f51d"))
            .expect("F-51D");
        let mut opts = TemplateOptions::default();
        opts.seats = vec![TemplateSeat::new(plane)];
        opts.seats[0].country = 601;
        opts.waypoint_count = 0;
        opts.zone_coalition = ZoneCoalition::Western;
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Cap, 4_000.0).unwrap();
        let pack = generate_template(&opts).unwrap();
        assert_eq!(
            pack.find_by_name("Zone IN")
                .unwrap()
                .property("PlaneCoalitions"),
            Some("[1]")
        );
        assert_eq!(
            pack.find_by_name("Zone Out")
                .unwrap()
                .property("PlaneCoalitions"),
            Some("[1]")
        );
        let loaded = load_template(&pack, &builtin_plane_catalog()).unwrap();
        assert_eq!(loaded.options.zone_coalition, ZoneCoalition::Eastern);
    }

    /// A strike whose Time on Target starts on "Proximity over target": the
    /// default until 2026-12-16, still offered in the Time on Target panel.
    fn proximity_strike_orders(western: bool, script: &str, skill: i32) -> Vec<OrderSpec> {
        let geo = strike_geometry(western, STRIKE_START_M);
        let order = |kind| OrderSpec {
            kind,
            ..OrderSpec::default()
        };
        let mut form = order(OrderKind::Formation);
        form.formation_type = air_formation_id(script);
        let mut attack = order(OrderKind::AttackArea);
        attack.priority = 2;
        attack.time_s = strike_window_s(skill);
        attack.set_attack_area_target(AttackAreaTarget::Ground);
        let mut tot = order(OrderKind::TimeOnTarget);
        tot.time_s = STRIKE_TOT_S;
        tot.proximity_start = true;
        vec![
            form,
            placed_goto(1, 1, geo.ip_north, geo.ip_east, None),
            attack,
            tot,
            placed_goto(2, 2, geo.start_north, geo.start_east, None),
            order(OrderKind::MissionComplete),
        ]
    }

    fn flight_of(script_id: &str, country: i32, ships: usize) -> TemplateOptions {
        let unit = bundled_catalog()
            .into_iter()
            .find(|u| crate::model_spec::script_id(&u.script) == script_id)
            .unwrap_or_else(|| panic!("{script_id} in the bundled catalog"));
        let mut opts = TemplateOptions::default();
        for _ in 0..ships {
            append_seat(&mut opts.seats, unit.clone(), ships as u32);
        }
        for (i, seat) in opts.seats.iter_mut().enumerate() {
            seat.country = country;
            seat.role = if i == 0 {
                FlightRole::Lead
            } else {
                FlightRole::Follows(0)
            };
        }
        apply_formation_numbers(&mut opts.seats, 0, ships as u32);
        opts.zone_out_enabled = false;
        opts
    }

    /// The shape of an order chain that the Strike button and a saved
    /// package must share.
    fn recipe(orders: &[OrderSpec]) -> Vec<String> {
        orders
            .iter()
            .map(|o| match o.kind {
                OrderKind::Formation => format!("form {}", o.formation_type),
                OrderKind::GotoWaypoint => {
                    format!("wp {} area {:?} prio {}", o.waypoint, o.wp_area_m, o.priority)
                }
                OrderKind::AttackArea => format!(
                    "attack {} {} {} {} {} {}",
                    o.attack_area, o.time_s, o.priority, o.attack_air, o.attack_ground,
                    o.attack_g_targets
                ),
                OrderKind::TimeOnTarget => {
                    format!("tot {} {} {}", o.time_s, o.bingo_exit, o.bingo_guns)
                }
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn strike_picks_the_light_or_the_heavy_method_by_aircraft() {
        for (id, country, saved) in [
            ("f51d", 601, f51_close_support()),
            ("yak9p", 502, yak_light_strike()),
        ] {
            let mut opts = flight_of(id, country, 4);
            apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
            let lead = &opts.seats[0];
            // The saved package, plus Force Complete and a pause before it
            // re-forms (from the IL-10 raid).
            let mut ours = recipe(&lead.orders);
            assert_eq!(ours.remove(5), "ForceComplete");
            assert_eq!(ours.remove(5), "Timer");
            assert_eq!(ours, recipe(&saved.seats[0].orders), "{id}");
            assert!(lead.orders[4].leg_failsafes);
            assert_eq!(TotStart::of(&lead.orders[4]), TotStart::Waypoint);
            assert_eq!((lead.abort_losses, lead.abort_on_damage), (2, false), "{id}");
            assert_eq!(lead.engage_enemy_m, 0.0, "fighting aircraft is an option");
            let pack = generate_template(&opts).unwrap();
            let mut names = Vec::new();
            pack.for_each(&mut |e| names.extend(e.name().map(str::to_string)));
            assert!(
                !names
                    .iter()
                    .any(|n| n.starts_with(TOT_PROX) || n.starts_with("Engage")),
                "{id}: {names:?}"
            );
        }
        let mut heavy = flight_of("simpleb29", 601, 4);
        apply_mission_package(&mut heavy.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        let tot = heavy.seats[0]
            .orders
            .iter()
            .find(|o| o.kind == OrderKind::TimeOnTarget)
            .unwrap();
        assert_eq!(TotStart::of(tot), TotStart::BombsAway);
        assert!(!tot.leg_failsafes);
    }

    #[test]
    fn light_strike_wiring_round_trips_and_is_retimed_on_the_map() {
        let mut opts = flight_of("il10", 502, 4);
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        let pack = generate_template(&opts).unwrap();
        let id = |name: &str| pack.find_by_name(name).unwrap().index.unwrap();
        let to = |name: &str, target: &str| {
            assert!(
                pack.find_by_name(name).unwrap().targets.contains(&id(target)),
                "{name} -> {target}"
            );
        };
        // The waypoint on the target starts both, and ends the way out.
        to("WP 3", "AttackArea 1");
        to("WP 3", "Time on Target 1");
        to("WP 3", "Deactivate FAILSAFE IP");
        assert!(!pack.find_by_name("WP 1").unwrap().targets.contains(&id("Deactivate FAILSAFE IP")));
        to("Goto WP 1", "FAILSAFE IP");
        to("FAILSAFE IP", "Goto WP 2");
        to("Goto WP 2", "FAILSAFE WP2");
        to("FAILSAFE WP2", "MISSION END");
        to("WP 2", "Deactivate FAILSAFE WP2");
        let scrub = pack.find_by_name("Scrub WP 1").unwrap();
        assert_eq!(scrub.targets, vec![id("WP 1"), id("WP 3")]);
        let abort = pack.find_by_name("Scrub Route").unwrap();
        for name in ["WP 1", "WP 3", "FAILSAFE IP", "Time on Target 1"] {
            assert!(abort.targets.contains(&id(name)), "abort scrubs {name}");
        }
        let loaded = load_template(&pack, &bundled_catalog()).unwrap();
        assert_eq!(
            recipe(&loaded.options.seats[0].orders),
            recipe(&opts.seats[0].orders)
        );
        assert!(loaded.options.seats[0].orders[4].leg_failsafes);
        assert!(
            loaded.warnings.iter().all(|w| !w.contains("FAILSAFE")),
            "{:?}",
            loaded.warnings
        );
        // A long route on the map: twice the way out, all the way to the target.
        let mut placed = pack.clone();
        let pose = StrikePose {
            target_x: 200_000.0,
            target_z: 150_000.0,
            start_x: 260_000.0,
            start_z: 150_000.0,
            ip_x: 220_000.0,
            ip_z: 150_000.0,
        };
        assert!(place_strike_at(&mut placed, pose));
        let time = |name: &str| -> f64 {
            placed.find_by_name(name).unwrap().property("Time").unwrap().parse().unwrap()
        };
        let speed: f64 = placed.find_by_name("WP 1").unwrap().property("Speed").unwrap().parse().unwrap();
        assert!((time("FAILSAFE IP") - failsafe_seconds(60_000.0, speed, 2.0)).abs() < 0.05);
        assert!((time("FAILSAFE WP2") - failsafe_seconds(60_000.0, speed, 3.0)).abs() < 0.05);
        // A package saved without failsafes is written as it was.
        let plain = generate_template(&f51_close_support()).unwrap();
        assert!(plain.find_by_name("FAILSAFE IP").is_none());
        assert!(plain.find_by_name(WP2_PROX).is_none());
        let again = load_template(&plain, &bundled_catalog()).unwrap();
        assert!(again.options.seats[0].orders.iter().all(|o| !o.leg_failsafes));
    }

    /// Clock and links only: a flight that never reaches a waypoint still
    /// turns for home and the sortie still ends.
    #[test]
    fn a_light_strike_that_misses_every_waypoint_still_ends() {
        use crate::airtask::logic_sim::{Off, Sim};
        let mut opts = flight_of("f51d", 601, 4);
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        let mut pack = generate_template(&opts).unwrap();
        // Nothing arrives anywhere.
        pack.for_each_mut(&mut |e| {
            if e.block_type == "MCU_Waypoint" || e.block_type == "MCU_Proximity" {
                e.set_targets(Vec::new());
            }
        });
        for off in [Off::Pause, Off::Cancel] {
            let mut sim = Sim::new(&pack, off, false);
            sim.pulse(sim.id("MISSION BEGIN"));
            sim.run(20_000.0);
            assert_eq!(sim.fired("Goto WP 2"), 1, "{off:?}");
            assert_eq!(sim.fired("MISSION END"), 1, "{off:?}");
        }
    }

    #[test]
    fn two_light_flights_each_go_home_before_the_mission_ends() {
        let mut opts = flight_of("f51d", 601, 4);
        opts.seats[2].role = FlightRole::Lead;
        opts.seats[3].role = FlightRole::Follows(2);
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        apply_mission_package(&mut opts.seats, 2, MissionPackage::Strike, 4_000.0).unwrap();
        let pack = generate_template(&opts).unwrap();
        let all = pack.find_by_name(FLIGHTS_HOME).expect("one gate for both flights");
        assert_eq!(all.property("Counter"), Some("2"));
        let end = pack.find_by_name("MISSION END").unwrap().index.unwrap();
        assert_eq!(all.targets, vec![end]);
        pack.for_each(&mut |e| {
            if e.name().is_some_and(|n| n.starts_with("Mission Complete") || n.starts_with(WP2_PROX))
            {
                assert!(!e.targets.contains(&end), "{:?}", e.name());
            }
        });
    }

    #[test]
    fn a_flight_with_a_farther_target_gets_the_time_to_reach_it() {
        let mut opts = flight_of("f51d", 601, 4);
        opts.seats[2].role = FlightRole::Lead;
        opts.seats[3].role = FlightRole::Follows(2);
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        apply_mission_package(&mut opts.seats, 2, MissionPackage::Strike, 4_000.0).unwrap();
        let mut pack = generate_template(&opts).unwrap();
        let pose = StrikePose {
            target_x: 200_000.0,
            target_z: 150_000.0,
            start_x: 170_000.0,
            start_z: 150_000.0,
            ip_x: 192_000.0,
            ip_z: 150_000.0,
        };
        assert!(place_strike_at(&mut pack, pose));
        let times = |g: &Il2Entity| {
            let mut out = Vec::new();
            g.for_each(&mut |e| {
                if e.block_type == "MCU_Timer" && e.name().is_some_and(|n| n.starts_with("FAILSAFE")) {
                    let time: f64 = e.property("Time").unwrap().parse().unwrap();
                    out.push((e.name().unwrap().to_string(), time));
                }
            });
            out.sort_by(|a, b| a.0.cmp(&b.0));
            out
        };
        let before = times(&pack);
        place_flight_attack_areas(&mut pack, &[(1, 240_000.0, 150_000.0)]);
        let after = times(&pack);
        let speed: f64 = pack.find_by_name("WP 1").unwrap().property("Speed").unwrap().parse().unwrap();
        // 22 km to the IP and 48 km on to the target; 70 km home.
        let want = [
            failsafe_seconds(70_000.0, speed, 2.0),
            failsafe_seconds(70_000.0, speed, 3.0),
        ];
        let moved: Vec<f64> = before
            .iter()
            .zip(&after)
            .filter(|(b, a)| a.1 > b.1 + 1.0)
            .map(|(_, a)| a.1)
            .collect();
        assert_eq!(moved.len(), 2, "one flight only: {before:?} {after:?}");
        // The second flight starts a few hundred metres from the first.
        for (got, want) in moved.iter().zip(want) {
            assert!((got - want).abs() < want * 0.03, "{got} {want}");
        }
    }

    #[test]
    fn a_saved_strike_is_made_to_end_once() {
        let mut opts = flight_of("f51d", 601, 4);
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        let new = generate_template(&opts).unwrap();
        let mut old = new.clone();
        assert_eq!(end_strikes_once(&mut old), 0, "a new one has it");
        // As written before 2026-12-17.
        let ids: Vec<i32> = [END_ONCE_OFF, END_ONCE_ON]
            .iter()
            .filter_map(|n| new.find_by_name(n)?.index)
            .collect();
        old.for_each_mut(&mut |e| {
            e.children.retain(|c| !c.index.is_some_and(|id| ids.contains(&id)));
            if e.targets.iter().any(|id| ids.contains(id)) {
                let kept = e.targets.iter().copied().filter(|id| !ids.contains(id)).collect();
                e.set_targets(kept);
            }
        });
        let mut root = Il2Entity::new("Group");
        root.children = vec![old.clone()];
        assert_eq!(end_strikes_once(&mut root), 1);
        let end = root.find_by_name("MISSION END").unwrap();
        let off = root.find_by_name(END_ONCE_OFF).unwrap();
        assert!(end.targets.contains(&off.index.unwrap()));
        assert_eq!(off.targets, vec![end.index.unwrap()]);
        // Back in the Builder it is nothing to warn about.
        let loaded = load_template(&new, &bundled_catalog()).unwrap();
        assert!(!loaded.warnings.iter().any(|w| w.contains("End Once")), "{:?}", loaded.warnings);
        // A patrol and several flights are left as they are.
        let mut cap = flight_of("f86a5", 601, 4);
        apply_mission_package(&mut cap.seats, 0, MissionPackage::Cap, 4_000.0).unwrap();
        assert!(generate_template(&cap).unwrap().find_by_name(END_ONCE_OFF).is_none());
    }

    #[test]
    fn a_saved_home_proximity_counts_the_height() {
        let mut opts = flight_of("f51d", 601, 4);
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        let mut pack = generate_template(&opts).unwrap();
        let home = pack.find_by_name("WP 2").unwrap().index;
        pack.for_each_mut(&mut |e| {
            if e.index == home {
                e.set_property("Area", "1900");
            } else if e.name() == Some(WP2_PROX) {
                e.set_property("YPos", "1500.000");
                e.set_property("Distance", "2000");
            }
        });
        assert_eq!(repair_home_prox(&mut pack), 1);
        assert_eq!(pack.find_by_name(WP2_PROX).unwrap().property("Distance"), Some("2500"));
        assert_eq!(repair_home_prox(&mut pack), 0);
    }

    #[test]
    fn a_proximity_started_strike_keeps_its_wiring() {
        let plane = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("f51d"))
            .expect("F-51D");
        let mut opts = TemplateOptions::default();
        opts.seats = vec![TemplateSeat::new(plane)];
        opts.seats[0].country = 601;
        opts.seats[0].skill = 2;
        opts.waypoint_count = 0;
        let applied =
            apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        assert!(applied.disable_zone_out);
        assert!(applied.detail.contains("Loadout"), "{}", applied.detail);
        opts.seats[0].orders = proximity_strike_orders(true, &opts.seats[0].unit.script, 2);
        opts.zone_out_enabled = false;
        assert_ne!(opts.seats[0].payload_id, 0);
        assert!((opts.seats[0].altitude - AIR_START_ALTITUDE_M).abs() < 0.1);
        assert_eq!(opts.seats[0].start_type, PlaneStart::Air.as_i32());
        let window = strike_window_s(opts.seats[0].skill);
        let orders = &opts.seats[0].orders;
        assert_eq!(orders[0].kind, OrderKind::Formation);
        assert_eq!(orders[0].formation_type, AIR_COLUMN_PAIRS);
        assert_eq!(orders[1].kind, OrderKind::GotoWaypoint);
        assert_eq!(orders[1].priority, 1);
        assert_eq!(orders[2].kind, OrderKind::AttackArea);
        assert_eq!(orders[2].priority, 2);
        assert!((orders[2].time_s - window).abs() < 0.1);
        assert!((orders[2].attack_area - 3000.0).abs() < 0.1);
        assert!(orders[2].attack_ground);
        assert!(!orders[2].attack_air);
        assert!(!orders[2].attack_g_targets);
        assert_eq!(orders[3].kind, OrderKind::TimeOnTarget);
        assert!((orders[3].time_s - STRIKE_TOT_S).abs() < 0.1);
        assert_eq!(orders[4].kind, OrderKind::GotoWaypoint);
        assert_eq!(orders[4].priority, 2);
        assert_eq!(orders[5].kind, OrderKind::MissionComplete);
        let geo = strike_geometry(true, STRIKE_START_M);
        assert!(strike_turn_deg(geo) >= 30.0, "{}", strike_turn_deg(geo));
        let ip_d = orders[1]
            .wp_north_m
            .unwrap()
            .hypot(orders[1].wp_east_m.unwrap());
        assert!((ip_d - STRIKE_IP_M).abs() < 1.0, "{ip_d}");
        assert!((orders[4].wp_north_m.unwrap() - geo.start_north).abs() < 1.0);
        assert_eq!(opts.seats[0].events.len(), 1);
        assert_eq!(opts.seats[0].events[0].kind, EntityEvent::OnKilled);
        assert_eq!(opts.seats[0].events[0].then, EventThen::AllDestroyed);
        let laid = order_tree_layout(orders, &opts.seats[0].events);
        let attack_col = &laid[2];
        let labels: Vec<_> = attack_col
            .iter()
            .map(|n| match n {
                OrderTreeNode::Event(ei) => opts.seats[0].events[*ei].kind.label().to_string(),
                OrderTreeNode::Order(oi) => orders[*oi].kind.label().to_string(),
                OrderTreeNode::Trigger(_) => "Trigger".to_string(),
                OrderTreeNode::Exit(_) => "Exit".to_string(),
            })
            .collect();
        assert_eq!(labels, vec!["AttackArea", "Time on Target"]);

        let pack = generate_template(&opts).unwrap();
        assert!(pack.find_by_name("STRIKE END").is_none());
        let hub = pack.find_by_name("MISSION END").unwrap();
        let wipe = pack.find_by_name(ALL_DESTROYED).unwrap();
        assert_eq!(wipe.block_type, "MCU_Counter");
        assert_eq!(wipe.property("Counter"), Some("1"));
        assert_eq!(wipe.property("Dropcount"), Some("0"));
        assert_eq!(wipe.targets, vec![hub.index.unwrap()]);
        let destroyed = entity_events(&pack)
            .into_iter()
            .filter(|(t, tar)| *t == 13 && *tar == wipe.index.unwrap())
            .count();
        assert_eq!(destroyed, 1);
        let ip = pack.find_by_name("WP 1").unwrap();
        let home = pack.find_by_name("WP 2").unwrap();
        let attack_delay = pack.find_by_name("AttackArea 1").unwrap();
        let tot = pack.find_by_name("Time on Target 1").unwrap();
        let home_goto = pack.find_by_name("Goto WP 2").unwrap();
        let ip_goto = pack.find_by_name("Goto WP 1").unwrap();
        assert_eq!(tot.property("Time"), Some("480"));
        assert!(ip.targets.contains(&attack_delay.index.unwrap()));
        assert!(
            !ip.targets.contains(&tot.index.unwrap()),
            "the IP must not start Time on Target, got {:?}",
            ip.targets
        );
        assert!(
            !attack_delay.targets.contains(&tot.index.unwrap()),
            "AttackArea and Time on Target are not in series"
        );
        assert!(
            tot.targets.contains(&home_goto.index.unwrap()),
            "Time on Target must start the home Goto, got {:?}",
            tot.targets
        );
        assert!(!ip.targets.contains(&home.index.unwrap()));
        let done = pack.find_by_name("Mission Complete 1").unwrap();
        assert!(home.targets.contains(&done.index.unwrap()));
        assert!(pack.find_by_name("OnAreaAttacked 1").is_none());
        assert!(pack.find_by_name("Go Home Once 1").is_none());
        let events = entity_events(&pack);
        assert!(
            events.iter().all(|(ty, _)| *ty == 13),
            "only OnKilled is wired, got {events:?}"
        );
        let fail_ip = pack.find_by_name("FAILSAFE IP").unwrap();
        let fail_wp2 = pack.find_by_name("FAILSAFE WP2").unwrap();
        let scrub = pack.find_by_name("Scrub WP 1").unwrap();
        assert!(ip_goto.targets.contains(&fail_ip.index.unwrap()));
        assert!(ip_goto.targets.contains(&ip.index.unwrap()));
        assert!(fail_ip.targets.contains(&home_goto.index.unwrap()));
        assert!(fail_ip.targets.contains(&scrub.index.unwrap()));
        // Activate / Deactivate reach MCUs through Targets (developers' files).
        assert_eq!(scrub.targets, vec![ip.index.unwrap()]);
        assert!(scrub.objects.is_empty());
        let off_ip = pack.find_by_name("Deactivate FAILSAFE IP").unwrap();
        assert!(ip.targets.contains(&off_ip.index.unwrap()));
        assert_eq!(off_ip.targets, vec![fail_ip.index.unwrap()]);
        assert!(off_ip.objects.is_empty());
        assert!(home_goto.targets.contains(&fail_wp2.index.unwrap()));
        assert!(fail_wp2.targets.contains(&hub.index.unwrap()));
        let off_wp2 = pack.find_by_name("Deactivate FAILSAFE WP2").unwrap();
        assert!(home.targets.contains(&off_wp2.index.unwrap()));
        assert_eq!(off_wp2.targets, vec![fail_wp2.index.unwrap()]);
        assert!(off_wp2.objects.is_empty());
        let speed: f64 = ip.property("Speed").unwrap().parse().unwrap();
        let (ix0, iz0) = ip.pos_xz().unwrap();
        let (hx0, hz0) = home.pos_xz().unwrap();
        let expect_ip = failsafe_seconds((ix0 - hx0).hypot(iz0 - hz0), speed, 2.0);
        let got_ip: f64 = fail_ip.property("Time").unwrap().parse().unwrap();
        assert!((got_ip - expect_ip).abs() < 0.05, "{got_ip} vs {expect_ip}");
        let force = pack
            .find_by_name("Force Complete - High")
            .unwrap()
            .index
            .unwrap();
        assert!(
            !home_goto.targets.contains(&force),
            "home Goto must not pulse Force Complete with the waypoint, got {:?}",
            home_goto.targets
        );
        assert!(home_goto.targets.contains(&home.index.unwrap()));
        assert!(done.targets.contains(&hub.index.unwrap()));
        let end_orders = pack.find_by_name("MISSION END ORDERS").unwrap();
        assert!(
            end_orders.targets.contains(&force),
            "Force Complete runs from mission cleanup after arrival"
        );
        let (hx, hz) = home.pos_xz().unwrap();
        let (ix, iz) = ip.pos_xz().unwrap();
        let mut plane_at_home = false;
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                assert_eq!(e.property("StartType"), Some("0"));
                assert_eq!(e.property("YPos"), Some("1500.000"));
                let (px, pz) = e.pos_xz().unwrap();
                plane_at_home = (px - hx).abs() < 1.0 && (pz - hz).abs() < 1.0;
                let yori: f64 = e.property("YOri").unwrap().parse().unwrap();
                let face = heading_toward(px, pz, ix, iz);
                let gap = (yori - face).rem_euclid(360.0);
                assert!(
                    gap < 1.0 || gap > 359.0,
                    "formation faces the IP, {yori} vs {face}"
                );
            }
        });
        assert!(plane_at_home, "final waypoint is the aircraft start");
        let (ix, iz) = ip.pos_xz().unwrap();
        let ip_world = (ix - ORIGIN_X).hypot(iz - ORIGIN_Z);
        assert!((ip_world - f64::from(STRIKE_IP_M)).abs() < 1.0);
        let zone_in = pack.find_by_name("Zone IN").unwrap();
        let (zx, zz) = zone_in.pos_xz().unwrap();
        assert!((zx - ORIGIN_X).abs() < 1.0 && (zz - ORIGIN_Z).abs() < 1.0);
        let end = pack.find_by_name("MISSION END").unwrap().index.unwrap();
        assert!(
            !pack
                .find_by_name("Zone Out")
                .unwrap()
                .targets
                .contains(&end)
        );
        let form = pack.find_by_name("Formation").unwrap();
        assert_eq!(form.property("FormationType"), Some("4"));
        assert_eq!(form.property("FormationDensity"), Some("2"));
        assert_eq!(form.property("FlightSize"), Some("1"));
        assert_eq!(form.property("WaitForWingmen"), Some("1"));
        assert_eq!(form.objects.len(), 1);
        let linked = form.objects[0];
        let mut saw_plane = false;
        let mut saw_entity = false;
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                let link: i32 = e.property("LinkTrId").unwrap().parse().unwrap();
                assert_eq!(link, linked);
                saw_plane = true;
            }
            if e.index == Some(linked) {
                assert_eq!(e.block_type, "MCU_TR_Entity");
                saw_entity = true;
            }
        });
        assert!(
            saw_plane && saw_entity,
            "formation Objects is the plane entity"
        );
        let prox = pack.find_by_name("Time on Target Prox").unwrap();
        assert_eq!(prox.block_type, "MCU_Proximity");
        assert_eq!(prox.property("Distance"), Some("1500"));
        assert_eq!(prox.property("Closer"), Some("1"));
        assert_eq!(prox.property("PlaneCoalitions"), Some("[2]"));
        assert_eq!(prox.property("YPos"), Some("1500.000"));
        let mark = pack.find_by_name("Fake Object").unwrap();
        assert_eq!(mark.block_type, "Vehicle");
        assert!(
            mark.property("Model")
                .is_some_and(|m| m.contains("fake_object.mgm") && !m.contains("primary")),
            "{:?}",
            mark.property("Model")
        );
        assert_eq!(mark.property("Country"), Some("501"));
        let mark_entity: i32 = mark.property("LinkTrId").unwrap().parse().unwrap();
        assert_eq!(prox.objects, vec![linked, mark_entity]);
        assert!(
            pack.find_by_name("PULSE OUT")
                .unwrap()
                .targets
                .contains(&prox.index.unwrap())
        );
        let deactivate = pack.find_by_name("Deactivate Units").unwrap();
        assert!(deactivate.targets.contains(&prox.index.unwrap()));
        assert!(deactivate.objects.contains(&mark_entity));
        assert!(
            pack.find_by_name("Activate Units")
                .unwrap()
                .objects
                .contains(&mark_entity)
        );
        assert!(prox.targets.contains(&tot.index.unwrap()));
        let off_prox = pack.find_by_name("Deactivate Time on Target Prox").unwrap();
        assert!(prox.targets.contains(&off_prox.index.unwrap()));
        assert_eq!(off_prox.targets, vec![prox.index.unwrap()]);
        assert!(off_prox.objects.is_empty());
        let home_prox = pack.find_by_name("WP 2 Prox").unwrap();
        assert_eq!(home_prox.block_type, "MCU_Proximity");
        let (hpx, hpz) = home_prox.pos_xz().unwrap();
        assert!(
            (hpx - hx).abs() < 1.0 && (hpz - hz).abs() < 1.0,
            "WP 2 Prox sits on WP 2, got {hpx},{hpz} vs {hx},{hz}"
        );
        assert_eq!(home_prox.property("YPos"), Some("1500.000"));
        assert_eq!(home_prox.property("Closer"), Some("1"));
        assert_eq!(
            home_prox.property("PlaneCoalitions"),
            None,
            "with a side set, any friendly near the lead ends the strike"
        );
        let bubble = waypoint_bubble_m(home);
        assert_eq!(bubble, Some(300.0));
        // 100 m outside the waypoint, seen from the flight's height.
        let expect_dist = format!("{:.0}", (bubble.unwrap_or(0.0) + 100.0).hypot(1500.0));
        assert_eq!(home_prox.property("Distance"), Some(expect_dist.as_str()));
        let mut bare = Il2Entity::new("MCU_Waypoint");
        assert!(waypoint_bubble_m(&bare).is_none());
        assert_eq!(waypoint_bubble_m(&bare).unwrap_or(0.0) + 100.0, 100.0);
        bare.set_property("Radius", "250");
        assert_eq!(waypoint_bubble_m(&bare).unwrap(), 250.0);
        bare.set_property("Area", "300");
        assert_eq!(
            waypoint_bubble_m(&bare).unwrap(),
            300.0,
            "Area is the radius; Radius is only a fallback"
        );
        let home_mark = pack.find_by_name("Fake Object WP2").unwrap();
        assert_eq!(home_mark.block_type, "Vehicle");
        assert_eq!(home_mark.property("Country"), Some("601"));
        assert_ne!(home_mark.property("Country"), Some("501"));
        let home_mark_entity: i32 = home_mark.property("LinkTrId").unwrap().parse().unwrap();
        assert_eq!(home_prox.objects, vec![linked, home_mark_entity]);
        assert!(
            !pack
                .find_by_name("PULSE OUT")
                .unwrap()
                .targets
                .contains(&home_prox.index.unwrap()),
            "PULSE OUT must not arm WP 2 Prox"
        );
        assert!(
            home_goto.targets.contains(&home_prox.index.unwrap()),
            "Goto WP 2 arms WP 2 Prox, got {:?}",
            home_goto.targets
        );
        let off_home = pack.find_by_name("Deactivate WP 2 Prox").unwrap();
        assert!(home_prox.targets.contains(&hub.index.unwrap()));
        assert!(home_prox.targets.contains(&off_home.index.unwrap()));
        assert_eq!(off_home.targets, vec![home_prox.index.unwrap()]);
        assert!(off_home.objects.is_empty());
        assert!(
            home_prox.targets.contains(&off_wp2.index.unwrap()),
            "arrival must cancel FAILSAFE WP2 so MISSION END pulses once"
        );
        assert!(deactivate.targets.contains(&home_prox.index.unwrap()));
        assert!(deactivate.objects.contains(&home_mark_entity));
        assert!(
            pack.find_by_name("Activate Units")
                .unwrap()
                .objects
                .contains(&home_mark_entity)
        );
        let area = pack.find_by_name("AttackArea").unwrap();
        assert_eq!(area.property("Priority"), Some("2"));
        assert_eq!(area.property("Time"), Some("240"));
        assert_eq!(area.property("AttackGround"), Some("1"));
        assert_eq!(area.property("AttackGTargets"), Some("0"));
        assert!(pack.find_by_name("Goto WP 1").is_some());
        assert!(pack.find_by_name("Goto WP 2").is_some());
        assert!(pack.find_by_name("Return to WP 1").is_none());
        let loaded = load_template(&pack, &builtin_plane_catalog()).unwrap();
        assert_eq!(loaded.options.seats.len(), 1);
        let kinds: Vec<_> = loaded.options.seats[0]
            .orders
            .iter()
            .map(|o| o.kind.label())
            .collect::<Vec<_>>();
        assert_eq!(
            kinds,
            vec![
                "Formation",
                "Goto WP",
                "AttackArea",
                "Time on Target",
                "Goto WP",
                "Mission Complete",
            ],
            "{kinds:?}"
        );
        let loaded_orders = &loaded.options.seats[0].orders;
        assert_eq!(loaded_orders[1].waypoint, 1);
        assert_eq!(loaded_orders[1].loop_to, None);
        assert_eq!(loaded_orders[2].priority, 2);
        assert_eq!(loaded_orders[3].kind, OrderKind::TimeOnTarget);
        assert!(loaded_orders[3].proximity_start);
        assert!((loaded_orders[3].time_s - STRIKE_TOT_S).abs() < 0.1);
        assert_eq!(loaded_orders[4].kind, OrderKind::GotoWaypoint);
        assert_eq!(loaded_orders[4].waypoint, 2);
        assert_eq!(loaded_orders[4].priority, 2);
        assert_eq!(loaded_orders[4].loop_to, None);
        assert!(
            loaded.options.seats[0]
                .events
                .iter()
                .all(|e| { e.kind == EntityEvent::OnKilled && e.then == EventThen::AllDestroyed })
        );
        assert!(
            loaded.warnings.iter().all(|w| {
                !w.contains("FAILSAFE")
                    && !w.contains("Time on Target Prox")
                    && !w.contains("WP 2 Prox")
                    && !w.contains("Fake Object")
            }),
            "{:?}",
            loaded.warnings
        );

        opts.bring_up = BringUp::Spawn;
        let spawned = generate_template(&opts).unwrap();
        let spawned_mark: i32 = spawned
            .find_by_name("Fake Object WP2")
            .unwrap()
            .property("LinkTrId")
            .unwrap()
            .parse()
            .unwrap();
        assert!(
            spawned
                .find_by_name("Trigger Spawner")
                .unwrap()
                .objects
                .contains(&spawned_mark)
        );
        assert!(
            spawned
                .find_by_name("Trigger Delete")
                .unwrap()
                .objects
                .contains(&spawned_mark)
        );
        assert!(
            spawned
                .find_by_name("Deactivate Units")
                .unwrap()
                .objects
                .contains(&spawned_mark)
        );

        let dprk = strike_geometry(false, STRIKE_START_M);
        assert!(dprk.start_north > 0.0 && dprk.start_east.abs() < 1.0);
        assert!(strike_turn_deg(dprk) >= 30.0);

        let mut moved = pack.clone();
        assert!(place_strike_at(
            &mut moved,
            StrikePose {
                target_x: 100_000.0,
                target_z: 100_000.0,
                start_x: 160_000.0,
                start_z: 100_000.0,
                ip_x: 108_000.0,
                ip_z: 100_000.0,
            },
        ));
        let far: f64 = moved
            .find_by_name("FAILSAFE IP")
            .unwrap()
            .property("Time")
            .unwrap()
            .parse()
            .unwrap();
        assert!(far > got_ip, "a longer IP leg lengthens FAILSAFE IP");
        let (px, pz) = moved
            .find_by_name("Time on Target Prox")
            .unwrap()
            .pos_xz()
            .unwrap();
        assert!((px - 100_000.0).abs() < 1.0 && (pz - 100_000.0).abs() < 1.0);
        let (mx, mz) = moved.find_by_name("Fake Object").unwrap().pos_xz().unwrap();
        assert!((mx - 100_000.0).abs() < 1.0 && (mz - 100_000.0).abs() < 1.0);
        let (ex, ez) = moved
            .find_by_name("Fake Object entity")
            .unwrap()
            .pos_xz()
            .unwrap();
        assert!((ex - 100_000.0).abs() < 1.0 && (ez - 100_000.0).abs() < 1.0);
        let (wpx, wpz) = moved.find_by_name("WP 2 Prox").unwrap().pos_xz().unwrap();
        assert!(
            (wpx - 160_000.0).abs() < 1.0 && (wpz - 100_000.0).abs() < 1.0,
            "WP 2 Prox follows the placed home waypoint"
        );
        let (fx, fz) = moved
            .find_by_name("Fake Object WP2")
            .unwrap()
            .pos_xz()
            .unwrap();
        assert!((fx - 160_000.0).abs() < 1.0 && (fz - 100_000.0).abs() < 1.0);
        let (fe_x, fe_z) = moved
            .find_by_name("Fake Object WP2 entity")
            .unwrap()
            .pos_xz()
            .unwrap();
        assert!((fe_x - 160_000.0).abs() < 1.0 && (fe_z - 100_000.0).abs() < 1.0);
    }

    #[test]
    fn strike_proximity_is_eastern_for_dprk() {
        let mut opts = one_mig();
        opts.seats[0].country = 502;
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        opts.seats[0].orders = proximity_strike_orders(false, &opts.seats[0].unit.script, 2);
        opts.zone_out_enabled = false;
        let pack = generate_template(&opts).unwrap();
        assert_eq!(
            pack.find_by_name("Time on Target Prox")
                .unwrap()
                .property("PlaneCoalitions"),
            Some("[1]")
        );
        assert_eq!(
            pack.find_by_name("Fake Object")
                .unwrap()
                .property("Country"),
            Some("601")
        );
        assert_eq!(
            pack.find_by_name("WP 2 Prox")
                .unwrap()
                .property("PlaneCoalitions"),
            None
        );
        assert_eq!(
            pack.find_by_name("Fake Object WP2")
                .unwrap()
                .property("Country"),
            Some("502")
        );
    }

    #[test]
    fn strike_window_tracks_lead_skill() {
        assert_eq!(strike_window_s(0), 420.0);
        assert_eq!(strike_window_s(1), 300.0);
        assert_eq!(strike_window_s(2), 240.0);
        assert_eq!(strike_window_s(3), 120.0);
        assert_eq!(strike_window_s(4), 60.0);
    }

    #[test]
    fn a_saved_home_proximity_is_put_right() {
        let mut opts = one_mig();
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        let good = generate_template(&opts).unwrap();
        let mut old = good.clone();
        assert_eq!(repair_home_prox(&mut old), 0, "a new one needs nothing");
        old.for_each_mut(&mut |e| {
            if e.name() == Some(WP2_PROX) {
                e.set_property("PlaneCoalitions", "[1]");
                e.set_property("Distance", "1100");
            }
        });
        assert_eq!(repair_home_prox(&mut old), 1);
        let prox = old.find_by_name(WP2_PROX).unwrap();
        let fresh = good.find_by_name(WP2_PROX).unwrap();
        assert_eq!(prox.property("PlaneCoalitions"), None);
        assert_eq!(prox.property("Distance"), fresh.property("Distance"));
        assert_eq!(prox.objects, fresh.objects);
        assert_eq!(prox.targets, fresh.targets);
    }

    #[test]
    fn ai_rtb_is_off_until_it_is_ticked_and_then_stays_on() {
        fn values(root: &Il2Entity) -> Vec<String> {
            let mut out = Vec::new();
            root.for_each(&mut |e| out.extend(e.property("AiRTBDecision").map(str::to_string)));
            out
        }
        let catalog = bundled_catalog();
        let mut opts = one_mig();
        assert!(!opts.seats[0].ai_rtb);
        assert!(values(&generate_template(&opts).unwrap()).iter().all(|v| v == "0"));

        // Ticked: a mission package, the clean up and a load all keep it.
        opts.seats[0].ai_rtb = true;
        for package in [MissionPackage::Cap, MissionPackage::Strike] {
            apply_mission_package(&mut opts.seats, 0, package, 4_000.0).unwrap();
            assert!(opts.seats[0].ai_rtb, "{package:?}");
        }
        let mut ticked = generate_template(&opts).unwrap();
        let on = values(&ticked).iter().filter(|v| *v == "1").count();
        assert!(on > 0);
        assert_eq!(ground_ai_rtb(&mut ticked), (0, on));
        let loaded = load_template(&ticked, &catalog).unwrap();
        assert!(loaded.options.seats[0].ai_rtb);

        // Unticked again: off, and no mark left behind.
        opts = loaded.options;
        opts.seats[0].ai_rtb = false;
        let off = generate_template(&opts).unwrap();
        off.for_each(&mut |e| assert!(!ai_rtb_chosen(e)));

        // On in the file without the mark, as older packages have it: off.
        let mut old = ticked.clone();
        old.for_each_mut(&mut |e| {
            if e.block_type == "Plane" {
                e.set_property("Desc", "\"\"");
            }
        });
        let loaded = load_template(&old, &catalog).unwrap();
        assert!(loaded.options.seats.iter().all(|s| !s.ai_rtb));
        assert_eq!(ground_ai_rtb(&mut old), (on, 0));
        assert_eq!(ground_ai_rtb(&mut old), (0, 0));
    }

    #[test]
    fn an_airfield_list_keeps_the_ticked_entries_only() {
        let mut list = Il2Entity::new("Planes");
        for _ in 0..3 {
            let mut entry = Il2Entity::new("Plane");
            entry.set_property("AIRTBDecision", "1");
            list.children.push(entry);
        }
        let mut field = Il2Entity::new("Airfield");
        field.children.push(list);
        mark_field_rtb(&mut field, &[false, true, false]);
        assert_eq!(field.property("Desc"), Some("\"AI RTB 2\""));
        assert_eq!(ground_ai_rtb(&mut field), (2, 1));
        let values: Vec<_> = field.children[0]
            .children
            .iter()
            .map(|e| e.property("AIRTBDecision").unwrap())
            .collect();
        assert_eq!(values, ["0", "1", "0"]);
        mark_field_rtb(&mut field, &[false; 3]);
        assert_eq!(field.property("Desc"), Some("\"\""));
    }

    #[test]
    fn all_destroyed_counts_every_attacker_once() {
        let mut opts = one_mig();
        let wing = opts.seats[0].clone();
        opts.seats[0].role = FlightRole::Lead;
        opts.seats.push(wing);
        opts.seats[1].role = FlightRole::Follows(0);
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        let pack = generate_template(&opts).unwrap();
        let wipe = pack.find_by_name(ALL_DESTROYED).unwrap();
        let end = pack.find_by_name("MISSION END").unwrap().index.unwrap();
        assert_eq!(wipe.property("Counter"), Some("2"));
        assert_eq!(wipe.property("Dropcount"), Some("0"));
        assert_eq!(wipe.targets, vec![end]);
        let hits = entity_events(&pack)
            .into_iter()
            .filter(|(t, tar)| *t == 13 && *tar == wipe.index.unwrap())
            .count();
        assert_eq!(hits, 2);
        let loaded = load_template(&pack, &[]).unwrap();
        assert!(loaded.warnings.iter().all(|w| !w.contains(ALL_DESTROYED)));
        assert!(
            loaded.warnings.iter().all(|w| !w.contains("Go Home Once")),
            "{:?}",
            loaded.warnings
        );
        assert!(loaded.options.seats.iter().all(|s| {
            s.events
                .iter()
                .any(|e| e.kind == EntityEvent::OnKilled && e.then == EventThen::AllDestroyed)
        }));
    }

    #[test]
    fn new_aircraft_with_no_height_start_in_the_air() {
        let mut unit = catalog_plane("f51d");
        unit.object.set_property("YPos", "0.000");
        unit.object.set_property("StartType", "1");
        let seat = TemplateSeat::new(unit);
        assert_eq!(seat.altitude, AIR_START_ALTITUDE_M);
        assert_eq!(seat.start_type, PlaneStart::Air.as_i32());
    }

    #[test]
    fn two_flights_can_aim_separate_attack_areas() {
        let root = two_flight_group();
        let attacks = separable_flight_attacks(&root);
        assert_eq!(attacks.len(), 1);
        assert_eq!(attacks[0].ordinal, 1);
        assert_eq!(attacks[0].lead_name, "Blue");
        let mut moved = root.clone();
        place_flight_attack_areas(&mut moved, &[(1, 9_000.0, 1_000.0)]);
        let mut areas = Vec::new();
        moved.for_each(&mut |e| {
            if e.block_type == "MCU_CMD_AttackArea" {
                areas.push(e.pos_xz().unwrap());
            }
        });
        assert!((areas[0].0 - 0.0).abs() < 0.1 && areas[0].1.abs() < 0.1);
        assert!((areas[1].0 - 9_000.0).abs() < 0.1 && (areas[1].1 - 1_000.0).abs() < 0.1);
        let mut one_area = root.clone();
        one_area
            .children
            .retain(|c| c.name() != Some("Attack Blue"));
        assert!(separable_flight_attacks(&one_area).is_empty());
        let mut one_flight = root.clone();
        one_flight
            .find_by_name_mut("Blue")
            .unwrap()
            .set_property("NumberInFormation", "1");
        assert!(
            separable_flight_attacks(&one_flight).is_empty(),
            "one flight keeps a single target"
        );
    }

    fn two_flight_group() -> Il2Entity {
        let mut root = Il2Entity::new("Group");
        root.set_name("Two flights");
        root.children = vec![
            formation_plane(1, 11, "Red", 0, 0.0),
            formation_plane(2, 21, "Blue", 0, 500.0),
            attack_area(3, "Attack Red", 0.0, 11),
            attack_area(4, "Attack Blue", 0.0, 21),
        ];
        root
    }

    fn formation_plane(index: i32, entity: i32, name: &str, formation: i32, z: f64) -> Il2Entity {
        let mut plane = Il2Entity::new("Plane");
        plane.index = Some(index);
        plane.set_property("Index", index.to_string());
        plane.set_name(name);
        plane.set_property("NumberInFormation", formation.to_string());
        plane.set_property("LinkTrId", entity.to_string());
        plane.set_property("XPos", "0.000");
        plane.set_property("ZPos", format!("{z:.3}"));
        plane
    }

    fn attack_area(index: i32, name: &str, x: f64, object: i32) -> Il2Entity {
        let mut area = Il2Entity::new("MCU_CMD_AttackArea");
        area.index = Some(index);
        area.set_property("Index", index.to_string());
        area.set_name(name);
        area.set_property("XPos", format!("{x:.3}"));
        area.set_property("ZPos", "0.000");
        area.set_objects(vec![object]);
        area
    }

    #[test]
    fn strike_ip_sits_eight_km_off_the_inbound() {
        let (ix, iz) = strike_ip_toward(20_000.0, 0.0, 0.0, 0.0);
        assert!((ix.hypot(iz) - f64::from(STRIKE_IP_M)).abs() < 1.0);
        let bearing = iz.atan2(ix).to_degrees();
        assert!(
            (bearing - f64::from(STRIKE_IP_OFFSET_DEG)).abs() < 0.5,
            "{bearing}"
        );
    }

    #[test]
    fn strike_target_prefers_the_first_class_inside_the_ao() {
        let priority = default_strike_priority();
        let candidates = vec![
            (StrikeTargetClass::Bridges, 10.0, 10.0),
            (StrikeTargetClass::Tanks, 100.0, 0.0),
            (StrikeTargetClass::Ships, 0.0, 50.0),
        ];
        let picked = pick_strike_target(&priority, &candidates, (0.0, 0.0), |x, z| {
            x >= 0.0 && z >= 0.0 && x < 200.0
        })
        .unwrap();
        assert_eq!(picked.0, StrikeTargetClass::Tanks);
        let bridges_first = [StrikeTargetClass::Bridges, StrikeTargetClass::Tanks];
        let bridge =
            pick_strike_target(&bridges_first, &candidates, (0.0, 0.0), |_, _| true).unwrap();
        assert_eq!(bridge.0, StrikeTargetClass::Bridges);
        assert!((bridge.1 - 10.0).abs() < 0.1);
    }

    #[test]
    fn retarget_puts_zone_in_on_the_target_and_planes_on_the_edge() {
        let plane = builtin_plane_catalog()
            .into_iter()
            .find(|u| u.script.contains("f51d"))
            .expect("F-51D");
        let mut opts = TemplateOptions::default();
        opts.seats = vec![TemplateSeat::new(plane)];
        opts.seats[0].country = 501;
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        let mut pack = generate_template(&opts).unwrap();
        let target = (120_000.0, 80_000.0);
        let start_m = ao_edge_distance_m(
            100_000.0, 140_000.0, 70_000.0, 90_000.0, target.0, target.1, false,
        );
        assert!(
            (start_m - 20_000.0).abs() < 1.0,
            "due north to the AO edge, {start_m}"
        );
        assert!(retarget_strike_group(
            &mut pack, target.0, target.1, false, start_m
        ));
        let (zx, zz) = pack.find_by_name("Zone IN").unwrap().pos_xz().unwrap();
        assert!((zx - target.0).abs() < 1.0 && (zz - target.1).abs() < 1.0);
        let (hx, hz) = pack.find_by_name("WP 2").unwrap().pos_xz().unwrap();
        assert!((hx - (target.0 + f64::from(start_m))).abs() < 1.0);
        assert!((hz - target.1).abs() < 1.0);
        let mut saw_plane = false;
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                let (px, pz) = e.pos_xz().unwrap();
                assert!((px - hx).abs() < 1.0 && (pz - hz).abs() < 1.0);
                saw_plane = true;
            }
        });
        assert!(saw_plane);
        let (ix, iz) = pack.find_by_name("WP 1").unwrap().pos_xz().unwrap();
        let ip = (ix - target.0).hypot(iz - target.1);
        assert!((ip - f64::from(STRIKE_IP_M)).abs() < 1.0);
    }

    #[test]
    fn mission_package_refuses_a_vehicle() {
        let mut opts = TemplateOptions::default();
        opts.seats = vec![TemplateSeat::new(catalog_vehicle())];
        let err =
            apply_mission_package(&mut opts.seats, 0, MissionPackage::Cap, 4_000.0).unwrap_err();
        assert!(err.contains("aircraft"), "{err}");
    }

    /// Six AI B-29s added before a lead was set, so every one starts at the
    /// 1500 m default. Then the first becomes lead and gets the strike.
    fn b29_raid() -> TemplateOptions {
        let b29 = bundled_catalog()
            .into_iter()
            .find(|u| u.script.to_ascii_lowercase().contains("simpleb29"))
            .expect("simpleb29 in the bundled catalog");
        let mut opts = TemplateOptions::default();
        opts.per_group = 6;
        for _ in 0..6 {
            append_seat(&mut opts.seats, b29.clone(), 6);
        }
        for seat in &mut opts.seats {
            seat.country = 601;
            seat.altitude = AIR_START_ALTITUDE_M;
        }
        opts.seats[0].role = FlightRole::Lead;
        for i in 1..6 {
            opts.seats[i].role = FlightRole::Follows(0);
        }
        apply_formation_numbers(&mut opts.seats, 0, 6);
        opts.zone_out_enabled = false;
        opts.waypoint_speed = 350.0;
        opts
    }

    fn named<'a>(pack: &'a Il2Entity, name: &str) -> &'a Il2Entity {
        pack.find_by_name(name)
            .unwrap_or_else(|| panic!("{name} missing"))
    }

    #[test]
    fn heavy_strike_package_flies_the_developers_bomb_run() {
        let mut opts = b29_raid();
        let applied =
            apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        assert!(
            applied.detail.contains("Aborts when 3 of 6"),
            "{}",
            applied.detail
        );
        assert_eq!(opts.seats[0].abort_losses, 3);
        for seat in &opts.seats {
            assert!((seat.altitude - HEAVY_STRIKE_ALTITUDE_M).abs() < 0.5);
        }
        let orders = &opts.seats[0].orders;
        let kinds: Vec<_> = orders.iter().map(|o| o.kind).collect();
        assert_eq!(
            kinds,
            vec![
                OrderKind::Formation,
                OrderKind::GotoWaypoint,
                OrderKind::GotoWaypoint,
                OrderKind::AttackArea,
                OrderKind::TimeOnTarget,
                OrderKind::ForceComplete,
                OrderKind::Timer,
                OrderKind::Formation,
                OrderKind::GotoWaypoint,
                OrderKind::MissionComplete,
            ]
        );
        // Break-off: end the attack, pause, re-form, then home.
        assert_eq!(orders[5].priority, 2);
        assert!(!orders[5].emergency_drop);
        assert!((orders[6].time_s - HEAVY_BREAK_S).abs() < 0.01);
        assert_eq!(orders[7].formation_type, AIR_COMBAT_BOX);
        assert_eq!(orders[0].formation_type, AIR_COMBAT_BOX);
        let ip_d = orders[1]
            .wp_north_m
            .unwrap()
            .hypot(orders[1].wp_east_m.unwrap());
        assert!(ip_d >= HEAVY_STRIKE_IP_M - 1.0, "{ip_d}");
        assert_eq!(orders[2].wp_area_m, Some(HEAVY_BOMB_RUN_AREA_M));
        assert_eq!(orders[3].priority, 1);
        assert!((orders[3].attack_area - HEAVY_ATTACK_AREA_M).abs() < 0.1);
        assert!((orders[3].time_s - HEAVY_ATTACK_S).abs() < 0.1);
        assert!(orders[4].bombs_start && !orders[4].proximity_start);

        let pack = generate_template(&opts).unwrap();
        let formation = pack.find_by_name("Formation").unwrap();
        assert_eq!(formation.property("FormationType"), Some("26"));
        let mut heights = Vec::new();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                heights.push(e.property("YPos").unwrap().to_string());
            }
        });
        assert_eq!(heights.len(), 6);
        assert!(heights.iter().all(|y| y == "8000.000"), "{heights:?}");

        let zone = named(&pack, "Zone IN").pos_xz().unwrap();
        let ip = named(&pack, "WP 1");
        let home = named(&pack, "WP 2");
        let run = named(&pack, "WP 3");
        let (ix, iz) = ip.pos_xz().unwrap();
        assert!((ix - zone.0).hypot(iz - zone.1) >= f64::from(HEAVY_STRIKE_IP_M) - 1.0);
        assert_eq!(ip.property("Area"), Some("1000"));
        assert_eq!(run.property("Area"), Some("10000"));
        assert_eq!(run.property("Priority"), Some("1"));
        assert_eq!(run.pos_xz().unwrap(), zone);
        // A combat box cannot pass within 300 m of a point: 10 km home hop.
        assert_eq!(home.property("Area"), Some("10000"));

        let attack = pack
            .find_by_name("AttackArea")
            .filter(|e| e.block_type == "MCU_CMD_AttackArea")
            .unwrap();
        assert_eq!(attack.property("AttackArea"), Some("1000"));
        assert_eq!(attack.property("Time"), Some("600"));
        assert_eq!(attack.property("Priority"), Some("1"));

        // IP → bomb run → AttackArea; the bomb run arms Bombs Away.
        let goto_run = named(&pack, "Goto WP 3");
        assert!(ip.targets.contains(&goto_run.index.unwrap()));
        let attack_delay = named(&pack, "AttackArea 1");
        let tot = named(&pack, "Time on Target 1");
        let home_goto = named(&pack, "Goto WP 2");
        let ct = named(&pack, BOMBS_AWAY);
        let gate = named(&pack, BOMBS_AWAY_ONCE);
        let arm = named(&pack, "Arm Bombs Away");
        let failsafe = named(&pack, FAILSAFE_TARGET);
        // Time on Target → Force Complete (high, no drop) → … → Goto WP 2,
        // never Time on Target straight to the home Goto.
        assert!(!tot.targets.contains(&home_goto.index.unwrap()));
        let by_id = |id: i32| {
            let mut hit = None;
            pack.for_each(&mut |e| {
                if hit.is_none() && e.index == Some(id) {
                    hit = Some(e.clone());
                }
            });
            hit.unwrap()
        };
        let fc_timer = tot
            .targets
            .iter()
            .map(|&t| by_id(t))
            .find(|t| {
                t.targets
                    .iter()
                    .any(|&c| by_id(c).block_type == "MCU_CMD_ForceComplete")
            })
            .expect("Time on Target starts the break-off");
        let fc = fc_timer
            .targets
            .iter()
            .map(|&c| by_id(c))
            .find(|c| c.block_type == "MCU_CMD_ForceComplete")
            .unwrap();
        assert_eq!(fc.property("Priority"), Some("2"));
        assert_eq!(fc.property("EmergencyOrdnanceDrop"), Some("0"));
        assert!(!fc_timer.targets.contains(&home_goto.index.unwrap()));
        assert!(run.targets.contains(&attack_delay.index.unwrap()));
        assert!(run.targets.contains(&arm.index.unwrap()));
        assert!(run.targets.contains(&failsafe.index.unwrap()));
        assert!(!run.targets.contains(&tot.index.unwrap()));
        assert!(!ip.targets.contains(&tot.index.unwrap()));
        // FAILSAFE IP runs from the IP leg and is cancelled at the IP.
        let failsafe_ip = named(&pack, FAILSAFE_IP);
        let goto_ip = named(&pack, "Goto WP 1");
        assert!(goto_ip.targets.contains(&failsafe_ip.index.unwrap()));
        assert!(!goto_run.targets.contains(&failsafe_ip.index.unwrap()));
        let off_ip = named(&pack, "Deactivate FAILSAFE IP");
        assert!(ip.targets.contains(&off_ip.index.unwrap()));
        let scrub_ip = named(&pack, "Scrub WP 1");
        assert!(scrub_ip.targets.contains(&run.index.unwrap()));
        assert_eq!(arm.objects, vec![ct.index.unwrap()]);

        assert_eq!(ct.block_type, "MCU_TR_ComplexTrigger");
        assert_eq!(ct.property("Enabled"), Some("0"));
        assert_eq!(ct.property("EventsFilterDropedBombs"), Some("1"));
        assert_eq!(ct.property("EventsFilterKilled"), Some("0"));
        assert_eq!(ct.property("CheckPlanes"), Some("1"));
        assert_eq!(ct.property("Country"), Some("601"));
        let scripts: Vec<_> = ct
            .properties
            .iter()
            .filter(|(k, _)| k == "ObjectScript")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(
            scripts,
            vec!["\"luascripts\\worldobjects\\planes\\simpleb29.txt\""]
        );
        let ct_events: Vec<_> = ct.children[0]
            .children
            .iter()
            .map(|e| (e.property("Type").unwrap(), e.property("TarId").unwrap()))
            .collect();
        let gate_s = gate.index.unwrap().to_string();
        assert_eq!(ct_events, vec![("71", gate_s.as_str())]);
        assert_eq!(gate.property("Counter"), Some("1"));
        assert_eq!(gate.property("Dropcount"), Some("0"));
        assert!(gate.targets.contains(&tot.index.unwrap()));
        assert_eq!(failsafe.targets, vec![gate.index.unwrap()]);
        assert_eq!(failsafe.property("Time"), Some("660"));
        assert_eq!(tot.property("Time"), Some("3"));
        // Time on Target starts the break-off (checked above), not the Goto.
        assert!(!tot.targets.contains(&home_goto.index.unwrap()));

        // Every bomber: BingoBombs opens the gate, OnKilled ticks ALL DESTROYED.
        let events = entity_events(&pack);
        let gate_id = gate.index.unwrap();
        assert_eq!(events.iter().filter(|e| **e == (9, gate_id)).count(), 6);
        let wipe = named(&pack, ALL_DESTROYED);
        assert_eq!(wipe.property("Counter"), Some("6"));
        let wipe_id = wipe.index.unwrap();
        assert_eq!(events.iter().filter(|e| **e == (13, wipe_id)).count(), 6);

        // Abort at 3 of 6: drop, scrub, then the normal home Goto.
        let losses = named(&pack, ABORT_LOSSES);
        assert_eq!(losses.property("Counter"), Some("3"));
        let abort = named(&pack, ABORT);
        assert_eq!(losses.targets, vec![abort.index.unwrap()]);
        let drop = named(&pack, ABORT_DROP);
        assert_eq!(drop.property("EmergencyOrdnanceDrop"), Some("1"));
        assert_eq!(drop.property("Priority"), Some("2"));
        let scrub = named(&pack, ABORT_SCRUB);
        assert!(scrub.targets.contains(&ip.index.unwrap()));
        assert!(scrub.targets.contains(&run.index.unwrap()));
        assert!(scrub.targets.contains(&gate_id));
        // The Complex Trigger is switched through Objects, as the developers do.
        assert_eq!(scrub.objects, vec![ct.index.unwrap()]);
        let rtb = named(&pack, ABORT_RTB);
        assert_eq!(rtb.targets, vec![home_goto.index.unwrap()]);
        assert!(abort.targets.contains(&drop.index.unwrap()));
        assert!(abort.targets.contains(&scrub.index.unwrap()));
        assert!(abort.targets.contains(&rtb.index.unwrap()));
        let off_abort = named(&pack, "Deactivate ABORT");
        assert!(gate.targets.contains(&off_abort.index.unwrap()));
        for k in 1..=6 {
            let once = named(&pack, &format!("{ABORT_LOSS}{k}"));
            let tick = named(&pack, &format!("{ABORT_TICK}{k}"));
            assert_eq!(once.targets, vec![tick.index.unwrap()]);
            assert_eq!(tick.targets, vec![losses.index.unwrap()]);
            let id = once.index.unwrap();
            assert_eq!(events.iter().filter(|e| **e == (13, id)).count(), 1);
            assert_eq!(events.iter().filter(|e| **e == (12, id)).count(), 1);
        }
        assert!(pack.find_by_name(TOT_PROX).is_none());
    }

    #[test]
    fn strike_wingmen_follow_the_lead_on_export() {
        let mut opts = b29_raid();
        // The strike went on before the wingmen joined, and the lead was
        // raised by hand: the wingmen sit at 1500 m with no hooks.
        for i in 1..6 {
            opts.seats[i].role = FlightRole::Independent;
        }
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        for i in 1..6 {
            opts.seats[i].role = FlightRole::Follows(0);
            opts.seats[i].altitude = AIR_START_ALTITUDE_M;
            opts.seats[i].events.clear();
        }
        let pack = generate_template(&opts).unwrap();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                assert_eq!(e.property("YPos"), Some("8000.000"));
            }
        });
        assert_eq!(named(&pack, ALL_DESTROYED).property("Counter"), Some("6"));
        let mut seats = opts.seats.clone();
        assert_eq!(sync_strike_flights(&mut seats), 5);
        assert_eq!(sync_strike_flights(&mut seats), 0);
    }

    #[test]
    fn heavy_strike_ip_is_pushed_out_to_ten_km() {
        let mut opts = b29_raid();
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        // Hand-edited IP 6 km out.
        opts.seats[0].orders[1].wp_north_m = Some(-6_000.0);
        opts.seats[0].orders[1].wp_east_m = Some(0.0);
        let mut pack = generate_template(&opts).unwrap();
        let zone = named(&pack, "Zone IN").pos_xz().unwrap();
        let (ix, iz) = named(&pack, "WP 1").pos_xz().unwrap();
        assert!(((ix - zone.0) + 10_000.0).abs() < 1.0 && (iz - zone.1).abs() < 1.0);
        assert!((strike_ip_min_m(&pack) - HEAVY_STRIKE_IP_M).abs() < 0.1);
        // Map placement keeps it out too.
        assert!(place_strike_at(
            &mut pack,
            StrikePose {
                target_x: 200_000.0,
                target_z: 200_000.0,
                start_x: 180_000.0,
                start_z: 200_000.0,
                ip_x: 195_000.0,
                ip_z: 200_000.0,
            }
        ));
        let (ix, iz) = named(&pack, "WP 1").pos_xz().unwrap();
        assert!((ix - 190_000.0).abs() < 1.0 && (iz - 200_000.0).abs() < 1.0);
        let (rx, rz) = named(&pack, "WP 3").pos_xz().unwrap();
        assert!((rx - 200_000.0).abs() < 1.0 && (rz - 200_000.0).abs() < 1.0);
        let (cx, cz) = named(&pack, BOMBS_AWAY).pos_xz().unwrap();
        assert!((cx - 200_000.0).abs() < 1.0 && (cz - 200_000.0).abs() < 1.0);
    }

    #[test]
    fn heavy_strike_round_trips_through_load() {
        let mut opts = b29_raid();
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        opts.seats[0].abort_losses = 4;
        let pack = generate_template(&opts).unwrap();
        let loaded = load_template(&pack, &bundled_catalog()).unwrap();
        assert!(loaded.native_format);
        // Every strike reports its formation (turned toward the IP) as not a
        // builder layout; nothing else may be dropped.
        let dropped: Vec<_> = loaded
            .warnings
            .iter()
            .filter(|w| !w.starts_with("Unit positions did not match"))
            .collect();
        assert!(dropped.is_empty(), "unexpected warnings: {dropped:?}");
        let back = loaded.options;
        assert_eq!(back.seats[0].abort_losses, 4);
        let orders = &back.seats[0].orders;
        assert!(
            orders
                .iter()
                .any(|o| o.kind == OrderKind::TimeOnTarget && o.bombs_start)
        );
        assert_eq!(orders[0].formation_type, AIR_COMBAT_BOX);
        assert!(
            orders
                .iter()
                .any(|o| o.kind == OrderKind::GotoWaypoint && o.wp_area_m == Some(10_000.0))
        );
        for seat in &back.seats[1..] {
            assert!(
                !seat
                    .events
                    .iter()
                    .any(|h| h.kind == EntityEvent::OnPlaneBingoBombs),
                "BingoBombs is rebuilt, not loaded as a hook"
            );
        }
        // Same logic again. (Load already rounds positions and re-derives
        // the per-group layout for every strike; only the wiring is compared.)
        let again = generate_template(&back).unwrap();
        assert_eq!(logic_signature(&again), logic_signature(&pack));
    }

    /// Every MCU's type, name, link counts and timing / size keys.
    fn logic_signature(pack: &Il2Entity) -> Vec<String> {
        let mut out = Vec::new();
        pack.for_each(&mut |e| {
            if !e.block_type.starts_with("MCU_") || e.block_type == "MCU_TR_Entity" {
                return;
            }
            let keys = [
                "Time",
                "Counter",
                "Area",
                "Priority",
                "Radius",
                "AttackArea",
                "Country",
                "FormationType",
                "EmergencyOrdnanceDrop",
                "Enabled",
            ];
            let props: Vec<String> = keys
                .iter()
                .filter_map(|k| e.property(k).map(|v| format!("{k}={v}")))
                .collect();
            out.push(format!(
                "{} {:?} t{} o{} {}",
                e.block_type,
                e.name(),
                e.targets.len(),
                e.objects.len(),
                props.join(",")
            ));
        });
        out.sort();
        out
    }

    #[test]
    fn abort_can_be_turned_off() {
        let mut opts = b29_raid();
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        opts.seats[0].abort_losses = 0;
        let pack = generate_template(&opts).unwrap();
        assert!(pack.find_by_name(ABORT).is_none());
        assert!(pack.find_by_name(ABORT_DROP).is_none());
        assert!(pack.find_by_name(BOMBS_AWAY).is_some());
    }

    /// The developers' IL-10 raid (`_gen.Mission`, 8 June 1952) rebuilt
    /// from builder seats and orders only: 4 PRC IL-10s, Pairs, IP hop
    /// (Area 1 km) → action hop over the target (Area 10 km) → AttackArea
    /// on ground targets 10 km for as long as it takes, 12 min over the
    /// target or until the whole flight is out of bombs, emergency drop,
    /// re-form, egress. Abort at 2 of 4 killed while an enemy aircraft is
    /// within 2.5 km of the lead. Positions are their offsets from the target.
    fn il10_raid() -> TemplateOptions {
        let il10 = bundled_catalog()
            .into_iter()
            .find(|u| crate::model_spec::script_id(&u.script) == "il10")
            .expect("IL-10 in the bundled catalog");
        let mut opts = TemplateOptions::default();
        opts.name = "IL10_StrikePackage".into();
        opts.per_group = 4;
        for _ in 0..4 {
            append_seat(&mut opts.seats, il10.clone(), 4);
        }
        for seat in &mut opts.seats {
            seat.country = 503;
            seat.altitude = 2_000.0;
            seat.skill = 2;
            seat.payload_id = 12;
            seat.ai_rtb = true;
            seat.start_type = PlaneStart::Air.as_i32();
            seat.events = vec![EventHook {
                kind: EntityEvent::OnKilled,
                then: EventThen::AllDestroyed,
            }];
        }
        opts.seats[3].skill = 3;
        opts.seats[0].role = FlightRole::Lead;
        for i in 1..4 {
            opts.seats[i].role = FlightRole::Follows(0);
        }
        apply_formation_numbers(&mut opts.seats, 0, 4);
        let mut form = OrderSpec::default();
        form.kind = OrderKind::Formation;
        form.formation_type = AIR_PAIRS;
        let mut ip = placed_goto(1, 1, 6_727.0, -37_779.0, None);
        ip.wp_area_m = Some(1_000.0);
        let mut action = placed_goto(3, 1, 0.0, 0.0, None);
        action.wp_area_m = Some(10_000.0);
        let mut attack = OrderSpec::default();
        attack.kind = OrderKind::AttackArea;
        attack.set_attack_area_target(AttackAreaTarget::GroundTargets);
        attack.attack_area = 10_000.0;
        attack.time_s = 59_940.0;
        attack.priority = 1;
        let mut tot = OrderSpec::default();
        tot.kind = OrderKind::TimeOnTarget;
        tot.time_s = 720.0;
        tot.bingo_exit = true;
        let mut drop = OrderSpec::default();
        drop.kind = OrderKind::ForceComplete;
        drop.priority = 2;
        drop.emergency_drop = true;
        let mut pause = OrderSpec::default();
        pause.kind = OrderKind::Timer;
        pause.time_s = 6.0;
        let mut egress = placed_goto(4, 1, -227.0, -49_155.0, None);
        egress.wp_area_m = Some(1_000.0);
        let mut home = placed_goto(2, 2, 11_518.0, -74_916.0, None);
        home.wp_area_m = Some(5_000.0);
        let mut done = OrderSpec::default();
        done.kind = OrderKind::MissionComplete;
        opts.seats[0].orders = vec![
            form.clone(),
            ip,
            action,
            attack,
            tot,
            drop,
            pause,
            form,
            egress,
            home,
            done,
        ];
        opts.seats[0].abort_losses = 2;
        opts.seats[0].abort_on_damage = false;
        opts.seats[0].abort_enemy_m = 2_500.0;
        opts.zone_out_enabled = false;
        opts.zone_coalition = zone_watching_the_other_side(&opts.seats, opts.zone_coalition);
        opts.waypoint_speed = 375.0;
        opts.waypoint_altitude = 3_000.0;
        opts
    }

    #[test]
    fn il10_raid_clone_matches_the_developers_logic() {
        let opts = il10_raid();
        assert!(is_attack_route_lead(&opts.seats, 0));
        let pack = generate_template(&opts).unwrap();
        if let Ok(path) = std::env::var("IL10_SAMPLE_OUT") {
            std::fs::write(path, crate::serialize::serialize_group(&pack)).unwrap();
        }
        let ids = |e: &Il2Entity| e.index.unwrap();
        let formation = pack.find_by_name("Formation").unwrap();
        assert_eq!(formation.property("FormationType"), Some("19"));
        assert_eq!(formation.property("FormationDensity"), Some("1"));
        let wp1 = named(&pack, "WP 1");
        let wp3 = named(&pack, "WP 3");
        let wp4 = named(&pack, "WP 4");
        let zone = named(&pack, "Zone IN").pos_xz().unwrap();
        assert_eq!(wp1.property("Area"), Some("1000"));
        assert_eq!(wp3.property("Area"), Some("10000"));
        assert_eq!(wp3.property("Priority"), Some("1"));
        assert_eq!(wp3.pos_xz().unwrap(), zone);
        assert_eq!(wp4.property("Area"), Some("1000"));
        assert_eq!(named(&pack, "WP 2").property("Area"), Some("5000"));
        let attack = pack
            .find_by_name("AttackArea")
            .filter(|e| e.block_type == "MCU_CMD_AttackArea")
            .unwrap();
        assert_eq!(attack.property("AttackGTargets"), Some("1"));
        assert_eq!(attack.property("AttackArea"), Some("10000"));
        assert_eq!(attack.property("Time"), Some("59940"));
        assert_eq!(attack.property("Priority"), Some("1"));

        // WP 3 starts the attack and the 12 min over the target together.
        let tot = named(&pack, "Time on Target 1");
        assert_eq!(tot.property("Time"), Some("720"));
        assert!(wp3.targets.contains(&ids(tot)));
        let fc_delay = named(&pack, "Force Complete 1");
        let fc = pack
            .find_by_name("Force Complete")
            .filter(|e| e.block_type == "MCU_CMD_ForceComplete")
            .unwrap();
        assert_eq!(fc.property("EmergencyOrdnanceDrop"), Some("1"));
        assert!(tot.targets.contains(&ids(fc_delay)));
        assert!(fc_delay.targets.contains(&ids(fc)));

        // Leave early: every IL-10 out of bombs or killed.
        let out = named(&pack, OUT_OF_BOMBS);
        assert_eq!(out.property("Counter"), Some("4"));
        assert!(out.targets.contains(&ids(fc_delay)));
        let stop = named(&pack, "Out of Bombs Stop TOT");
        assert!(out.targets.contains(&ids(stop)));
        assert_eq!(stop.targets, vec![ids(tot)]);
        let off_out = named(&pack, "Deactivate Out of Bombs");
        assert!(tot.targets.contains(&ids(off_out)));
        assert_eq!(off_out.targets, vec![ids(out)]);
        let events = entity_events(&pack);
        for k in 1..=4 {
            let once = named(&pack, &format!("{OUT_OF_BOMBS} {k}"));
            let tick = named(&pack, &format!("{OUT_OF_BOMBS} Tick {k}"));
            assert_eq!(once.targets, vec![ids(tick)]);
            assert_eq!(tick.targets, vec![ids(out)]);
            assert_eq!(events.iter().filter(|e| **e == (9, ids(once))).count(), 1);
            assert_eq!(events.iter().filter(|e| **e == (13, ids(once))).count(), 1);
        }

        // Abort: 2 of 4 killed (no OnDamaged), only with an enemy near.
        let losses = named(&pack, ABORT_LOSSES);
        assert_eq!(losses.property("Counter"), Some("2"));
        assert!(!events.iter().any(|(t, _)| *t == 12), "kills only");
        let near = named(&pack, "Abort Enemy Near");
        let away = named(&pack, "Abort Enemy Away");
        let lead_entity = {
            let mut id = None;
            pack.for_each(&mut |e| {
                if e.block_type == "Plane" && e.property("NumberInFormation") == Some("0") {
                    id = e.property("LinkTrId").and_then(|v| v.parse::<i32>().ok());
                }
            });
            id.unwrap()
        };
        assert_eq!(near.property("Distance"), Some("2500"));
        assert_eq!(near.property("Closer"), Some("1"));
        assert_eq!(near.property("PlaneCoalitions"), Some("[2]"));
        assert_eq!(near.objects, vec![lead_entity]);
        assert_eq!(away.property("Distance"), Some("2550"));
        assert_eq!(away.property("Closer"), Some("0"));
        let count_on = named(&pack, "Activate Abort Losses");
        let count_off = named(&pack, "Deactivate Abort Losses");
        assert_eq!(count_on.targets, vec![ids(losses)]);
        assert!(near.targets.contains(&ids(count_on)));
        assert!(away.targets.contains(&ids(count_off)));
        let goto_ip = named(&pack, "Goto WP 1");
        assert!(goto_ip.targets.contains(&ids(count_off)));
        assert!(
            goto_ip
                .targets
                .contains(&ids(named(&pack, "Abort Watch Near")))
        );
        let rtb = named(&pack, ABORT_RTB);
        assert_eq!(rtb.targets, vec![ids(named(&pack, "Goto WP 4"))]);
        let scrub = named(&pack, ABORT_SCRUB);
        for id in [ids(wp1), ids(wp3), ids(tot), ids(out)] {
            assert!(scrub.targets.contains(&id));
        }
        let off_abort = named(&pack, "Deactivate ABORT");
        assert!(tot.targets.contains(&ids(off_abort)));
        assert!(out.targets.contains(&ids(off_abort)));
        assert_eq!(named(&pack, ALL_DESTROYED).property("Counter"), Some("4"));

        // No strike proximity or failsafe on a waypoint-started TOT.
        assert!(pack.find_by_name(FAILSAFE_IP).is_none());
        assert!(pack.find_by_name(TOT_PROX).is_none());

        // Every Activate / Deactivate reaches MCUs through Targets only.
        let entities: HashSet<i32> = {
            let mut s = HashSet::new();
            pack.for_each(&mut |e| {
                if e.block_type == "MCU_TR_Entity" {
                    s.insert(ids(e));
                }
            });
            s
        };
        pack.for_each(&mut |e| {
            if matches!(e.block_type.as_str(), "MCU_Activate" | "MCU_Deactivate") {
                assert!(
                    e.objects.iter().all(|o| entities.contains(o)),
                    "{:?} links an MCU through Objects",
                    e.name()
                );
            }
        });
    }

    #[test]
    fn il10_raid_round_trips_through_load() {
        let opts = il10_raid();
        let pack = generate_template(&opts).unwrap();
        let loaded = load_template(&pack, &bundled_catalog()).unwrap();
        let dropped: Vec<_> = loaded
            .warnings
            .iter()
            .filter(|w| !w.starts_with("Unit positions did not match"))
            .collect();
        assert!(dropped.is_empty(), "unexpected warnings: {dropped:?}");
        let back = loaded.options;
        let lead = &back.seats[0];
        assert_eq!(lead.abort_losses, 2);
        assert!(!lead.abort_on_damage);
        assert!((lead.abort_enemy_m - 2_500.0).abs() < 0.5);
        assert!(
            lead.orders
                .iter()
                .any(|o| o.kind == OrderKind::TimeOnTarget && o.bingo_exit && !o.bombs_start)
        );
        assert!(
            lead.orders
                .iter()
                .any(|o| o.kind == OrderKind::ForceComplete && o.emergency_drop)
        );
        assert_eq!(lead.orders[0].formation_type, AIR_PAIRS);
        let again = generate_template(&back).unwrap();
        assert_eq!(logic_signature(&again), logic_signature(&pack));
    }

    #[test]
    fn tree_shows_out_of_bombs_under_its_time_on_target() {
        let opts = il10_raid();
        let orders = &opts.seats[0].orders;
        let laid = order_tree_layout(orders, &opts.seats[0].events);
        let mut cols: Vec<Vec<OrderTreeNode>> = laid;
        insert_trigger_nodes(&mut cols, orders);
        let tot = orders
            .iter()
            .position(|o| o.kind == OrderKind::TimeOnTarget)
            .unwrap();
        let col = cols
            .iter()
            .find(|c| c.contains(&OrderTreeNode::Order(tot)))
            .unwrap();
        let at = col
            .iter()
            .position(|n| *n == OrderTreeNode::Order(tot))
            .unwrap();
        assert_eq!(col.get(at + 1), Some(&OrderTreeNode::Exit(tot)));
        assert!(
            !col.contains(&OrderTreeNode::Trigger(tot)),
            "waypoint start"
        );
    }

    /// Yak-9P light strike (guns only), built from builder seats and orders:
    /// 4 DPRK Yak-9Ps, Pairs, IP hop (Area 1 km) → hop over the target
    /// (Area 5 km) → strafe ground targets 3 km for up to 8 min, leaving
    /// early once every Yak is out of gun ammo → re-form → home. Enemy
    /// aircraft within 4 km of the lead break the strafing off for a 4 min
    /// air fight (Attack Air 15 km), then home. Abort at 2 of 4 killed.
    fn yak_light_strike() -> TemplateOptions {
        let yak = bundled_catalog()
            .into_iter()
            .find(|u| crate::model_spec::script_id(&u.script) == "yak9p")
            .expect("Yak-9P in the bundled catalog");
        let mut opts = TemplateOptions::default();
        opts.name = "Yak9P_LightStrike".into();
        opts.per_group = 4;
        for _ in 0..4 {
            append_seat(&mut opts.seats, yak.clone(), 4);
        }
        for seat in &mut opts.seats {
            seat.country = 502;
            seat.altitude = 1_500.0;
            seat.skill = 2;
            seat.payload_id = 0;
            seat.ai_rtb = true;
            seat.start_type = PlaneStart::Air.as_i32();
            seat.events = vec![EventHook {
                kind: EntityEvent::OnKilled,
                then: EventThen::AllDestroyed,
            }];
        }
        opts.seats[0].role = FlightRole::Lead;
        for i in 1..4 {
            opts.seats[i].role = FlightRole::Follows(0);
        }
        apply_formation_numbers(&mut opts.seats, 0, 4);
        let mut form = OrderSpec::default();
        form.kind = OrderKind::Formation;
        form.formation_type = AIR_PAIRS;
        let mut ip = placed_goto(1, 1, 10_000.0, -6_000.0, None);
        ip.wp_area_m = Some(1_000.0);
        let mut run = placed_goto(3, 1, 0.0, 0.0, None);
        run.wp_area_m = Some(5_000.0);
        let mut strafe = OrderSpec::default();
        strafe.kind = OrderKind::AttackArea;
        strafe.set_attack_area_target(AttackAreaTarget::GroundTargets);
        strafe.attack_area = 3_000.0;
        strafe.time_s = 59_940.0;
        strafe.priority = 1;
        let mut tot = OrderSpec::default();
        tot.kind = OrderKind::TimeOnTarget;
        tot.time_s = 480.0;
        tot.bingo_exit = true;
        tot.bingo_guns = true;
        let mut home = placed_goto(2, 2, 40_000.0, 0.0, None);
        home.wp_area_m = Some(1_000.0);
        let mut done = OrderSpec::default();
        done.kind = OrderKind::MissionComplete;
        opts.seats[0].orders = vec![form.clone(), ip, run, strafe, tot, form, home, done];
        opts.seats[0].engage_enemy_m = 4_000.0;
        opts.seats[0].engage_s = 240.0;
        opts.seats[0].engage_area_m = 15_000.0;
        opts.seats[0].abort_losses = 2;
        opts.seats[0].abort_on_damage = false;
        opts.zone_out_enabled = false;
        opts.zone_coalition = zone_watching_the_other_side(&opts.seats, opts.zone_coalition);
        opts.waypoint_speed = 400.0;
        opts.waypoint_altitude = 1_500.0;
        opts
    }

    #[test]
    fn yak_light_strike_strafes_fights_and_goes_home() {
        let opts = yak_light_strike();
        let pack = generate_template(&opts).unwrap();
        if let Ok(path) = std::env::var("YAK_SAMPLE_OUT") {
            std::fs::write(path, crate::serialize::serialize_group(&pack)).unwrap();
        }
        let ids = |e: &Il2Entity| e.index.unwrap();
        let strafe = pack
            .find_by_name("AttackArea")
            .filter(|e| e.block_type == "MCU_CMD_AttackArea")
            .unwrap();
        assert_eq!(strafe.property("AttackGTargets"), Some("1"));
        assert_eq!(strafe.property("AttackAir"), Some("0"));
        let tot = named(&pack, "Time on Target 1");
        let goto_home = named(&pack, "Goto WP 2");

        // Leave early on gun ammo (OnPlaneBingoMainMG), not bombs.
        let out = named(&pack, OUT_OF_AMMO);
        assert_eq!(out.property("Counter"), Some("4"));
        assert!(pack.find_by_name(OUT_OF_BOMBS).is_none());
        let events = entity_events(&pack);
        let once1 = named(&pack, &format!("{OUT_OF_AMMO} 1"));
        assert!(events.contains(&(8, ids(once1))));
        assert!(!events.iter().any(|(t, _)| *t == 9));

        // Engage: proximity armed by the first Goto, break, scrub, Attack Air, home.
        let near = named(&pack, ENGAGE_NEAR);
        assert_eq!(near.property("Distance"), Some("4000"));
        assert_eq!(near.property("PlaneCoalitions"), Some("[2]"));
        let goto_ip = named(&pack, "Goto WP 1");
        assert!(goto_ip.targets.contains(&ids(near)));
        let engage = named(&pack, ENGAGE);
        assert_eq!(near.targets, vec![ids(engage)]);
        let brk = named(&pack, ENGAGE_BREAK);
        assert_eq!(brk.block_type, "MCU_CMD_ForceComplete");
        assert_eq!(brk.property("EmergencyOrdnanceDrop"), Some("0"));
        let scrub = named(&pack, ENGAGE_SCRUB);
        for id in [
            ids(named(&pack, "WP 1")),
            ids(named(&pack, "WP 3")),
            ids(named(&pack, "AttackArea 1")),
            ids(tot),
        ] {
            assert!(scrub.targets.contains(&id), "engage scrubs {id}");
        }
        assert!(
            !scrub.targets.contains(&ids(out)),
            "out of ammo still sends it home"
        );
        assert_eq!(
            scrub.targets.iter().filter(|t| **t == ids(tot)).count(),
            1,
            "each MCU once"
        );
        let air = pack
            .find_by_name(ENGAGE_AIR)
            .filter(|e| e.block_type == "MCU_CMD_AttackArea")
            .unwrap();
        assert!(is_engage_area(air));
        assert_eq!(air.property("AttackAir"), Some("1"));
        assert_eq!(air.property("AttackGround"), Some("0"));
        assert_eq!(air.property("AttackArea"), Some("15000"));
        assert_eq!(air.property("Time"), Some("240"));
        assert_eq!(air.pos_xz(), strafe.pos_xz(), "around the target");
        let delay = named(&pack, "Engage Air Delay");
        assert_eq!(delay.targets, vec![ids(air)]);
        let time = named(&pack, ENGAGE_TIME);
        assert_eq!(time.property("Time"), Some("240"));
        assert_eq!(time.targets, vec![ids(goto_home)]);
        for id in [ids(brk), ids(scrub), ids(delay), ids(time)] {
            assert!(engage.targets.contains(&id));
        }
        let off = named(&pack, "Deactivate Engage");
        assert!(
            tot.targets.contains(&ids(off)),
            "leaving the target stops watching"
        );
        assert!(out.targets.contains(&ids(off)));
        // Abort stops a fight under way, and stays on during it.
        let abort_scrub = named(&pack, ABORT_SCRUB);
        assert!(abort_scrub.targets.contains(&ids(near)));
        assert!(abort_scrub.targets.contains(&ids(time)));
        assert!(!scrub.targets.contains(&ids(named(&pack, ABORT_LOSSES))));
        // The strike target is still the strafing area for every helper.
        assert_eq!(
            separable_flight_attacks(&pack).len(),
            0,
            "one flight, one strike target"
        );
        let mut first = None;
        pack.for_each(&mut |e| {
            if first.is_none() && e.block_type == "MCU_CMD_AttackArea" {
                first = e.name().map(str::to_string);
            }
        });
        assert_eq!(
            first.as_deref(),
            Some("AttackArea"),
            "strike area comes first"
        );
    }

    #[test]
    fn yak_light_strike_round_trips_through_load() {
        let opts = yak_light_strike();
        let pack = generate_template(&opts).unwrap();
        let loaded = load_template(&pack, &bundled_catalog()).unwrap();
        let dropped: Vec<_> = loaded
            .warnings
            .iter()
            .filter(|w| !w.starts_with("Unit positions did not match"))
            .collect();
        assert!(dropped.is_empty(), "unexpected warnings: {dropped:?}");
        let lead = &loaded.options.seats[0];
        assert!((lead.engage_enemy_m - 4_000.0).abs() < 0.5);
        assert!((lead.engage_s - 240.0).abs() < 0.5);
        assert!((lead.engage_area_m - 15_000.0).abs() < 0.5);
        assert!(
            lead.orders
                .iter()
                .any(|o| o.kind == OrderKind::TimeOnTarget && o.bingo_exit && o.bingo_guns)
        );
        assert_eq!(
            lead.orders
                .iter()
                .filter(|o| o.kind == OrderKind::AttackArea)
                .count(),
            1,
            "the engage Attack Air is not loaded as an order"
        );
        let again = generate_template(&loaded.options).unwrap();
        assert_eq!(logic_signature(&again), logic_signature(&pack));
    }

    /// F-51D close support: 4 USAF F-51Ds with 6 HVAR + 2× 500 lb (payload
    /// 12), Pairs, IP hop (Area 1 km) → hop over the target (Area 5 km) →
    /// Attack Ground Targets 3 km for up to 10 min or until every Mustang is
    /// out of heavy ordnance (OnPlaneBingoBombs, as the developers' IL-10
    /// raid uses for rockets + bombs) → re-form → home. Jumped on the way
    /// in (enemy within 3 km of the lead), they dump bombs and rockets and
    /// fight for 4 min over the route, then go home.
    fn f51_close_support() -> TemplateOptions {
        let f51 = bundled_catalog()
            .into_iter()
            .find(|u| crate::model_spec::script_id(&u.script) == "f51d")
            .expect("F-51D in the bundled catalog");
        let mut opts = TemplateOptions::default();
        opts.name = "F51D_CloseSupport".into();
        opts.per_group = 4;
        for _ in 0..4 {
            append_seat(&mut opts.seats, f51.clone(), 4);
        }
        for seat in &mut opts.seats {
            seat.country = 601;
            seat.altitude = 1_500.0;
            seat.skill = 2;
            seat.payload_id = 12;
            seat.ai_rtb = true;
            seat.start_type = PlaneStart::Air.as_i32();
            seat.events = vec![EventHook {
                kind: EntityEvent::OnKilled,
                then: EventThen::AllDestroyed,
            }];
        }
        opts.seats[0].role = FlightRole::Lead;
        for i in 1..4 {
            opts.seats[i].role = FlightRole::Follows(0);
        }
        apply_formation_numbers(&mut opts.seats, 0, 4);
        let mut form = OrderSpec::default();
        form.kind = OrderKind::Formation;
        form.formation_type = AIR_PAIRS;
        let mut ip = placed_goto(1, 1, -8_000.0, 6_000.0, None);
        ip.wp_area_m = Some(1_000.0);
        let mut run = placed_goto(3, 1, 0.0, 0.0, None);
        run.wp_area_m = Some(5_000.0);
        let mut attack = OrderSpec::default();
        attack.kind = OrderKind::AttackArea;
        attack.set_attack_area_target(AttackAreaTarget::GroundTargets);
        attack.attack_area = 3_000.0;
        attack.time_s = 59_940.0;
        attack.priority = 1;
        let mut tot = OrderSpec::default();
        tot.kind = OrderKind::TimeOnTarget;
        tot.time_s = 600.0;
        tot.bingo_exit = true;
        let mut home = placed_goto(2, 2, -35_000.0, 25_000.0, None);
        home.wp_area_m = Some(1_000.0);
        let mut done = OrderSpec::default();
        done.kind = OrderKind::MissionComplete;
        opts.seats[0].orders = vec![form.clone(), ip, run, attack, tot, form, home, done];
        let lead = &mut opts.seats[0];
        lead.engage_enemy_m = 3_000.0;
        lead.engage_s = 240.0;
        lead.engage_area_m = 15_000.0;
        lead.engage_route_only = true;
        lead.engage_dump = true;
        opts.zone_out_enabled = false;
        opts.zone_coalition = zone_watching_the_other_side(&opts.seats, opts.zone_coalition);
        opts.waypoint_speed = 400.0;
        opts.waypoint_altitude = 1_500.0;
        opts
    }

    #[test]
    fn f51_close_support_dumps_and_fights_on_the_way_in() {
        let opts = f51_close_support();
        let pack = generate_template(&opts).unwrap();
        if let Ok(path) = std::env::var("F51_SAMPLE_OUT") {
            std::fs::write(path, crate::serialize::serialize_group(&pack)).unwrap();
        }
        let ids = |e: &Il2Entity| e.index.unwrap();
        pack.for_each(&mut |e| {
            if e.block_type == "Plane" {
                assert_eq!(e.property("PayloadId"), Some("12"));
            }
        });
        // Out of heavy ordnance (bombs and rockets) → leave.
        let out = named(&pack, OUT_OF_BOMBS);
        assert_eq!(out.property("Counter"), Some("4"));
        let events = entity_events(&pack);
        let once = named(&pack, &format!("{OUT_OF_BOMBS} 1"));
        assert!(events.contains(&(9, ids(once))));
        // Jumped on the way in: dump, then fight over the whole route.
        let brk = named(&pack, ENGAGE_BREAK);
        assert_eq!(brk.property("EmergencyOrdnanceDrop"), Some("1"));
        assert!(
            pack.find_by_name(ENGAGE_AIR).is_none(),
            "the way-in area is named Engage Air Route"
        );
        let air = named(&pack, ENGAGE_AIR_ROUTE);
        assert!(is_engage_area(air));
        let zone = named(&pack, "Zone IN").pos_xz().unwrap();
        let (hx, hz) = named(&pack, "WP 2").pos_xz().unwrap();
        let reach = (hx - zone.0).hypot(hz - zone.1);
        let r: f64 = air.property("AttackArea").unwrap().parse().unwrap();
        assert!(
            (r - (reach + ENGAGE_ROUTE_MARGIN_M)).abs() < 1.0,
            "{r} vs {reach}"
        );
        let scrub = named(&pack, ENGAGE_SCRUB);
        assert!(
            scrub.targets.contains(&ids(out)),
            "dumping raises BingoBombs: the out-of-bombs exit must not end the fight"
        );
        let off = named(&pack, "Deactivate Engage");
        let attack_delay = named(&pack, "AttackArea 1");
        assert!(
            attack_delay.targets.contains(&ids(off)),
            "the attack starting ends the watch"
        );
        // Map placement stretches the fight area over a longer way in.
        let mut placed = pack.clone();
        assert!(place_strike_at(
            &mut placed,
            StrikePose {
                target_x: 200_000.0,
                target_z: 200_000.0,
                start_x: 140_000.0,
                start_z: 200_000.0,
                ip_x: 190_000.0,
                ip_z: 200_000.0,
            }
        ));
        let r2: f64 = named(&placed, ENGAGE_AIR_ROUTE)
            .property("AttackArea")
            .unwrap()
            .parse()
            .unwrap();
        assert!(
            (r2 - (60_000.0 + ENGAGE_ROUTE_MARGIN_M)).abs() < 1.0,
            "{r2}"
        );
        assert_eq!(
            named(&placed, ENGAGE_AIR_ROUTE).pos_xz(),
            Some((200_000.0, 200_000.0))
        );
    }

    #[test]
    fn f51_close_support_round_trips_through_load() {
        let opts = f51_close_support();
        let pack = generate_template(&opts).unwrap();
        let loaded = load_template(&pack, &bundled_catalog()).unwrap();
        let dropped: Vec<_> = loaded
            .warnings
            .iter()
            .filter(|w| !w.starts_with("Unit positions did not match"))
            .collect();
        assert!(dropped.is_empty(), "unexpected warnings: {dropped:?}");
        let lead = &loaded.options.seats[0];
        assert!(lead.engage_route_only && lead.engage_dump);
        assert!((lead.engage_enemy_m - 3_000.0).abs() < 0.5);
        assert!(loaded.options.seats.iter().all(|s| s.payload_id == 12));
        let again = generate_template(&loaded.options).unwrap();
        assert_eq!(logic_signature(&again), logic_signature(&pack));
    }

    #[test]
    fn special_settings_are_written_and_read_back() {
        // Heavy raid: Bombs Away radius / failsafe / delay, abort drop and delay.
        let mut opts = b29_raid();
        apply_mission_package(&mut opts.seats, 0, MissionPackage::Strike, 4_000.0).unwrap();
        let tot = opts.seats[0]
            .orders
            .iter()
            .position(|o| o.kind == OrderKind::TimeOnTarget)
            .unwrap();
        {
            let t = &mut opts.seats[0].orders[tot];
            assert!((t.bombs_radius_m - 5_000.0).abs() < 0.1, "default kept");
            assert!((t.bombs_failsafe_s - 60.0).abs() < 0.1, "default kept");
            t.bombs_radius_m = 3_500.0;
            t.bombs_failsafe_s = 120.0;
            t.time_s = 8.0;
        }
        opts.seats[0].abort_drop = false;
        opts.seats[0].abort_rtb_s = 10.0;
        let pack = generate_template(&opts).unwrap();
        assert_eq!(named(&pack, BOMBS_AWAY).property("Radius"), Some("3500"));
        assert_eq!(named(&pack, FAILSAFE_TARGET).property("Time"), Some("720"));
        assert_eq!(named(&pack, "Time on Target 1").property("Time"), Some("8"));
        assert_eq!(
            named(&pack, ABORT_DROP).property("EmergencyOrdnanceDrop"),
            Some("0")
        );
        assert_eq!(named(&pack, ABORT_RTB).property("Time"), Some("10"));
        let back = load_template(&pack, &bundled_catalog()).unwrap().options;
        let t = back.seats[0]
            .orders
            .iter()
            .find(|o| o.kind == OrderKind::TimeOnTarget)
            .unwrap();
        assert!((t.bombs_radius_m - 3_500.0).abs() < 0.5);
        assert!((t.bombs_failsafe_s - 120.0).abs() < 0.5);
        assert!(!back.seats[0].abort_drop);
        assert!((back.seats[0].abort_rtb_s - 10.0).abs() < 0.01);

        // Yak: leave when 3 of 4 are out of ammo; engage at low priority.
        let mut opts = yak_light_strike();
        let tot = opts.seats[0]
            .orders
            .iter()
            .position(|o| o.kind == OrderKind::TimeOnTarget)
            .unwrap();
        opts.seats[0].orders[tot].bingo_count = 3;
        opts.seats[0].engage_priority = 0;
        let pack = generate_template(&opts).unwrap();
        assert_eq!(named(&pack, OUT_OF_AMMO).property("Counter"), Some("3"));
        let air = pack
            .find_by_name(ENGAGE_AIR)
            .filter(|e| e.block_type == "MCU_CMD_AttackArea")
            .unwrap();
        assert_eq!(air.property("Priority"), Some("0"));
        let back = load_template(&pack, &bundled_catalog()).unwrap().options;
        let t = back.seats[0]
            .orders
            .iter()
            .find(|o| o.kind == OrderKind::TimeOnTarget)
            .unwrap();
        assert_eq!(t.bingo_count, 3);
        assert_eq!(back.seats[0].engage_priority, 0);
        let again = generate_template(&back).unwrap();
        assert_eq!(logic_signature(&again), logic_signature(&pack));
        // The whole flight loads back as 0 (the default), not as 4.
        let pack = generate_template(&yak_light_strike()).unwrap();
        let back = load_template(&pack, &bundled_catalog()).unwrap().options;
        assert!(
            back.seats[0]
                .orders
                .iter()
                .any(|o| o.kind == OrderKind::TimeOnTarget && o.bingo_count == 0)
        );
    }
}
