//! recce.rs — armed reconnaissance markers on a ground group
//!
//! Adds a `Recce` subgroup to one army copy (a template, or one numbered
//! copy of a pack). It is the logic Erik's hand-built recce groups use
//! (`RecceBM13`, `RecceCP`, `RecceTrucks`), with three changes:
//!
//! * **Per coalition.** The side that owns the group sees a friendly box
//!   around it as soon as the group starts. The other side (the one flying
//!   the armed reconnaissance) sees its own box only after one of its
//!   planes comes within the spotting circle, plus a subtitle.
//! * **Starts with the group.** The arm timer is pulsed by whatever starts
//!   the copy: the Army Generator randomizer's win (so copies that lose
//!   the draw never show a box), the template's own Mission Begin, or a
//!   Mission Begin of its own when nothing else starts it. The old groups
//!   used a Mission Begin inside `Recc`, which the randomizer silences, so
//!   a randomized copy never armed its spotting zone.
//! * **Destroyed means gone.** Each unit's OnKilled (event 13; two of the
//!   old groups counted OnDamaged, 12, which repeats on every hit) feeds a
//!   counter at [`DESTROYED_PCT`] of the units. When it fills, both boxes
//!   are cleared after 60 s, and after 120 s the X is drawn for both sides
//!   and the whole group is deactivated: its units, the MCUs that would
//!   activate or spawn them again, and the spotting logic.
//! * **Short tags.** Map tags and subtitles name the copy by what most of
//!   its units are ([`short_label`]: Armor, Artillery, Supply, Train,
//!   Traffic Jam for a choke point, …), not by the long card name. The X
//!   is always drawn upright (two diagonals), whatever the box's turn.
//!
//! Icon text is written with placeholder ids from [`RecceText`]; the base
//! map calls [`assign_text`] once the real localization ids are known.
//!
//! ## Public API
//! * `RECCE_GROUP`, `DESTROYED_PCT`, `RecceText`
//! * `has_recce` (also true for the old `Recc` groups), `strip_recce`
//! * `apply_recce` — strip and add on every copy of a loaded army
//! * `short_label` — the tag a copy gets (most common unit category)
//! * `assign_text` — placeholder ids → localization ids
//!
//! ## Used by
//! * ui/map.rs — Forces › Ground units › Recce (`build_loaded_army_packs`,
//!   `build_base_map`), base map load.

use std::collections::{HashMap, HashSet};

use crate::ast::Il2Entity;
use crate::locale::LocaleTable;
use crate::placement::mix_index;

pub const RECCE_GROUP: &str = "Recce";
/// Name Erik's hand-built groups use. Read and replaced.
const LEGACY_GROUP: &str = "Recc";
/// Share of a group's units that must be killed before it counts as destroyed.
pub const DESTROYED_PCT: u32 = 60;
const ON_KILLED: &str = "13";
const SPOT_RADIUS_M: f64 = 1_000.0;
const BOX_RADIUS_M: f64 = 1_500.0;
const BOX_SHOW_S: &str = "2";
const BOX_CLEAR_S: &str = "60";
const CROSS_SHOW_S: &str = "120";
/// Placeholder localization ids start here; `assign_text` swaps them.
pub const LC_PLACEHOLDER: i32 = 1_900_000_000;

/// Text for the icons and subtitles of one build, under placeholder ids.
#[derive(Debug, Clone)]
pub struct RecceText {
    next: i32,
    items: Vec<(i32, String)>,
}

impl Default for RecceText {
    fn default() -> Self {
        Self {
            next: LC_PLACEHOLDER,
            items: Vec::new(),
        }
    }
}

impl RecceText {
    fn push(&mut self, text: impl Into<String>) -> i32 {
        let id = self.next;
        self.next += 1;
        self.items.push((id, text.into()));
        id
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// True when the copy carries a recce subgroup (ours or the old `Recc`).
pub fn has_recce(copy: &Il2Entity) -> bool {
    let mut found = false;
    copy.for_each(&mut |e| {
        if e.block_type == "Group" && e.name().is_some_and(is_recce_name) {
            found = true;
        }
    });
    found
}

pub(crate) fn is_recce_name(name: &str) -> bool {
    name == RECCE_GROUP || name == LEGACY_GROUP
}

/// Remove every recce subgroup from `copy`, and the links into it. A
/// counter or timer whose only targets were in the subgroup goes too (the
/// old groups kept their destroyed counter outside `Recc`), and so do
/// OnEvent entries that pointed at anything removed. Returns true when
/// something was removed.
pub fn strip_recce(copy: &mut Il2Entity) -> bool {
    let mut removed: HashSet<i32> = HashSet::new();
    remove_groups(copy, &mut removed);
    if removed.is_empty() {
        return false;
    }
    loop {
        let mut orphans = Vec::new();
        copy.for_each(&mut |e| {
            if !matches!(e.block_type.as_str(), "MCU_Counter" | "MCU_Timer") {
                return;
            }
            let Some(id) = e.index else { return };
            if removed.contains(&id) || e.targets.is_empty() {
                return;
            }
            if e.targets.iter().all(|t| removed.contains(t)) {
                orphans.push(id);
            }
        });
        if orphans.is_empty() {
            break;
        }
        removed.extend(orphans.iter().copied());
        remove_ids(copy, &removed);
    }
    copy.for_each_mut(&mut |e| {
        if e.targets.iter().any(|t| removed.contains(t)) {
            let keep: Vec<i32> = e.targets.iter().copied().filter(|t| !removed.contains(t)).collect();
            e.set_targets(keep);
        }
        if e.objects.iter().any(|t| removed.contains(t)) {
            let keep: Vec<i32> = e.objects.iter().copied().filter(|t| !removed.contains(t)).collect();
            e.set_objects(keep);
        }
        drop_events_to(e, &removed);
    });
    true
}

fn remove_groups(e: &mut Il2Entity, removed: &mut HashSet<i32>) {
    e.children.retain_mut(|child| {
        if child.block_type == "Group" && child.name().is_some_and(is_recce_name) {
            child.for_each(&mut |c| {
                if let Some(id) = c.index {
                    removed.insert(id);
                }
            });
            false
        } else {
            remove_groups(child, removed);
            true
        }
    });
}

fn remove_ids(e: &mut Il2Entity, removed: &HashSet<i32>) {
    e.children.retain_mut(|child| {
        if child.index.is_some_and(|id| removed.contains(&id)) && child.block_type.starts_with("MCU_") {
            false
        } else {
            remove_ids(child, removed);
            true
        }
    });
}

fn drop_events_to(e: &mut Il2Entity, removed: &HashSet<i32>) {
    let mut emptied = false;
    for wrap in &mut e.children {
        if wrap.block_type != "OnEvents" {
            continue;
        }
        wrap.children.retain(|ev| {
            ev.property("TarId")
                .and_then(|t| t.trim().parse::<i32>().ok())
                .is_none_or(|t| !removed.contains(&t))
        });
        emptied |= wrap.children.is_empty();
    }
    if emptied {
        e.children
            .retain(|c| c.block_type != "OnEvents" || !c.children.is_empty());
    }
}

/// Strip old recce logic from every copy and, when `on`, add a fresh
/// `Recce` group to each (over `recon::army_copy_paths(root)`); a copy
/// without units is left alone. Each copy is tagged with [`short_label`].
/// Returns how many copies were marked.
pub fn apply_recce(root: &mut Il2Entity, eastern: bool, on: bool, text: &mut RecceText) -> usize {
    let paths = crate::recon::army_copy_paths(root);
    for path in &paths {
        strip_recce(crate::recon::entity_at_mut(root, path));
    }
    if !on {
        return 0;
    }
    let mut next_id = root.max_index() + 1;
    let mut marked = 0usize;
    for path in &paths {
        let copy = crate::recon::entity_at(root, path);
        let Some(plan) = Plan::read(copy) else {
            continue;
        };
        let label = short_label(copy);
        let starters = find_starters(root, path);
        let first_id = next_id;
        let group = build_group(&plan, eastern, label, starters.is_empty(), &mut next_id, text);
        let arm = first_id + 1; // see build_group: group, then arm timer
        {
            let copy = crate::recon::entity_at_mut(root, path);
            for &unit in &plan.entities {
                push_on_killed(copy, unit, plan.counter_id(first_id));
            }
            copy.children.push(group);
        }
        for id in starters {
            root.for_each_mut(&mut |e| {
                if e.index == Some(id) && e.block_type.starts_with("MCU_") {
                    e.append_target(arm);
                }
            });
        }
        marked += 1;
    }
    marked
}

/// Unit category used for the short tag, in tie-break order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Category {
    Armor,
    Artillery,
    AntiAir,
    Supply,
    Infantry,
    Train,
    Ships,
    Radar,
}

impl Category {
    const ALL: [Self; 8] = [
        Self::Armor,
        Self::Artillery,
        Self::AntiAir,
        Self::Supply,
        Self::Infantry,
        Self::Train,
        Self::Ships,
        Self::Radar,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Armor => "Armor",
            Self::Artillery => "Artillery",
            Self::AntiAir => "Anti-air",
            Self::Supply => "Supply",
            Self::Infantry => "Infantry",
            Self::Train => "Train",
            Self::Ships => "Ships",
            Self::Radar => "Radar",
        }
    }

    /// One unit (a Vehicle, Ship or Train block) by its script.
    fn of_unit(block_type: &str, script: Option<&str>) -> Option<Self> {
        use crate::model_spec::ModelClass as C;
        match block_type {
            "Ship" => return Some(Self::Ships),
            "Train" => return Some(Self::Train),
            "Vehicle" => {}
            _ => return None,
        }
        let script = script.filter(|s| !s.is_empty())?;
        if crate::weapon_range::is_infantry_script(script) {
            return Some(Self::Infantry);
        }
        Some(match crate::model_spec::class_for(script) {
            C::Armor | C::TankDestroyer | C::Spg => Self::Armor,
            C::Artillery | C::Mortar | C::RocketArtillery => Self::Artillery,
            C::LightAaa | C::LightFlak | C::HeavyFlak => Self::AntiAir,
            C::Truck | C::Jeep | C::Tractor => Self::Supply,
            C::Infantry | C::MachineGun => Self::Infantry,
            C::Locomotive => Self::Train,
            C::CargoShip | C::Destroyer | C::TorpedoBoat | C::LandingCraft | C::Gunboat | C::SmallBoat => {
                Self::Ships
            }
            C::Radar => Self::Radar,
            _ => return None,
        })
    }
}

/// Short map tag for one army copy: "Traffic Jam" for a choke point, else
/// the category most of its units belong to (ties go to the earlier of
/// Armor, Artillery, Anti-air, Supply, Infantry, Train, Ships, Radar). A
/// copy whose units are all unknown falls back to the group's class.
pub fn short_label(copy: &Il2Entity) -> &'static str {
    if crate::chokepoint::is_choke_point(copy) {
        return "Traffic Jam";
    }
    let mut counts = [0usize; Category::ALL.len()];
    walk_outside_overlays(copy, &mut |e| {
        if let Some(c) = Category::of_unit(&e.block_type, e.property("Script")) {
            counts[Category::ALL.iter().position(|k| *k == c).unwrap_or(0)] += 1;
        }
    });
    let best = counts.iter().copied().max().unwrap_or(0);
    if best == 0 {
        return crate::weapon_range::classify_army_unit(copy).label();
    }
    let i = counts.iter().position(|&n| n == best).unwrap_or(0);
    Category::ALL[i].label()
}

/// What the recce logic needs from one copy.
struct Plan {
    /// Unit entity ids (MCU_TR_Entity linked to a Vehicle, Ship or Train).
    entities: Vec<i32>,
    positions: Vec<(f64, f64)>,
    y: f64,
    /// MCUs that would bring the units back: Activate / Spawner naming them.
    revivers: Vec<i32>,
}

impl Plan {
    fn read(copy: &Il2Entity) -> Option<Self> {
        let mut entities = Vec::new();
        let mut positions = Vec::new();
        let mut ys = Vec::new();
        walk_outside_overlays(copy, &mut |e| {
            if !matches!(e.block_type.as_str(), "Vehicle" | "Ship" | "Train") {
                return;
            }
            let Some(link) = e.property("LinkTrId").and_then(|v| v.trim().parse::<i32>().ok()) else {
                return;
            };
            if link <= 0 {
                return;
            }
            let Some(p) = e.pos_xz() else { return };
            entities.push(link);
            positions.push(p);
            if let Some(y) = e.property("YPos").and_then(|v| v.parse::<f64>().ok()) {
                ys.push(y);
            }
        });
        if entities.is_empty() {
            return None;
        }
        let set: HashSet<i32> = entities.iter().copied().collect();
        let mut revivers = Vec::new();
        walk_outside_overlays(copy, &mut |e| {
            if matches!(e.block_type.as_str(), "MCU_Activate" | "MCU_Spawner")
                && e.objects.iter().any(|o| set.contains(o))
                && let Some(id) = e.index
            {
                revivers.push(id);
            }
        });
        let y = if ys.is_empty() {
            0.0
        } else {
            ys.iter().sum::<f64>() / ys.len() as f64
        };
        Some(Self {
            entities,
            positions,
            y,
            revivers,
        })
    }

    fn need(&self) -> usize {
        let n = self.entities.len();
        ((n * DESTROYED_PCT as usize).div_ceil(100)).clamp(1, n)
    }

    fn centroid(&self) -> (f64, f64) {
        let n = self.positions.len() as f64;
        (
            self.positions.iter().map(|p| p.0).sum::<f64>() / n,
            self.positions.iter().map(|p| p.1).sum::<f64>() / n,
        )
    }

    fn spread(&self) -> f64 {
        let c = self.centroid();
        self.positions
            .iter()
            .map(|p| (p.0 - c.0).hypot(p.1 - c.1))
            .fold(0.0, f64::max)
    }

    /// Counter id inside the group built by `build_group` from `first_id`.
    fn counter_id(&self, first_id: i32) -> i32 {
        first_id + COUNTER_SLOT
    }
}

/// Order of ids handed out by `build_group`, relative to its first id.
const COUNTER_SLOT: i32 = 7;

/// Pre-order walk that skips recce and choke-point overlay groups.
fn walk_outside_overlays(e: &Il2Entity, f: &mut impl FnMut(&Il2Entity)) {
    f(e);
    for child in &e.children {
        if child.block_type == "Group" && child.name().is_some_and(crate::recon::is_overlay_group_name) {
            continue;
        }
        walk_outside_overlays(child, f);
    }
}

/// MCUs that start this copy, so the recce arms with it.
///
/// 1. A Mission Begin inside the copy that still has targets.
/// 2. Any MCU outside the copy (the Army Generator randomizer) that pulses
///    something inside it. Activate / Deactivate / Delete do not start it.
///
/// Empty means nothing starts the copy from outside; the group then gets
/// its own Mission Begin.
fn find_starters(root: &Il2Entity, path: &[usize]) -> Vec<i32> {
    let copy = crate::recon::entity_at(root, path);
    let mut inside = Vec::new();
    walk_outside_overlays(copy, &mut |e| {
        if e.block_type == "MCU_TR_MissionBegin"
            && !e.targets.is_empty()
            && let Some(id) = e.index
        {
            inside.push(id);
        }
    });
    if !inside.is_empty() {
        return inside;
    }
    let mut copy_ids: HashSet<i32> = HashSet::new();
    copy.for_each(&mut |e| {
        if let Some(id) = e.index {
            copy_ids.insert(id);
        }
    });
    let mut out = Vec::new();
    outside_walk(root, path, 0, &mut |e| {
        if matches!(
            e.block_type.as_str(),
            "MCU_Activate" | "MCU_Deactivate" | "MCU_Delete"
        ) || !e.block_type.starts_with("MCU_")
        {
            return;
        }
        if e.targets.iter().any(|t| copy_ids.contains(t))
            && let Some(id) = e.index
            && !out.contains(&id)
        {
            out.push(id);
        }
    });
    out
}

/// Walk `e` but skip the subtree at `path` (relative to `e`).
fn outside_walk(e: &Il2Entity, path: &[usize], depth: usize, f: &mut impl FnMut(&Il2Entity)) {
    if depth == path.len() {
        return;
    }
    f(e);
    for (i, child) in e.children.iter().enumerate() {
        if path.get(depth) == Some(&i) {
            outside_walk(child, path, depth + 1, f);
        } else {
            child.for_each(f);
        }
    }
}

fn push_on_killed(copy: &mut Il2Entity, entity_id: i32, counter: i32) {
    copy.for_each_mut(&mut |e| {
        if e.block_type != "MCU_TR_Entity" || e.index != Some(entity_id) {
            return;
        }
        let tar = counter.to_string();
        let pos = e.children.iter().position(|c| c.block_type == "OnEvents");
        let wrap = match pos {
            Some(i) => &mut e.children[i],
            None => {
                e.children.push(Il2Entity::new("OnEvents"));
                e.children.last_mut().expect("just pushed")
            }
        };
        if wrap.children.iter().any(|ev| {
            ev.property("Type") == Some(ON_KILLED) && ev.property("TarId") == Some(tar.as_str())
        }) {
            return;
        }
        let mut ev = Il2Entity::new("OnEvent");
        ev.set_property("Type", ON_KILLED);
        ev.set_property("TarId", tar);
        wrap.children.push(ev);
    });
}

/// Coalition of a side in the Options country table: DPRK 1, NATO 2.
fn coalition(eastern: bool) -> u8 {
    if eastern { 1 } else { 2 }
}

struct Ids<'a>(&'a mut i32);

impl Ids<'_> {
    fn take(&mut self) -> i32 {
        let id = *self.0;
        *self.0 += 1;
        id
    }
}

fn build_group(
    plan: &Plan,
    eastern: bool,
    label: &str,
    own_start: bool,
    next_id: &mut i32,
    text: &mut RecceText,
) -> Il2Entity {
    let mut ids = Ids(next_id);
    let owner = coalition(eastern);
    let recon = coalition(!eastern);
    let owner_side = if eastern { "DPRK" } else { "NATO" };
    let recon_side = if eastern { "NATO" } else { "DPRK" };
    let c = plan.centroid();
    let spread = plan.spread();
    let y = plan.y;

    // Fixed id order (COUNTER_SLOT relies on it).
    let group_id = ids.take(); // +0
    let arm = ids.take(); // +1
    let show_owner = ids.take(); // +2
    let spot = ids.take(); // +3
    let spot_once = ids.take(); // +4
    let show_delay = ids.take(); // +5
    let show_recon = ids.take(); // +6
    let counter = ids.take(); // +7
    debug_assert_eq!(counter - group_id, COUNTER_SLOT);
    let stop = ids.take();
    let clear_delay = ids.take();
    let clear = ids.take();
    let cross_delay = ids.take();
    let show_cross = ids.take();
    let remove = ids.take();
    let spotted_sub = ids.take();
    let destroyed_sub = ids.take();
    let owner_icons: Vec<i32> = (0..4).map(|_| ids.take()).collect();
    let recon_icons: Vec<i32> = (0..4).map(|_| ids.take()).collect();
    let cross_icons: Vec<i32> = (0..4).map(|_| ids.take()).collect();
    let begin = own_start.then(|| ids.take());

    // Box: a diamond around a point near the units, so it shows the area
    // and not the exact spot.
    let seed = mix_index(
        label.bytes().fold(0xC0FF_EE11u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b))),
        ((c.0 / 10.0).round() as i64 as u64) ^ (((c.1 / 10.0).round() as i64 as u64) << 21),
    );
    let unit = |k: u64| (mix_index(seed, k) % 10_000) as f64 / 10_000.0;
    let off_r = 150.0 + 250.0 * unit(1);
    let off_a = unit(2) * std::f64::consts::TAU;
    let center = (c.0 + off_r * off_a.cos(), c.1 + off_r * off_a.sin());
    let radius = BOX_RADIUS_M.max(spread + 700.0) + off_r;
    let phase = unit(3) * std::f64::consts::FRAC_PI_2;
    let corners: Vec<(f64, f64)> = (0..4)
        .map(|k| {
            let a = phase + f64::from(k) * std::f64::consts::FRAC_PI_2;
            let r = radius * (0.92 + 0.16 * unit(10 + k as u64));
            (center.0 + r * a.cos(), center.1 + r * a.sin())
        })
        .collect();
    // The X is never turned with the box: IL-2's X axis is north and Z
    // east, so corners at 45°, 135°, 225° and 315° give two diagonals
    // that read as an upright "X" on the map.
    let cross_r = radius * 0.72;
    let cross: Vec<(f64, f64)> = (0..4)
        .map(|k| {
            let a = std::f64::consts::FRAC_PI_4 + f64::from(k) * std::f64::consts::FRAC_PI_2;
            (center.0 + cross_r * a.cos(), center.1 + cross_r * a.sin())
        })
        .collect();

    // Logic MCUs sit in a short row beside the units.
    let mut slot = 0.0;
    let mut at = || {
        slot += 1.0;
        (c.0 + 250.0, c.1 - 400.0 + slot * 60.0)
    };

    let mut g = Il2Entity::new("Group");
    g.set_name(RECCE_GROUP);
    g.index = Some(group_id);
    g.set_property("Index", group_id.to_string());
    g.set_property(
        "Desc",
        format!("\"Recce: {owner_side} box at start, {recon_side} box when spotted, X at {DESTROYED_PCT}% killed\""),
    );

    if let Some(begin) = begin {
        let mut mb = mcu("MCU_TR_MissionBegin", "Recce Mission Begin", begin, at(), y);
        mb.set_targets(vec![arm]);
        mb.set_property("Enabled", "1");
        g.children.push(mb);
    }
    g.children.push(timer("Recce Arm", arm, at(), y, "1", vec![show_owner, spot]));
    g.children.push(activate("Recce Show Friendly", show_owner, at(), y, owner_icons.clone()));
    let mut cz = mcu("MCU_CheckZone", "Recce Spotted", spot, c, y);
    cz.set_targets(vec![show_delay, spot_once]);
    cz.set_property("Zone", format!("{}", SPOT_RADIUS_M.max(spread + 500.0).round()));
    cz.set_property("Cylinder", "1");
    cz.set_property("Closer", "1");
    cz.set_property("PlaneCoalitions", format!("[{recon}]"));
    g.children.push(cz);
    g.children.push(deactivate("Recce Spotted Once", spot_once, at(), y, vec![spot], vec![]));
    g.children.push(timer(
        "Recce Show Delay",
        show_delay,
        at(),
        y,
        BOX_SHOW_S,
        vec![show_recon, spotted_sub],
    ));
    g.children.push(activate("Recce Show Spotted", show_recon, at(), y, recon_icons.clone()));

    let mut counter_mcu = mcu("MCU_Counter", "Recce Destroyed", counter, at(), y);
    counter_mcu.set_targets(vec![stop, clear_delay, cross_delay]);
    counter_mcu.set_property("Counter", plan.need().to_string());
    counter_mcu.set_property("Dropcount", "0");
    g.children.push(counter_mcu);
    g.children.push(deactivate(
        "Recce Stop",
        stop,
        at(),
        y,
        vec![arm, spot, show_delay, show_recon, show_owner],
        vec![],
    ));
    g.children.push(timer("Recce Clear Boxes Delay", clear_delay, at(), y, BOX_CLEAR_S, vec![clear]));
    let mut boxes = owner_icons.clone();
    boxes.extend(recon_icons.iter().copied());
    g.children.push(deactivate("Recce Clear Boxes", clear, at(), y, boxes, vec![]));
    g.children.push(timer(
        "Recce Destroyed Delay",
        cross_delay,
        at(),
        y,
        CROSS_SHOW_S,
        vec![show_cross, remove, destroyed_sub],
    ));
    g.children.push(activate("Recce Show Destroyed", show_cross, at(), y, cross_icons.clone()));
    g.children.push(deactivate(
        "Recce Remove Group",
        remove,
        at(),
        y,
        plan.revivers.clone(),
        plan.entities.clone(),
    ));

    let spotted_text = text.push(format!("Recon: {label} spotted. It is marked on your map."));
    g.children.push(subtitle("Recce Spotted Subtitle", spotted_sub, at(), y, spotted_text, recon, (150, 20, 20)));
    let destroyed_text = text.push(format!("{label} destroyed."));
    g.children.push(subtitle(
        "Recce Destroyed Subtitle",
        destroyed_sub,
        at(),
        y,
        destroyed_text,
        recon,
        (150, 20, 20),
    ));

    // Friendly box (owner): dark blue, dashed. Enemy box (recon): red, dashed.
    let owner_style = Style {
        rgb: (0, 60, 150),
        line: 3,
        coalitions: format!("[{owner}]"),
    };
    let recon_style = Style {
        rgb: (150, 0, 0),
        line: 3,
        coalitions: format!("[{recon}]"),
    };
    let cross_style = Style {
        rgb: (0, 0, 0),
        line: 1,
        coalitions: "[1, 2]".into(),
    };
    push_ring(
        &mut g,
        &owner_icons,
        &corners,
        y,
        &owner_style,
        text,
        label,
        "Friendly forces. The enemy sees this box only after its reconnaissance finds them.",
    );
    push_ring(
        &mut g,
        &recon_icons,
        &corners,
        y,
        &recon_style,
        text,
        label,
        "Enemy forces reported here by reconnaissance. Find and destroy them.",
    );
    // X: two lines, each two icons.
    for (line, (a, b)) in [(0usize, 2usize), (1, 3)].into_iter().enumerate() {
        let (ia, ib) = (cross_icons[line * 2], cross_icons[line * 2 + 1]);
        let name = if line == 0 {
            text.push(label)
        } else {
            text.push("")
        };
        let desc = text.push("");
        g.children.push(icon(ia, cross[a], y, &cross_style, name, desc, vec![ib]));
        let (n2, d2) = (text.push(""), text.push(""));
        g.children.push(icon(ib, cross[b], y, &cross_style, n2, d2, vec![]));
    }
    g
}

struct Style {
    rgb: (u8, u8, u8),
    line: u8,
    coalitions: String,
}

#[allow(clippy::too_many_arguments)]
fn push_ring(
    g: &mut Il2Entity,
    ids: &[i32],
    corners: &[(f64, f64)],
    y: f64,
    style: &Style,
    text: &mut RecceText,
    name: &str,
    desc: &str,
) {
    for (k, (&id, &p)) in ids.iter().zip(corners).enumerate() {
        let next = ids[(k + 1) % ids.len()];
        let (n, d) = if k == 0 {
            (text.push(name), text.push(desc))
        } else {
            (text.push(""), text.push(""))
        };
        g.children.push(icon(id, p, y, style, n, d, vec![next]));
    }
}

fn icon(
    id: i32,
    p: (f64, f64),
    y: f64,
    style: &Style,
    lc_name: i32,
    lc_desc: i32,
    targets: Vec<i32>,
) -> Il2Entity {
    let mut e = Il2Entity::new("MCU_Icon");
    e.index = Some(id);
    e.set_property("Index", id.to_string());
    e.set_targets(targets);
    e.set_objects(Vec::new());
    e.set_property("XPos", format!("{:.3}", p.0));
    e.set_property("YPos", format!("{y:.3}"));
    e.set_property("ZPos", format!("{:.3}", p.1));
    e.set_property("XOri", "0");
    e.set_property("YOri", "0");
    e.set_property("ZOri", "0");
    e.set_property("Enabled", "0");
    e.set_property("LCName", lc_name.to_string());
    e.set_property("LCDesc", lc_desc.to_string());
    e.set_property("IconId", "0");
    e.set_property("RColor", style.rgb.0.to_string());
    e.set_property("GColor", style.rgb.1.to_string());
    e.set_property("BColor", style.rgb.2.to_string());
    e.set_property("LineType", style.line.to_string());
    e.set_property("Coalitions", style.coalitions.clone());
    e
}

fn mcu(block: &str, name: &str, id: i32, p: (f64, f64), y: f64) -> Il2Entity {
    let mut e = Il2Entity::new(block);
    e.index = Some(id);
    e.set_property("Index", id.to_string());
    e.set_name(name);
    e.set_property("Desc", "\"\"");
    e.set_targets(Vec::new());
    e.set_objects(Vec::new());
    e.set_property("XPos", format!("{:.3}", p.0));
    e.set_property("YPos", format!("{y:.3}"));
    e.set_property("ZPos", format!("{:.3}", p.1));
    e.set_property("XOri", "0");
    e.set_property("YOri", "0");
    e.set_property("ZOri", "0");
    e
}

fn timer(name: &str, id: i32, p: (f64, f64), y: f64, time: &str, targets: Vec<i32>) -> Il2Entity {
    let mut e = mcu("MCU_Timer", name, id, p, y);
    e.set_targets(targets);
    e.set_property("Time", time);
    e.set_property("Random", "100");
    e
}

fn activate(name: &str, id: i32, p: (f64, f64), y: f64, targets: Vec<i32>) -> Il2Entity {
    let mut e = mcu("MCU_Activate", name, id, p, y);
    e.set_targets(targets);
    e
}

fn deactivate(
    name: &str,
    id: i32,
    p: (f64, f64),
    y: f64,
    targets: Vec<i32>,
    objects: Vec<i32>,
) -> Il2Entity {
    let mut e = mcu("MCU_Deactivate", name, id, p, y);
    e.set_targets(targets);
    e.set_objects(objects);
    e
}

fn subtitle(
    name: &str,
    id: i32,
    p: (f64, f64),
    y: f64,
    lc_text: i32,
    coalition: u8,
    rgb: (u8, u8, u8),
) -> Il2Entity {
    let mut e = mcu("MCU_TR_Subtitle", name, id, p, y);
    e.set_property("Enabled", "1");
    let mut info = Il2Entity::new("SubtitleInfo");
    info.set_property("Duration", "20");
    info.set_property("FontSize", "20");
    info.set_property("HAlign", "1");
    info.set_property("VAlign", "2");
    info.set_property("RColor", rgb.0.to_string());
    info.set_property("GColor", rgb.1.to_string());
    info.set_property("BColor", rgb.2.to_string());
    info.set_property("LCText", lc_text.to_string());
    e.children.push(info);
    e.set_property("Coalitions", format!("[{coalition}]"));
    e
}

/// Swap the placeholder ids in `root` for real localization ids from
/// `next`, and put the text in `locale`. Returns the next free id.
pub fn assign_text(root: &mut Il2Entity, locale: &mut LocaleTable, text: &RecceText, next: i32) -> i32 {
    if text.is_empty() {
        return next;
    }
    let lookup: HashMap<i32, &str> = text.items.iter().map(|(id, s)| (*id, s.as_str())).collect();
    let mut map: HashMap<i32, i32> = HashMap::new();
    let mut next = next;
    root.for_each_mut(&mut |e| {
        for key in ["LCName", "LCDesc", "LCText"] {
            let Some(old) = e.property(key).and_then(|v| v.trim().parse::<i32>().ok()) else {
                continue;
            };
            if old < LC_PLACEHOLDER {
                continue;
            }
            let Some(&words) = lookup.get(&old) else {
                continue;
            };
            let new = *map.entry(old).or_insert_with(|| {
                let id = next;
                next += 1;
                locale.insert(id, words.to_string());
                id
            });
            e.set_property(key, new.to_string());
        }
    });
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_group_file;

    fn bm13() -> Il2Entity {
        parse_group_file(include_str!("../TemplateExamples/Recce/RecceBM13.Group")).expect("parse")
    }

    fn trucks() -> Il2Entity {
        parse_group_file(include_str!("../TemplateExamples/Recce/RecceTrucks.Group")).expect("parse")
    }

    fn find<'a>(root: &'a Il2Entity, name: &str) -> &'a Il2Entity {
        root.find_by_name(name).unwrap_or_else(|| panic!("{name} missing"))
    }

    #[test]
    fn old_recc_and_its_counter_are_removed() {
        let mut root = bm13();
        assert!(has_recce(&root));
        assert!(strip_recce(&mut root));
        assert!(!has_recce(&root));
        assert!(root.find_by_name("Arty Damaged Counter").is_none(), "orphan counter stays");
        let mut dangling = 0;
        let mut ids = HashSet::new();
        root.for_each(&mut |e| {
            if let Some(id) = e.index {
                ids.insert(id);
            }
        });
        root.for_each(&mut |e| {
            for t in &e.targets {
                if !ids.contains(t) {
                    dangling += 1;
                }
            }
            if e.block_type == "OnEvent" {
                dangling += 1; // the only events pointed at the removed counter
            }
        });
        assert_eq!(dangling, 0);
    }

    #[test]
    fn recce_boxes_split_by_coalition_and_destroyed_removes_the_group() {
        let mut root = trucks();
        let mut text = RecceText::default();
        let n = apply_recce(&mut root, true, true, &mut text);
        assert_eq!(n, 1);
        let g = find(&root, RECCE_GROUP);
        let icons: Vec<&Il2Entity> = g.children.iter().filter(|c| c.block_type == "MCU_Icon").collect();
        assert_eq!(icons.len(), 12);
        let coal = |c: &str| icons.iter().filter(|i| i.property("Coalitions") == Some(c)).count();
        assert_eq!(coal("[1]"), 4, "DPRK group: its own side sees the friendly box");
        assert_eq!(coal("[2]"), 4, "NATO flies the recon and sees the spotted box");
        assert_eq!(coal("[1, 2]"), 4, "both sides see the X");

        let spot = find(g, "Recce Spotted");
        assert_eq!(spot.property("PlaneCoalitions"), Some("[2]"));

        // 14 linked units, 60% → 9.
        let counter = find(g, "Recce Destroyed");
        assert_eq!(counter.property("Counter"), Some("9"));
        let cid = counter.index.unwrap();
        let mut killed = 0;
        root.for_each(&mut |e| {
            if e.block_type == "OnEvent"
                && e.property("Type") == Some("13")
                && e.property("TarId") == Some(cid.to_string().as_str())
            {
                killed += 1;
            }
        });
        assert_eq!(killed, 14);

        let remove = find(g, "Recce Remove Group");
        assert_eq!(remove.objects.len(), 14, "every unit entity is deactivated");
        let activate_units = find(&root, "Activate Units").index.unwrap();
        assert!(remove.targets.contains(&activate_units), "Zone IN cannot bring them back");

        // The template's own Mission Begin (Logics) arms the recce.
        let arm = find(g, "Recce Arm").index.unwrap();
        let mut armed_by = Vec::new();
        root.for_each(&mut |e| {
            if e.targets.contains(&arm) && e.block_type != "MCU_Deactivate" {
                armed_by.push(e.block_type.clone());
            }
        });
        assert_eq!(armed_by, vec!["MCU_TR_MissionBegin".to_string()]);
        assert!(g.find_by_name("Recce Mission Begin").is_none());

        // Old Recc is gone, and every link resolves.
        assert!(root.find_by_name("Trigger Recce Check Zone").is_none());
        let mut ids = HashSet::new();
        root.for_each(&mut |e| {
            if let Some(id) = e.index {
                ids.insert(id);
            }
        });
        root.for_each(&mut |e| {
            for t in e.targets.iter().chain(e.objects.iter()) {
                assert!(ids.contains(t), "{} links to missing {t}", e.block_type);
            }
        });
    }

    #[test]
    fn a_copy_nothing_starts_gets_its_own_mission_begin() {
        // BM13 came out of a pack: its Mission Begins were silenced.
        let mut root = bm13();
        let mut text = RecceText::default();
        apply_recce(&mut root, true, true, &mut text);
        let g = find(&root, RECCE_GROUP);
        let mb = find(g, "Recce Mission Begin");
        assert_eq!(mb.targets, vec![find(g, "Recce Arm").index.unwrap()]);
        // Spawner and Activate Unit(s) are both switched off on destruction.
        let remove = find(g, "Recce Remove Group");
        assert!(remove.targets.contains(&find(&root, "Trigger Spawner").index.unwrap()));
        assert!(remove.targets.contains(&find(&root, "Activate Unit(s)").index.unwrap()));
    }

    #[test]
    fn a_randomizer_win_arms_the_recce() {
        let copy = trucks();
        let mut root = Il2Entity::new("Group");
        root.set_name("Pack");
        let mut out = mcu("MCU_Timer", "Out 1", 1, (0.0, 0.0), 0.0);
        let start = find(&copy, "ENABLE / PULSE IN").index.unwrap();
        out.set_targets(vec![start]);
        // Silence the template's own start, as the randomizer does.
        let mut copy = copy;
        copy.for_each_mut(&mut |e| {
            if e.block_type == "MCU_TR_MissionBegin" {
                e.set_targets(vec![]);
            }
        });
        root.children.push(out);
        root.children.push(copy);
        let path = vec![1usize];
        assert_eq!(find_starters(&root, &path), vec![1]);
    }

    #[test]
    fn turning_recce_off_leaves_no_recce_logic() {
        let mut root = trucks();
        let mut text = RecceText::default();
        apply_recce(&mut root, true, true, &mut text);
        apply_recce(&mut root, true, false, &mut text);
        assert!(!has_recce(&root));
        let mut events = 0;
        root.for_each(&mut |e| {
            if e.block_type == "OnEvent" {
                events += 1;
            }
        });
        assert_eq!(events, 0, "the old OnDamaged links and ours are both gone");
    }

    #[test]
    fn placeholder_text_gets_real_ids() {
        let mut root = trucks();
        let mut text = RecceText::default();
        apply_recce(&mut root, false, true, &mut text);
        let mut locale = LocaleTable::default();
        let next = assign_text(&mut root, &mut locale, &text, 500);
        assert!(next > 500);
        let mut high = 0;
        root.for_each(&mut |e| {
            for key in ["LCName", "LCDesc", "LCText"] {
                if let Some(v) = e.property(key).and_then(|v| v.parse::<i32>().ok())
                    && v >= LC_PLACEHOLDER
                {
                    high += 1;
                }
            }
        });
        assert_eq!(high, 0);
        assert!(locale.contains_text("Recon: Supply spotted. It is marked on your map."));
        // NATO group: the recon side is DPRK.
        let g = find(&root, RECCE_GROUP);
        assert_eq!(find(g, "Recce Spotted").property("PlaneCoalitions"), Some("[1]"));
    }

    #[test]
    fn tags_name_what_most_of_the_units_are() {
        assert_eq!(short_label(&trucks()), "Supply");
        assert_eq!(short_label(&bm13()), "Artillery");
        let cp = parse_group_file(include_str!("../TemplateExamples/Recce/RecceCP.Group")).expect("parse");
        assert_eq!(short_label(&cp), "Traffic Jam");

        // 8 tanks and 17 guns: the guns win.
        let unit = |script: &str| {
            let mut v = Il2Entity::new("Vehicle");
            v.set_property("Script", format!("\"LuaScripts\\WorldObjects\\{script}.txt\""));
            v
        };
        let mut mixed = Il2Entity::new("Group");
        for _ in 0..8 {
            mixed.children.push(unit("vehicles\\t34-85"));
        }
        for _ in 0..17 {
            mixed.children.push(unit("vehicles\\studebakerus6-bm13"));
        }
        assert_eq!(short_label(&mixed), "Artillery");
        for _ in 0..10 {
            mixed.children.push(unit("vehicles\\su76m"));
        }
        assert_eq!(short_label(&mixed), "Armor", "18 armored vs 17 guns");
    }

    #[test]
    fn map_tags_are_short_and_the_x_is_upright() {
        let mut root = trucks();
        let mut text = RecceText::default();
        apply_recce(&mut root, true, true, &mut text);
        let g = find(&root, RECCE_GROUP);
        let named: Vec<&str> = g
            .children
            .iter()
            .filter(|c| c.block_type == "MCU_Icon")
            .filter_map(|c| c.property("LCName").and_then(|v| v.parse::<i32>().ok()))
            .filter_map(|id| text.items.iter().find(|(i, _)| *i == id).map(|(_, t)| t.as_str()))
            .filter(|t| !t.is_empty())
            .collect();
        assert_eq!(named, vec!["Supply", "Supply", "Supply"], "friendly box, reported box, X");

        // The X: two lines, each between opposite corners at 45° off north.
        let xz = |e: &Il2Entity| {
            let p = |k: &str| e.property(k).and_then(|v| v.parse::<f64>().ok()).unwrap();
            (p("XPos"), p("ZPos"))
        };
        let x_icons: Vec<&Il2Entity> = g
            .children
            .iter()
            .filter(|c| c.block_type == "MCU_Icon" && c.property("Coalitions") == Some("[1, 2]"))
            .collect();
        assert_eq!(x_icons.len(), 4);
        for a in &x_icons {
            for &t in &a.targets {
                let b = x_icons.iter().find(|i| i.index == Some(t)).expect("line end");
                let ((ax, az), (bx, bz)) = (xz(a), xz(b));
                let (dx, dz) = (bx - ax, bz - az);
                assert!((dx.abs() - dz.abs()).abs() < 0.01, "diagonal, not turned: {dx} {dz}");
            }
        }
        let tops: Vec<(f64, f64)> = x_icons.iter().map(|i| xz(i)).collect();
        let cx = tops.iter().map(|p| p.0).sum::<f64>() / 4.0;
        let cz = tops.iter().map(|p| p.1).sum::<f64>() / 4.0;
        let mut quadrants: Vec<(bool, bool)> = tops.iter().map(|p| (p.0 > cx, p.1 > cz)).collect();
        quadrants.sort();
        assert_eq!(quadrants, vec![(false, false), (false, true), (true, false), (true, true)]);
    }
}
