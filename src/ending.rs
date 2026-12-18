//! ending.rs — how a mission ends once an objective is decided
//!
//! Erik's rules (2026-12-16):
//! * A goal is met while a strike tied to it is in the air: everyone is told,
//!   the mission waits for that strike to leave, then a 5 minute countdown.
//! * A map target or unit goal is met with no tied strike in the air (players
//!   did it): a 10 minute warning, with the same 5 minute countdown.
//! * Both sides meet a goal: the mission ends on the first one's clock, and
//!   both are recorded as met.
//! * Every strike tied to a side's targets is over and the goal is not met:
//!   the raid failed, the defender wins, 5 minute countdown. Not when enough
//!   was destroyed by then. A target that falls later, during the countdown,
//!   still counts: both sides win, as when both meet a goal.
//! * Only strikes tied to the goal are waited for. Players cannot be tracked
//!   in a deathmatch, so nothing waits for them.
//!
//! A strike is tied to a goal when its aircraft are what the goal counts, or
//! when it belongs to the scoring side and attacks within [`TIE_REACH_M`] of
//! something the goal counts.
//!
//! ## How it is wired
//! Each tied strike's bring-up timer switches its `Clear` timers off and its
//! MISSION END switches them on again. A check runs through one `Clear` per
//! tied strike; a strike in the air stops the pulse, and that strike's end runs
//! the check again. Switching a timer and pulsing it never share a tick, and
//! every order works whether the game holds or drops the countdown of a timer
//! that is switched off (see `airtask::logic_sim`).
//!
//! The result (`MCU_TR_MissionObjective`) fires only at the end of the
//! countdown: the dedicated server ends the mission by itself a few seconds
//! after it.
//!
//! ## Public API
//! * `find_strikes` / `Strike` — the strikes in a base map
//! * `Goal`, `Tied`, `build` — the whole ending, added to the Objectives group
//! * `hook_strikes`, `hook_goals` — the links into it
//! * `LAUNCHED` / `FINISHED` — the only blocks a strike may link to
//!
//! ## Used by
//! * objectives.rs — `apply_objectives`

use crate::ast::Il2Entity;
use crate::locale::LocaleTable;
use crate::objectives::ObjectiveSide;

/// A strike attacks something a goal counts when its aim is this close to it.
/// In the BrokenProps missions the meant strikes are within 130 m.
pub const TIE_REACH_M: f64 = 1_000.0;
/// Minutes of countdown once nothing is waited for.
const COUNTDOWN_S: u32 = 300;
/// Translator Mission End waits this much longer, so the result is in first.
const AFTER_RESULT_S: u32 = 5;
/// Extra wait, before the countdown, when no tied strike is in the air.
const WARNING_S: u32 = 300;
/// The countdown starts this long after a goal even if a strike never leaves.
/// The longest way home in the missions so far is 20 minutes.
const BACKUP_S: u32 = 1_800;
/// Marks draw and pass for a few seconds before they launch.
const LAST_LAUNCH_MARGIN_S: f64 = 60.0;

pub const LAUNCHED: &str = "Strike Launched";
pub const FINISHED: &str = "Strike Finished";
pub const END_ONCE: &str = "Mission End Once";
/// "NATO Raid Reached Goal": the raid can no longer fail.
const REACHED: &str = "Reached Goal";
const END_GROUP: &str = "Mission End Countdown";
const BEGIN: &str = "Objectives Begin";

/// (seconds into the countdown, subtitle, seconds on screen).
const COUNTDOWN: &[(u32, &str, u32)] = &[
    (0, "Mission ends in 5 minutes", 10),
    (60, "Mission ends in 4 minutes", 10),
    (120, "Mission ends in 3 minutes", 10),
    (180, "Mission ends in 2 minutes", 10),
    (240, "Mission ends in 1 minute", 10),
    (270, "Mission ends in 30 seconds", 8),
    (290, "Mission ends in 10 seconds", 4),
    (295, "5", 1),
    (296, "4", 1),
    (297, "3", 1),
    (298, "2", 1),
    (299, "1", 1),
];

/// One strike in the base map: a group that launches, attacks the ground and
/// ends by itself.
#[derive(Clone, Debug)]
pub struct Strike {
    pub name: String,
    pub nato: bool,
    pub bombers: bool,
    /// Each of these starts the flight.
    pub launch: Vec<i32>,
    /// MISSION END: home, all shot down, or out of time.
    pub end: i32,
    /// What can start it: its start zones, and whatever opens them again.
    pub zones: Vec<i32>,
    pub aims: Vec<(f64, f64)>,
    pub planes: Vec<i32>,
    /// In the Air Tasking section, where each strike flies once and the last
    /// launch is known. An exclusive plan can fly again.
    pub once: bool,
}

/// Every strike in the base map, in file order. CAPs are left out.
pub fn find_strikes(root: &Il2Entity) -> Vec<Strike> {
    /// Where the object behind an attacked entity is. The command's own place
    /// is only where its icon was drawn. An aircraft is not a ground target.
    fn attacked(root: &Il2Entity, command: &Il2Entity) -> Vec<(f64, f64)> {
        let mut objects = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "MCU_TR_Entity"
                && e.index.is_some_and(|id| command.targets.contains(&id))
            {
                objects.extend(e.property("MisObjID").and_then(|v| v.trim().parse::<i32>().ok()));
            }
        });
        let mut places = Vec::new();
        root.for_each(&mut |e| {
            if e.index.is_some_and(|id| objects.contains(&id)) && e.block_type != "Plane" {
                places.extend(e.pos_xz());
            }
        });
        places
    }
    /// The Activates that open one of `zones`, and the timers that do nothing
    /// but pulse those. Exclusive Activation opens the other plans' zones
    /// when a plan ends.
    fn openers(root: &Il2Entity, zones: &[i32]) -> Vec<i32> {
        let mut opens = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "MCU_Activate"
                && e.targets.iter().chain(&e.objects).any(|id| zones.contains(id))
            {
                opens.extend(e.index);
            }
        });
        let mut timers = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "MCU_Timer"
                && !e.targets.is_empty()
                && e.targets.iter().all(|id| opens.contains(id))
            {
                timers.extend(e.index);
            }
        });
        opens.extend(timers);
        opens
    }
    fn strike(root: &Il2Entity, group: &Il2Entity, once: bool) -> Option<Strike> {
        let launch = crate::airtask::bring_up_ids(group);
        let end = crate::airtask::end_timer_id(group)?;
        if launch.is_empty() || crate::template::is_cap_group(group) {
            return None;
        }
        let mut planes = Vec::new();
        let mut aims = Vec::new();
        let mut bombers = false;
        group.for_each(&mut |e| match e.block_type.as_str() {
            "Plane" => {
                planes.extend(e.index);
                let script = e.property("Script").unwrap_or("").to_ascii_lowercase();
                bombers |= script.contains("b29");
            }
            "MCU_CMD_AttackTarget" => aims.extend(attacked(root, e)),
            "MCU_CMD_AttackArea" => {
                let on = |key: &str| e.property(key).map(str::trim) == Some("1");
                if on("AttackGround") || on("AttackGTargets") {
                    aims.extend(e.pos_xz());
                }
            }
            _ => {}
        });
        (!planes.is_empty() && !aims.is_empty()).then(|| Strike {
            name: group.name().unwrap_or("strike").to_string(),
            nato: crate::airtask::plan_is_nato(group),
            bombers,
            launch,
            end,
            zones: crate::airtask::zone_in_ids(group),
            aims,
            planes,
            once,
        })
    }
    /// The innermost groups that are a whole strike.
    fn walk(root: &Il2Entity, group: &Il2Entity, once: bool, out: &mut Vec<Strike>) {
        let before = out.len();
        for child in group.children.iter().filter(|c| c.block_type == "Group") {
            walk(root, child, once, out);
        }
        if out.len() == before {
            out.extend(strike(root, group, once));
        }
    }
    let mut out = Vec::new();
    for section in root.children.iter().filter(|c| c.block_type == "Group") {
        let once = section.name() == Some(crate::airtask::PACKAGE_GROUP);
        walk(root, section, once, &mut out);
    }
    for strike in &mut out {
        let openers = openers(root, &strike.zones);
        strike.zones.extend(openers);
    }
    out
}

/// One goal of one side, with its own counter.
#[derive(Clone, Debug)]
pub struct Goal {
    pub side: ObjectiveSide,
    /// Fires once enough is destroyed.
    pub counter: i32,
    /// The counter pulses this timer; [`build`] writes it.
    pub delay: i32,
    /// Strikes that hold up the ending, as indexes into the strike list.
    pub tied: Vec<usize>,
    /// The goal counts the aircraft of those strikes. With none of them left
    /// in the air there is nobody else to wait for, so no 10 minute warning.
    pub losses: bool,
}

/// What the ending needs to know about the mission around it.
pub struct Plan<'a> {
    pub strikes: &'a [Strike],
    pub goals: &'a [Goal],
    /// Strikes tied to a side's targets, when its failure decides the mission.
    pub raids: Vec<(ObjectiveSide, Vec<usize>)>,
    /// Seconds into the mission after which no Air Tasking strike launches.
    pub last_launch: Option<f64>,
    /// Deactivates that stop every further launch.
    pub stop: Vec<i32>,
    pub x: f64,
    pub z: f64,
}

struct Build<'a> {
    out: Vec<Il2Entity>,
    /// Switched off by Mission Begin.
    off: Vec<i32>,
    next: &'a mut i32,
    lc: &'a mut i32,
    locale: &'a mut LocaleTable,
    x: f64,
    z: f64,
    col: usize,
    row: usize,
}

impl Build<'_> {
    fn id(&mut self) -> i32 {
        let id = *self.next;
        *self.next += 1;
        id
    }

    fn line(&mut self) {
        self.row += 1;
        self.col = 0;
    }

    fn add(&mut self, block: &str, name: &str, id: i32, targets: &[i32]) -> &mut Il2Entity {
        let x = self.x + 40.0 * self.col as f64;
        let z = self.z + 40.0 * self.row as f64;
        self.col += 1;
        let mut entity = crate::objectives::mcu(block, name, id, x, z);
        entity.set_targets(targets.to_vec());
        self.out.push(entity);
        self.out.last_mut().expect("just pushed")
    }

    fn timer(&mut self, name: &str, id: i32, seconds: f64, targets: &[i32]) -> i32 {
        let time = if seconds.fract() == 0.0 {
            format!("{seconds:.0}")
        } else {
            format!("{seconds:.1}")
        };
        let entity = self.add("MCU_Timer", name, id, targets);
        entity.set_property("Time", time);
        entity.set_property("Random", "100");
        id
    }

    /// Passes the pulse that reaches `count`, and nothing after it.
    fn counter(&mut self, name: &str, id: i32, count: usize, targets: &[i32]) -> i32 {
        let entity = self.add("MCU_Counter", name, id, targets);
        entity.set_property("Counter", count.max(1).to_string());
        entity.set_property("Dropcount", "0");
        id
    }

    /// Activate or deactivate. Names what it switches in both lists, like
    /// `airtask::affect`. Nothing to switch, nothing written.
    fn switch(&mut self, on: bool, name: &str, ids: &[i32]) -> Option<i32> {
        if ids.is_empty() {
            return None;
        }
        let id = self.id();
        let block = if on { "MCU_Activate" } else { "MCU_Deactivate" };
        self.add(block, name, id, ids).set_objects(ids.to_vec());
        Some(id)
    }

    fn message(&mut self, name: &str, text: &str, shown: u32) -> i32 {
        let id = self.id();
        let lc = *self.lc;
        *self.lc += 1;
        self.locale.insert(lc, text.to_string());
        let (x, z) = (
            self.x + 40.0 * self.col as f64,
            self.z + 40.0 * self.row as f64,
        );
        self.col += 1;
        let mut entity = crate::objectives::countdown_subtitle(id, x, z, lc, shown);
        entity.set_name(name);
        self.out.push(entity);
        id
    }

    /// `label` check → one Clear per strike → `then`. Returns the check, off
    /// at mission start when `armed` is false, and the Clear timers.
    fn chain(&mut self, label: &str, strikes: &[usize], then: i32) -> (i32, Vec<(usize, i32)>) {
        let check = self.id();
        let clear: Vec<(usize, i32)> = strikes.iter().map(|k| (*k, self.id())).collect();
        let first = clear.first().map_or(then, |(_, id)| *id);
        self.timer(&format!("{label} Check"), check, 0.0, &[first]);
        for (i, (k, id)) in clear.iter().enumerate() {
            let to = clear.get(i + 1).map_or(then, |(_, id)| *id);
            self.timer(&format!("{label} Clear {}", k + 1), *id, 0.0, &[to]);
        }
        (check, clear)
    }
}

/// Write the ending. Returns its blocks, for the Objectives group.
///
/// `met` is each side's id for the counter that records a met goal, and
/// `results` the (success, failure) Mission Objective ids per side.
pub fn build(
    plan: &Plan,
    subtitles: [Option<i32>; 2],
    results: [(i32, i32); 2],
    next: &mut i32,
    lc: &mut i32,
    locale: &mut LocaleTable,
) -> Vec<Il2Entity> {
    let sides = [ObjectiveSide::Nato, ObjectiveSide::Dprk];
    let slot = |side: ObjectiveSide| usize::from(side == ObjectiveSide::Dprk);
    let mut b = Build {
        out: Vec::new(),
        off: Vec::new(),
        next,
        lc,
        locale,
        x: plan.x,
        z: plan.z + 200.0,
        col: 0,
        row: 0,
    };

    let once = b.id();
    // Per side: met and not met, read once at the end.
    let mut finale = Vec::new();
    let mut met = [0; 2];
    for side in sides {
        let i = slot(side);
        let label = side.label();
        let (success, failure) = results[i];
        let yes = b.id();
        let no = b.id();
        b.timer(&format!("{label} Won"), yes, 0.0, &[success]);
        b.timer(&format!("{label} Did Not"), no, 0.0, &[failure]);
        b.off.push(yes);
        finale.extend([yes, no]);
        let on = b.switch(true, &format!("{label} Won On"), &[yes]);
        let off = b.switch(false, &format!("{label} Did Not Off"), &[no]);
        let mut to: Vec<i32> = subtitles[i].into_iter().collect();
        to.extend(on);
        to.extend(off);
        let id = b.id();
        met[i] = b.counter(&goal_met_name(side), id, 1, &to);
        b.line();
    }

    // Players met the goal and no tied strike is in the air.
    let warning = b.id();
    let warned = b.message("Subtitle: Mission End Warning", "Mission ends in 10 minutes", 15);
    let hold = b.id();
    b.timer("Mission End Warning Time", hold, f64::from(WARNING_S), &[once]);
    b.counter("Mission End Warning", warning, 1, &[warned, hold]);
    let backup = b.id();
    b.timer("Mission End Backup", backup, f64::from(BACKUP_S), &[once]);
    b.line();

    // The first goal, or the first failed raid, sets the clock. These are the
    // entries; whichever fires switches the others off.
    let entries: Vec<i32> = plan.goals.iter().map(|_| b.id()).collect();
    let fails: Vec<i32> = plan.raids.iter().map(|_| b.id()).collect();
    let others = |own: i32| -> Vec<i32> {
        entries
            .iter()
            .chain(&fails)
            .copied()
            .filter(|id| *id != own)
            .collect()
    };
    let zones: Vec<i32> = plan
        .strikes
        .iter()
        .flat_map(|strike| strike.zones.iter().copied())
        .collect();
    let mut stop = plan.stop.clone();
    stop.extend(b.switch(false, "No More Strikes", &zones));
    b.line();

    // What each strike switches and checks, filled in below.
    let mut clears: Vec<Vec<i32>> = vec![Vec::new(); plan.strikes.len()];
    let mut checks: Vec<Vec<i32>> = vec![Vec::new(); plan.strikes.len()];

    for (g, goal) in plan.goals.iter().enumerate() {
        let label = format!("Goal {}", g + 1);
        let entry = entries[g];
        let delay = goal.delay;
        b.timer("delay timer", delay, 5.0, &[met[slot(goal.side)], entry]);
        let mut to = Vec::new();
        to.extend(b.switch(false, &format!("{label} Is First"), &others(entry)));
        to.extend(&stop);
        if goal.tied.is_empty() {
            to.push(warning);
        } else {
            // Nothing in the air: on the first look that means players did it,
            // later that the strike has left.
            let now = b.id();
            let later = b.id();
            let wait = b.id();
            let look = b.id();
            let free = b.id();
            let (check, clear) = b.chain(&label, &goal.tied, free);
            b.off.push(check);
            for (k, id) in clear {
                clears[k].push(id);
                checks[k].push(check);
            }
            let quiet = b.switch(false, &format!("{label} No Wait"), &[wait]);
            let mut freed: Vec<i32> = quiet.into_iter().collect();
            freed.extend([now, later]);
            b.timer(&format!("{label} Air Clear"), free, 0.0, &freed);
            let first = if goal.losses { once } else { warning };
            b.timer(&format!("{label} None Up"), now, 0.0, &[first]);
            b.timer(&format!("{label} Strike Left"), later, 0.0, &[once]);
            b.off.push(later);
            let bombers = goal.tied.iter().any(|k| plan.strikes[*k].bombers);
            let who = if bombers { "bombers have" } else { "strike has" };
            let told = b.message(
                &format!("Subtitle: {label} Wait"),
                &format!("The mission ends after the {who} left"),
                20,
            );
            let mut waiting = vec![told];
            waiting.extend(b.switch(false, &format!("{label} None Up Off"), &[now]));
            waiting.extend(b.switch(true, &format!("{label} Strike Left On"), &[later]));
            b.timer(&format!("{label} Wait"), wait, 3.0, &waiting);
            b.timer(&format!("{label} Look"), look, 1.0, &[check]);
            to.extend(b.switch(true, &format!("{label} Check On"), &[check]));
            to.extend([look, wait, backup]);
        }
        b.timer(&format!("{label} Entry"), entry, 0.2, &to);
        b.line();
    }

    // A raid fails when nothing more will launch, at least one strike flew,
    // and none is in the air.
    let mut over: Vec<Vec<i32>> = vec![Vec::new(); plan.strikes.len()];
    let mut begin = Vec::new();
    for (r, (side, tied)) in plan.raids.iter().enumerate() {
        let label = format!("{} Raid", side.label());
        let fail = fails[r];
        let mut to = Vec::new();
        to.extend(b.switch(false, &format!("{label} Failed First"), &others(fail)));
        to.extend(&stop);
        to.push(b.message(
            &format!("Subtitle: {label} Failed"),
            &format!("The {} raid has failed", side.label()),
            20,
        ));
        to.push(met[slot(side.other())]);
        to.push(once);
        b.timer(&format!("{label} Failed"), fail, 0.2, &to);
        b.switch(false, &format!("{label} {REACHED}"), &[fail]);
        let (check, clear) = b.chain(&label, tied, fail);
        for (k, id) in clear {
            clears[k].push(id);
        }
        let flown = b.id();
        b.timer(&format!("{label} Flown"), flown, 0.0, &[check]);
        let done = b.id();
        b.timer(&format!("{label} No More"), done, 0.0, &[flown]);
        b.off.extend([flown, done]);
        for k in tied {
            checks[*k].push(done);
        }
        let flew = b.switch(true, &format!("{label} Flown On"), &[flown]);
        let no_more = b.switch(true, &format!("{label} No More On"), &[done]);
        let all = b.id();
        let to: Vec<i32> = no_more.into_iter().collect();
        b.counter(&format!("{label} All Over"), all, tied.len(), &to);
        for k in tied {
            over[*k].extend(flew);
            over[*k].push(all);
        }
        if let Some(last) = plan.last_launch {
            let ask = b.id();
            b.timer(&format!("{label} Ask"), ask, 1.0, &[done]);
            let mut to = to.clone();
            to.push(ask);
            let timer = b.id();
            let at = (last + LAST_LAUNCH_MARGIN_S).round();
            b.timer(&format!("{label} Last Launch"), timer, at, &to);
            begin.push(timer);
        }
        b.line();
    }

    for k in 0..plan.strikes.len() {
        if clears[k].is_empty() {
            continue;
        }
        let n = k + 1;
        b.switch(false, &format!("{LAUNCHED} {n}"), &clears[k]);
        let mut to = Vec::new();
        to.extend(b.switch(true, &format!("Strike {n} Clear"), &clears[k]));
        if !over[k].is_empty() {
            let id = b.id();
            let list = over[k].clone();
            to.push(b.counter(&format!("Strike {n} Over"), id, 1, &list));
        }
        let check = b.id();
        let list = checks[k].clone();
        to.push(b.timer(&format!("Strike {n} Check"), check, 2.0, &list));
        let id = b.id();
        b.timer(&format!("{FINISHED} {n}"), id, 0.0, &to);
        b.line();
    }

    let off = std::mem::take(&mut b.off);
    let mut first: Vec<i32> = b
        .switch(false, "Objectives Off At Start", &off)
        .into_iter()
        .collect();
    first.extend(begin);
    let id = b.id();
    b.add("MCU_TR_MissionBegin", BEGIN, id, &first)
        .set_property("Enabled", "1");
    b.line();

    // The countdown, in its own group. Every timer counts from one pulse, so
    // the times do not drift.
    let mark = b.out.len();
    let mut starts = Vec::new();
    for (at, text, shown) in COUNTDOWN {
        let said = b.message("Subtitle: Mission End Countdown", text, *shown);
        let id = b.id();
        starts.push(b.timer(&format!("End warning {at} s"), id, f64::from(*at), &[said]));
    }
    b.line();
    let id = b.id();
    starts.push(b.timer("Mission Result", id, f64::from(COUNTDOWN_S), &finale));
    let end = b.id();
    b.add("MCU_TR_MissionEnd", "Translator Mission End", end, &[]);
    if let Some(entity) = b.out.last_mut() {
        entity.set_property("Enabled", "1");
        entity.set_property("Restart", "0");
    }
    let id = b.id();
    starts.push(b.timer(
        "Mission End",
        id,
        f64::from(COUNTDOWN_S + AFTER_RESULT_S),
        &[end],
    ));
    b.counter(END_ONCE, once, 1, &starts);
    let children = b.out.split_off(mark);
    let mut group = crate::objectives::named_group(END_GROUP, b.next);
    group.children = children;
    b.out.push(group);
    b.out
}

/// The counter that records a met goal. Loading finds a goal's side by it.
pub fn goal_met_name(side: ObjectiveSide) -> String {
    format!("{} Goal Met", side.label())
}

/// Link each strike to its `Strike Launched` and `Strike Finished` blocks.
pub fn hook_strikes(root: &mut Il2Entity, strikes: &[Strike], blocks: &[Il2Entity]) {
    let find = |name: &str, n: usize| {
        let wanted = format!("{name} {n}");
        blocks
            .iter()
            .find(|e| e.name() == Some(wanted.as_str()))
            .and_then(|e| e.index)
    };
    let mut add: Vec<(i32, i32)> = Vec::new();
    for (k, strike) in strikes.iter().enumerate() {
        if let Some(id) = find(LAUNCHED, k + 1) {
            add.extend(strike.launch.iter().map(|from| (*from, id)));
        }
        if let Some(id) = find(FINISHED, k + 1) {
            add.push((strike.end, id));
        }
    }
    root.for_each_mut(&mut |e| {
        let Some(own) = e.index else { return };
        for (_, to) in add.iter().filter(|(from, _)| *from == own) {
            e.append_target(*to);
        }
    });
}

/// A goal that is met switches off the failure of its side's raid at once. The
/// goal itself counts 5 s later, and a strike that ended in between used to
/// give the defender the win as well.
pub fn hook_goals(goals: &[Goal], blocks: &mut [Il2Entity]) {
    for goal in goals {
        let wanted = format!("{} Raid {REACHED}", goal.side.label());
        let Some(id) = blocks
            .iter()
            .find(|e| e.name() == Some(wanted.as_str()))
            .and_then(|e| e.index)
        else {
            continue;
        };
        if let Some(counter) = blocks.iter_mut().find(|e| e.index == Some(goal.counter)) {
            counter.append_target(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::airtask::logic_sim::{Off, Sim};
    use crate::objectives::{
        ObjectiveCluster, ObjectiveFlight, ObjectivePlan, apply_objectives, drop_foreign_links,
        drop_objective_links, recall_objectives,
    };

    const WAYS: [(Off, bool); 4] = [
        (Off::Pause, false),
        (Off::Pause, true),
        (Off::Cancel, false),
        (Off::Cancel, true),
    ];

    fn group(name: &str, id: i32, children: Vec<Il2Entity>) -> Il2Entity {
        let mut group = Il2Entity::new("Group");
        group.index = Some(id);
        group.set_name(name);
        group.children = children;
        group
    }

    fn timer(name: &str, id: i32, seconds: u32, targets: &[i32]) -> Il2Entity {
        let mut e = crate::objectives::mcu("MCU_Timer", name, id, 0.0, 0.0);
        e.set_property("Time", seconds.to_string());
        e.set_property("Random", "100");
        e.set_targets(targets.to_vec());
        e
    }

    /// Raid `n` uses Indexes n00 to n99 and attacks `x`.
    fn raid(n: i32, country: &str, planes: i32, x: f64) -> Il2Entity {
        let base = n * 100;
        let mut children = vec![
            timer("MISSION BEGIN", base + 1, 0, &[]),
            timer("MISSION END", base + 2, 0, &[]),
        ];
        let mut aim = crate::objectives::mcu("MCU_CMD_AttackArea", "Attack", base + 3, x, 5_000.0);
        aim.set_property("AttackGround", "1");
        children.push(aim);
        children.push(crate::objectives::mcu("MCU_CheckZone", "Zone IN", base + 4, x, 0.0));
        for p in 0..planes {
            let mut plane = Il2Entity::new("Plane");
            plane.index = Some(base + 10 + p);
            plane.set_property("Index", (base + 10 + p).to_string());
            plane.set_property("Country", country);
            plane.set_property("Script", "LuaScripts\\WorldObjects\\Planes\\b29.txt");
            children.push(plane);
        }
        group(&format!("Raid {n}"), base, children)
    }

    /// Two NATO raids on four bridges at x = 1000, marks at 60 s and 600 s.
    /// NATO must drop half the bridges, DPRK must shoot down `kills` bombers.
    fn mission(kills: u32, defender_wins: bool) -> (Il2Entity, Vec<String>, LocaleTable) {
        let bridges = (0..4)
            .map(|i| {
                let mut e = Il2Entity::new("Bridge");
                e.index = Some(10 + i);
                e.set_property("Index", (10 + i).to_string());
                e.set_property("Country", "0");
                e.set_property("XPos", format!("{}", 1_000 + 10 * i));
                e.set_property("ZPos", "5000");
                e
            })
            .collect();
        let mut begin =
            crate::objectives::mcu("MCU_TR_MissionBegin", "Air Tasking Mission Begin", 50, 0.0, 0.0);
        begin.set_targets(vec![51, 52, 53]);
        let mut stop = crate::objectives::mcu("MCU_Deactivate", "Stop Advances", 54, 0.0, 0.0);
        stop.set_targets(vec![52, 53]);
        let logic = group(
            "Air Tasking Logic",
            49,
            vec![
                begin,
                timer("PACKAGE WINDOW", 51, 10_800, &[]),
                timer("Mark 1", 52, 60, &[101]),
                timer("Mark 2", 53, 600, &[201]),
                stop,
            ],
        );
        // A NATO raid somewhere else is nobody's goal.
        let mut root = group(
            "Korea Base Map",
            1,
            vec![
                group("Reference groups", 2, vec![group("Bridges", 3, bridges)]),
                group(
                    "Air Tasking",
                    48,
                    vec![
                        raid(1, "601", 4, 1_000.0),
                        raid(2, "601", 4, 1_020.0),
                        raid(3, "601", 4, 60_000.0),
                        logic,
                    ],
                ),
            ],
        );
        let plan = ObjectivePlan {
            groups: Vec::new(),
            clusters: vec![ObjectiveCluster {
                x: 1_000.0,
                z: 5_000.0,
                score_for: ObjectiveSide::Nato,
                positions: Vec::new(),
            }],
            nato_pct: 50,
            dprk_pct: 33,
            nato_unit_pct: 33,
            dprk_unit_pct: 33,
            nato_aircraft: 0,
            dprk_aircraft: 0,
            nato_mission: 0,
            dprk_mission: kills,
            flights: ["Raid 1", "Raid 2"]
                .map(|name| ObjectiveFlight {
                    name: name.into(),
                    eastern: false,
                })
                .to_vec(),
            defender_wins,
        };
        let mut locale = LocaleTable::default();
        let notes = apply_objectives(&mut root, &mut locale, &plan, 1);
        (root, notes, locale)
    }

    const RAID_1: (i32, i32) = (101, 102);
    const RAID_2: (i32, i32) = (201, 202);
    const RAID_3: (i32, i32) = (301, 302);

    struct Run {
        sim: Sim,
        bridges: i32,
        bombers: i32,
    }

    impl Run {
        fn new(root: &Il2Entity, way: (Off, bool)) -> Self {
            let mut sim = Sim::new(root, way.0, way.1);
            let (bridges, bombers) = (sim.id("50% required"), {
                let mut id = 0;
                root.for_each(&mut |e| {
                    if e.name().is_some_and(|n| n.starts_with("Mission Aircraft")) {
                        id = e.index.unwrap();
                    }
                });
                id
            });
            for name in ["Objectives Begin", "Air Tasking Mission Begin"] {
                let id = sim.id(name);
                sim.pulse(id);
            }
            Run {
                sim,
                bridges,
                bombers,
            }
        }

        fn at(&mut self, seconds: f64, id: i32) -> &mut Self {
            self.sim.run(seconds);
            self.sim.pulse(id);
            self
        }

        fn hit(&mut self, seconds: f64, id: i32, times: u32) -> &mut Self {
            for _ in 0..times {
                self.at(seconds, id);
            }
            self
        }

        /// When the block fired, all of them.
        fn when(&self, name: &str) -> Vec<f64> {
            let id = self.sim.id(name);
            self.sim
                .log
                .iter()
                .filter(|(_, i)| *i == id)
                .map(|(t, _)| *t)
                .collect()
        }

        /// Seconds at which the result fired, and who won or did not.
        fn result(&mut self) -> (f64, Vec<&'static str>) {
            self.sim.run(20_000.0);
            let end = self.when("Translator Mission End");
            let result = self.when("Mission Result");
            assert_eq!((end.len(), result.len()), (1, 1), "the mission ends once");
            assert!((end[0] - result[0] - 5.0).abs() < 0.01, "result first");
            let who = ["NATO Won", "NATO Did Not", "DPRK Won", "DPRK Did Not"]
                .into_iter()
                .filter(|name| !self.when(name).is_empty())
                .collect();
            (result[0], who)
        }
    }

    fn near(got: f64, want: f64) -> bool {
        (got - want).abs() <= 10.0
    }

    /// 1: some bombers are still up when DPRK reaches its number.
    #[test]
    fn losses_wait_for_the_other_bombers_then_five_minutes() {
        let (root, ..) = mission(2, true);
        for way in WAYS {
            let mut run = Run::new(&root, way);
            let kills = run.bombers;
            run.hit(900.0, kills, 2).at(1_000.0, RAID_1.1);
            run.sim.run(2_000.0);
            assert_eq!(run.when("Subtitle: Goal 2 Wait").len(), 1, "{way:?}");
            assert!(run.when("Mission Result").is_empty(), "raid 2 is still up");
            run.at(2_000.0, RAID_2.1);
            let (at, who) = run.result();
            assert!(near(at, 2_300.0), "{way:?} {at}");
            assert_eq!(who, ["NATO Did Not", "DPRK Won"], "{way:?}");
            assert!(run.when("Subtitle: Mission End Warning").is_empty());
        }
    }

    /// 2: the last bomber was the one that counted.
    #[test]
    fn losses_with_nobody_left_count_down_at_once() {
        let (root, ..) = mission(4, true);
        for way in WAYS {
            let mut run = Run::new(&root, way);
            let kills = run.bombers;
            run.hit(400.0, kills, 4).at(401.0, RAID_1.1);
            let (at, who) = run.result();
            assert!(near(at, 705.0), "{way:?} {at}");
            assert_eq!(who, ["NATO Did Not", "DPRK Won"]);
            assert!(run.when("Subtitle: Goal 2 Wait").is_empty(), "{way:?}");
            assert_eq!(run.sim.fired("Mark 2"), 0, "nothing more launches");
        }
    }

    /// 3, 4 and 6: the target falls while its own strike is up, whoever did it.
    #[test]
    fn a_target_waits_for_the_strike_on_it() {
        let (root, ..) = mission(8, true);
        for way in WAYS {
            let mut run = Run::new(&root, way);
            let bridges = run.bridges;
            run.hit(500.0, bridges, 2);
            run.sim.run(1_500.0);
            assert_eq!(run.when("Subtitle: Goal 1 Wait").len(), 1, "{way:?}");
            assert_eq!(run.sim.fired("Mark 2"), 0, "raid 2 stays home");
            run.at(1_500.0, RAID_1.1);
            let (at, who) = run.result();
            assert!(near(at, 1_800.0), "{way:?} {at}");
            assert_eq!(who, ["NATO Won", "DPRK Did Not"]);
        }
    }

    /// 5 and 7: no tied strike in the air. One somewhere else does not count.
    #[test]
    fn a_target_without_a_strike_gives_ten_minutes() {
        let (root, ..) = mission(8, true);
        for way in WAYS {
            let mut run = Run::new(&root, way);
            let bridges = run.bridges;
            run.at(10.0, RAID_3.0).hit(30.0, bridges, 2);
            let (at, who) = run.result();
            assert!(near(at, 635.0), "{way:?} {at}");
            assert_eq!(who, ["NATO Won", "DPRK Did Not"]);
            assert_eq!(run.when("Subtitle: Mission End Warning").len(), 1);
            assert!(run.when("Subtitle: Goal 1 Wait").is_empty(), "{way:?}");
            assert_eq!(run.sim.fired("Mark 1"), 0);
        }
    }

    /// 8: the second goal changes the result, not the clock.
    #[test]
    fn both_goals_met_end_on_the_first_clock() {
        let (root, ..) = mission(2, true);
        for way in WAYS {
            let mut run = Run::new(&root, way);
            let (bridges, kills) = (run.bridges, run.bombers);
            run.hit(300.0, kills, 2)
                .hit(500.0, bridges, 2)
                .at(1_000.0, RAID_1.1);
            let (at, who) = run.result();
            assert!(near(at, 1_300.0), "{way:?} {at}");
            assert_eq!(who, ["NATO Won", "DPRK Won"], "{way:?}");
            // And when the second comes during the countdown.
            let mut run = Run::new(&root, way);
            run.at(10.0, RAID_3.0)
                .hit(30.0, bridges, 2)
                .hit(500.0, kills, 2);
            let (at, who) = run.result();
            assert!(near(at, 635.0), "{way:?} {at}");
            assert_eq!(who, ["NATO Won", "DPRK Won"], "{way:?}");
            // In the same tick.
            let mut run = Run::new(&root, way);
            run.hit(300.0, kills, 2)
                .hit(300.0, bridges, 2)
                .at(1_000.0, RAID_1.1);
            let (at, who) = run.result();
            assert!(near(at, 1_300.0), "{way:?} {at}");
            assert_eq!(who, ["NATO Won", "DPRK Won"], "{way:?}");
        }
    }

    /// 9: both raids go home and the bridges stand.
    #[test]
    fn the_defender_wins_when_every_raid_fails() {
        let (root, notes, _) = mission(8, true);
        assert!(notes.iter().any(|n| n.starts_with("DPRK wins if all 2 strikes")), "{notes:?}");
        for way in WAYS {
            let mut run = Run::new(&root, way);
            run.at(500.0, RAID_1.1);
            run.sim.run(1_900.0);
            assert!(run.when("NATO Raid Failed").is_empty(), "raid 2 is up");
            run.at(2_000.0, RAID_2.1);
            let (at, who) = run.result();
            assert!(near(at, 2_300.0), "{way:?} {at}");
            assert_eq!(who, ["NATO Did Not", "DPRK Won"]);
        }
        // Off: the mission runs on.
        let (root, notes, _) = mission(8, false);
        assert!(!notes.iter().any(|n| n.contains("wins if all")));
        let mut run = Run::new(&root, WAYS[0]);
        run.at(500.0, RAID_1.1).at(2_000.0, RAID_2.1);
        run.sim.run(20_000.0);
        assert!(run.when("Mission Result").is_empty());
    }

    /// A mark that comes while another strike is out is missed, so the second
    /// raid may never fly. The raid is over once the last mark has passed.
    #[test]
    fn a_raid_that_never_launched_does_not_hold_up_the_failure() {
        let (mut root, ..) = mission(8, true);
        root.for_each_mut(&mut |e| {
            if e.name() == Some("Mark 2") {
                e.set_targets(Vec::new());
            }
        });
        for way in WAYS {
            // Home before the last mark: wait for it.
            let mut run = Run::new(&root, way);
            run.at(500.0, RAID_1.1);
            let (at, who) = run.result();
            assert!(near(at, 600.0 + 60.0 + 300.0), "{way:?} {at}");
            assert_eq!(who, ["NATO Did Not", "DPRK Won"]);
            // Home after it: at once.
            let mut run = Run::new(&root, way);
            run.at(1_200.0, RAID_1.1);
            let (at, _) = run.result();
            assert!(near(at, 1_500.0), "{way:?} {at}");
        }
    }

    /// 10: a strike that never ends.
    #[test]
    fn a_stuck_bomber_cannot_hold_the_mission() {
        let (root, ..) = mission(2, true);
        for way in WAYS {
            let mut run = Run::new(&root, way);
            let kills = run.bombers;
            run.hit(300.0, kills, 2);
            let (at, _) = run.result();
            assert!(near(at, 305.0 + f64::from(BACKUP_S) + 300.0), "{way:?} {at}");
        }
    }

    /// 11: no goal met and the raids still flying: nothing ends the mission.
    #[test]
    fn nothing_decided_leaves_the_mission_running() {
        let (root, ..) = mission(8, true);
        for way in WAYS {
            let mut run = Run::new(&root, way);
            let kills = run.bombers;
            run.hit(400.0, kills, 3).at(500.0, RAID_1.1);
            run.sim.run(20_000.0);
            assert!(run.when("Mission Result").is_empty(), "{way:?}");
        }
    }

    #[test]
    fn the_hooks_survive_the_clean_up_and_go_on_load() {
        let (mut root, notes, locale) = mission(2, false);
        assert_eq!(drop_foreign_links(&mut root), 0, "all of it is meant");
        assert!(notes.iter().any(|n| n.contains("waits for Raid 1, Raid 2 to leave")), "{notes:?}");
        let texts: Vec<String> = (1..60).filter_map(|i| locale.get(i).map(str::to_string)).collect();
        assert!(texts.iter().any(|t| t == "The mission ends after the bombers have left"));
        let saved = recall_objectives(&root).unwrap();
        assert!(!saved.defender_wins);
        assert_eq!((saved.nato_pct, saved.dprk_mission), (50, 2));
        assert_eq!(saved.counter_ids.len(), 2);
        assert!(drop_objective_links(&mut root) > 0);
        let mut inside = Vec::new();
        root.find_by_name("Objectives").unwrap().for_each(&mut |e| inside.extend(e.index));
        for section in root.children.iter().filter(|c| c.name() != Some("Objectives")) {
            section.for_each(&mut |e| {
                assert!(e.targets.iter().all(|id| !inside.contains(id)), "{:?}", e.name());
            });
        }
    }

    /// Enough falls just before the last strike is over: the raid did not fail.
    #[test]
    fn a_raid_that_reached_its_goal_does_not_fail_too() {
        let (root, ..) = mission(8, true);
        for way in WAYS {
            for (hit, over) in [(1_990.0, 2_000.0), (1_998.0, 2_000.0), (2_000.0, 2_001.0)] {
                let mut run = Run::new(&root, way);
                let bridges = run.bridges;
                run.at(500.0, RAID_1.1).hit(hit, bridges, 2).at(over, RAID_2.1);
                let (_, who) = run.result();
                assert_eq!(who, ["NATO Won", "DPRK Did Not"], "{way:?} {hit}");
                assert!(run.when("NATO Raid Failed").is_empty());
            }
            // Between the last strike and the verdict, 2.2 s later.
            let mut run = Run::new(&root, way);
            let bridges = run.bridges;
            run.at(500.0, RAID_1.1).at(2_000.0, RAID_2.1).hit(2_001.0, bridges, 2);
            let (_, who) = run.result();
            assert_eq!(who, ["NATO Won", "DPRK Did Not"], "{way:?}");
            // During the countdown both are recorded, on the raid's clock.
            let mut run = Run::new(&root, way);
            run.at(500.0, RAID_1.1).at(2_000.0, RAID_2.1).hit(2_060.0, bridges, 2);
            let (at, who) = run.result();
            assert!(near(at, 2_302.0), "{way:?} {at}");
            assert_eq!(who, ["NATO Won", "DPRK Won"], "{way:?}");
        }
    }

    /// An exclusive plan that ends opens the others. Not once an ending runs.
    #[test]
    fn exclusive_strikes_stay_closed_during_an_ending() {
        use crate::bombers::{BomberInput, inspect_plan, link_bomber_plans_with};
        let def = crate::airtask::builtin_library()
            .iter()
            .find(|d| d.nato && d.boxes == 1)
            .unwrap();
        let plans: Vec<BomberInput> = (0..2)
            .map(|k| {
                let at = (1_000.0 + 200.0 * f64::from(k), 5_000.0);
                let root = crate::airtask::build_sortie(def, at).unwrap();
                let info = inspect_plan(&root).unwrap();
                BomberInput {
                    label: format!("Plan {k}"),
                    source_key: String::new(),
                    root,
                    trigger_zone_ids: info.suggested_triggers,
                    completion_timer_id: info.suggested_completion.unwrap(),
                }
            })
            .collect();
        let pack = link_bomber_plans_with(&plans, true).unwrap();
        let next = pack.max_index() + 1;
        let bridges = (0..4)
            .map(|i| {
                let mut e = Il2Entity::new("Bridge");
                e.index = Some(next + i);
                e.set_property("Index", (next + i).to_string());
                e.set_property("Country", "0");
                e.set_property("XPos", format!("{}", 1_000 + 10 * i));
                e.set_property("ZPos", "5000");
                e
            })
            .collect();
        let refs = group("Reference groups", next + 11, vec![group("Bridges", next + 12, bridges)]);
        let mut root = group("Korea Base Map", next + 10, vec![refs, pack]);
        let plan = ObjectivePlan {
            groups: Vec::new(),
            clusters: vec![ObjectiveCluster {
                x: 1_000.0,
                z: 5_000.0,
                score_for: ObjectiveSide::Nato,
                positions: Vec::new(),
            }],
            nato_pct: 50,
            dprk_pct: 33,
            nato_unit_pct: 33,
            dprk_unit_pct: 33,
            nato_aircraft: 0,
            dprk_aircraft: 0,
            nato_mission: 0,
            dprk_mission: 0,
            flights: Vec::new(),
            defender_wins: true,
        };
        apply_objectives(&mut root, &mut LocaleTable::default(), &plan, 1);
        root.for_each_mut(&mut |e| {
            if e.block_type == "MCU_Waypoint" || e.block_type == "MCU_Proximity" {
                e.set_targets(Vec::new());
            }
        });
        let strikes = find_strikes(&root);
        let (a, b) = (&strikes[0], &strikes[1]);
        for way in WAYS {
            let fly = |goal: bool| {
                let mut sim = Sim::new(&root, way.0, way.1);
                sim.pulse(sim.id("Objectives Begin"));
                sim.run(60.0);
                sim.pulse(a.zones[0]);
                sim.run(400.0);
                for _ in 0..if goal { 2 } else { 0 } {
                    sim.pulse(sim.id("50% required"));
                }
                sim.run(420.0);
                sim.pulse(a.end);
                sim.run(421.0);
                sim
            };
            assert!(fly(false).is_on(b.zones[0]), "normally B may fly next");
            let mut sim = fly(true);
            assert!(!sim.is_on(b.zones[0]), "{way:?}");
            sim.pulse(b.zones[0]);
            sim.run(5_000.0);
            assert!(!sim.log.iter().any(|(_, id)| b.launch.contains(id)), "{way:?}");
            let result = sim.id("Mission Result");
            let at = sim.log.iter().find(|(_, id)| *id == result).unwrap().0;
            assert!(near(at, 720.0), "{way:?} {at}");
        }
    }

    /// The icon of an Attack order says nothing about where its target is.
    #[test]
    fn an_attack_order_aims_at_its_target() {
        let mut order = crate::objectives::mcu("MCU_CMD_AttackTarget", "Attack", 20, 1_000.0, 5_000.0);
        order.set_targets(vec![31]);
        let mut entity = crate::objectives::mcu("MCU_TR_Entity", "", 31, 0.0, 0.0);
        entity.set_property("MisObjID", "30");
        let placed = |kind: &str| {
            let mut e = Il2Entity::new(kind);
            e.index = Some(30);
            e.set_property("Index", "30");
            e.set_property("Country", "501");
            e.set_property("XPos", "40000");
            e.set_property("ZPos", "7000");
            e
        };
        let mut flight = raid(5, "601", 1, 0.0);
        flight.children.retain(|e| e.block_type != "MCU_CMD_AttackArea");
        flight.children.push(order);
        for (kind, aims) in [("Vehicle", vec![(40_000.0, 7_000.0)]), ("Plane", Vec::new())] {
            let units = group("Units", 90, vec![placed(kind), entity.clone()]);
            let root = group("Korea Base Map", 1, vec![flight.clone(), units]);
            let found: Vec<_> = find_strikes(&root).into_iter().flat_map(|s| s.aims).collect();
            assert_eq!(found, aims, "{kind}");
        }
    }
}
