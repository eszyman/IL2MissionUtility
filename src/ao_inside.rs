//! Keeps a mission's logic inside the AO.
//!
//! The game frames its map from what the mission places, so logic far
//! outside the AO pulls the view off the area being fought over (Erik,
//! 2026-12-18: the map did not open centred on the AO). [`pull_logic_inside`]
//! runs at the end of every base map / mission build and moves logic whose
//! position does nothing in game (timers, counters, activate / deactivate /
//! delete, mission begin / end, subtitles, proximity, objectives, force
//! complete, formation …) to the nearest spot inside the AO. Each group's
//! outside logic moves as one block, so its layout in the editor stays
//! readable. Before this the Army Generator's `Recon Randomizer` sat at
//! (40000, 40000), Automatic Fighters' `NodeGates` up to 200 km north, and
//! objective counters on a strike's home.
//!
//! Never moved (Erik: only the logic): units, aircraft, entities,
//! waypoints, check zones, attack areas, spawners, effects, icons (the
//! Warden marks included).
//!
//! ## Used by
//! * ui/map.rs — `build_base_map`

use std::collections::BTreeMap;

use crate::ast::Il2Entity;
use crate::mapclip::WorldAabb;

/// Logic moved in from outside sits at least this far inside the AO edge.
pub const LOGIC_MARGIN_M: f64 = 1_000.0;

/// MCUs whose position does nothing in game.
const POSITION_FREE: &[&str] = &[
    "MCU_Timer",
    "MCU_Counter",
    "MCU_Activate",
    "MCU_Deactivate",
    "MCU_Delete",
    "MCU_TR_MissionBegin",
    "MCU_TR_MissionEnd",
    "MCU_TR_MissionObjective",
    "MCU_TR_Subtitle",
    "MCU_Proximity",
    "MCU_CMD_ForceComplete",
    "MCU_CMD_Formation",
    "MCU_CMD_Behaviour",
    "MCU_DateTime",
    "MCU_ModifierSetVal",
];

/// `ao` shrunk by `margin` on every side, but never by more than a quarter of
/// its width or height, so a small AO keeps some room.
pub fn inset(ao: WorldAabb, margin: f64) -> WorldAabb {
    let mx = margin.min((ao.x_max - ao.x_min).max(0.0) * 0.25);
    let mz = margin.min((ao.z_max - ao.z_min).max(0.0) * 0.25);
    WorldAabb {
        x_min: ao.x_min + mx,
        x_max: ao.x_max - mx,
        z_min: ao.z_min + mz,
        z_max: ao.z_max - mz,
    }
}

/// Move position-free logic outside `ao` to just inside it. Returns how many
/// MCUs moved.
pub fn pull_logic_inside(root: &mut Il2Entity, ao: WorldAabb) -> usize {
    let room = inset(ao, LOGIC_MARGIN_M);
    let mut moved = 0;
    pull_group(root, ao, room, &mut moved);
    moved
}

fn pull_group(group: &mut Il2Entity, ao: WorldAabb, room: WorldAabb, moved: &mut usize) {
    // Outside logic in this group, by the side of the AO it is off, moves
    // together so it keeps its shape.
    let mut blocks: BTreeMap<(i8, i8), Vec<usize>> = BTreeMap::new();
    for (i, child) in group.children.iter().enumerate() {
        if !POSITION_FREE.contains(&child.block_type.as_str()) {
            continue;
        }
        let Some((x, z)) = child.pos_xz() else {
            continue;
        };
        if ao.contains(x, z) {
            continue;
        }
        blocks.entry((side(x, ao.x_min, ao.x_max), side(z, ao.z_min, ao.z_max)))
            .or_default()
            .push(i);
    }
    for members in blocks.values() {
        let pts: Vec<(f64, f64)> = members
            .iter()
            .filter_map(|&i| group.children[i].pos_xz())
            .collect();
        let (x0, x1) = span(pts.iter().map(|p| p.0));
        let (z0, z1) = span(pts.iter().map(|p| p.1));
        let dx = block_shift(x0, x1, room.x_min, room.x_max);
        let dz = block_shift(z0, z1, room.z_min, room.z_max);
        for &i in members {
            let child = &mut group.children[i];
            let Some((x, z)) = child.pos_xz() else {
                continue;
            };
            // A block wider than the room is clamped point by point.
            let (tx, tz) = room.clamp_point((x + dx, z + dz));
            child.translate_xz(tx - x, tz - z);
            *moved += 1;
        }
    }
    for child in &mut group.children {
        if !child.children.is_empty() {
            pull_group(child, ao, room, moved);
        }
    }
}

fn side(v: f64, lo: f64, hi: f64) -> i8 {
    if v < lo {
        -1
    } else if v > hi {
        1
    } else {
        0
    }
}

fn span(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    })
}

/// Shift that brings `[a, b]` inside `[lo, hi]`; 0 when it already is.
fn block_shift(a: f64, b: f64, lo: f64, hi: f64) -> f64 {
    if b - a > hi - lo {
        0.0
    } else if a < lo {
        lo - a
    } else if b > hi {
        hi - b
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ao() -> WorldAabb {
        WorldAabb {
            x_min: 100_000.0,
            x_max: 200_000.0,
            z_min: 100_000.0,
            z_max: 200_000.0,
        }
    }

    fn mcu(kind: &str, name: &str, x: f64, z: f64) -> Il2Entity {
        let mut e = Il2Entity::new(kind);
        e.set_property("Name", format!("\"{name}\""));
        e.set_property("XPos", format!("{x:.3}"));
        e.set_property("YPos", "0.000");
        e.set_property("ZPos", format!("{z:.3}"));
        e
    }

    fn group(name: &str, children: Vec<Il2Entity>) -> Il2Entity {
        let mut g = Il2Entity::new("Group");
        g.set_property("Name", format!("\"{name}\""));
        g.children = children;
        g
    }

    fn at(root: &Il2Entity, name: &str) -> (f64, f64) {
        root.find_by_name(name).and_then(Il2Entity::pos_xz).unwrap()
    }

    #[test]
    fn logic_outside_the_ao_moves_in_as_one_block() {
        let mut root = group(
            "Root",
            vec![group(
                "Recon Randomizer",
                vec![
                    mcu("MCU_Timer", "Randomizer:INPUT", 40_000.0, 40_000.0),
                    mcu("MCU_Deactivate", "Close", 40_000.0, 40_045.0),
                    mcu("MCU_Delete", "Dump", 40_000.0, 40_090.0),
                    mcu("MCU_Timer", "Inside", 150_000.0, 150_000.0),
                ],
            )],
        );
        let moved = pull_logic_inside(&mut root, ao());
        assert_eq!(moved, 3);
        let input = at(&root, "Randomizer:INPUT");
        let dump = at(&root, "Dump");
        assert_eq!(input, (101_000.0, 101_000.0), "nearest corner, 1 km in");
        assert!((dump.1 - input.1 - 90.0).abs() < 1e-6, "keeps its layout");
        assert_eq!(at(&root, "Inside"), (150_000.0, 150_000.0));
    }

    #[test]
    fn a_small_ao_keeps_room_inside() {
        let small = WorldAabb {
            x_min: 0.0,
            x_max: 2_000.0,
            z_min: 0.0,
            z_max: 2_000.0,
        };
        let r = inset(small, 2_000.0);
        assert_eq!((r.x_min, r.x_max), (500.0, 1_500.0));
    }
}
