//! Random flight colours and numbers for a finished base map.
//!
//! Every generator names its first flight Red 11–14 (then Blue 21–24, …),
//! so every sortie in every mission used to fly as Red 11. `shuffle_flight_marks`
//! runs once over the finished base map and gives each AI flight its own
//! colour and flight digit, different from every other flight in the file (a
//! file with more than 54 flights has to repeat some).
//! Name, `TCode` (the number painted on the aircraft) and `TCodeColor` change
//! together; the seat digit and `NumberInFormation` stay, so a four-ship is
//! still x1–x4 and a 16-ship B-29 box still runs x1 to (x+1)6.
//!
//! A flight is a lead plane and the planes whose entity targets the lead's
//! entity. Only flights whose every plane carries a generated name
//! ("Red 12", "Yellow 33" …) are touched, so hand-named aircraft, player
//! (CoopStart) aircraft and airfield plane lists stay as they are.
//!
//! `repair_repeated_slots` runs first, always: a flight in which two planes
//! share a `NumberInFormation` (sorties saved before 2026-12-14 could have a
//! second "Red 19" in a B-29 box) is numbered in list order again.
//!
//! ## Used by
//! * `ui/map.rs` `build_base_map`: `repair_repeated_slots` on every build,
//!   `shuffle_flight_marks` when Settings › Map › Random flight names and
//!   tail numbers is on.

use std::collections::{HashMap, HashSet};

use crate::aircraft::{encode_tcode, encode_tcode_color};
use crate::ast::Il2Entity;

/// Colours a flight may draw. Same set as the generators use.
pub const COLORS: [&str; 6] = ["Red", "Blue", "Yellow", "Green", "White", "Black"];

/// Small deterministic generator (SplitMix64): the same seed gives the same
/// names, so a test or a re-run with a fixed seed writes the same file.
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// "Red 12" → ("Red", 12) when the colour is one of [`COLORS`].
fn generated_mark(name: &str) -> Option<(&'static str, u32)> {
    let (color, number) = name.trim().split_once(' ')?;
    let color = COLORS.iter().copied().find(|c| *c == color)?;
    let number = number.trim().parse().ok()?;
    Some((color, number))
}

/// True for a name a generator or [`shuffle_flight_marks`] writes ("Red 12").
pub fn is_generated_name(name: &str) -> bool {
    generated_mark(name).is_some()
}

struct PlaneInfo {
    index: i32,
    slot: u32,
    generated: bool,
}

/// A flight: its lead plane's Index and every member in file order.
type Flight = (i32, Vec<i32>);
/// A colour and a number, as in "Red 12".
type Mark = (&'static str, u32);

/// Planes by Index, and each flight's planes in file order (lead first).
fn collect_flights(root: &Il2Entity) -> (HashMap<i32, PlaneInfo>, Vec<Flight>) {
    // Planes and the entities that carry them.
    let mut planes: HashMap<i32, PlaneInfo> = HashMap::new();
    let mut plane_order: Vec<i32> = Vec::new();
    let mut entity_plane: HashMap<i32, i32> = HashMap::new();
    let mut entity_targets: Vec<(i32, Vec<i32>)> = Vec::new();
    root.for_each(&mut |e| {
        let Some(index) = e.index else { return };
        if e.block_type == "Plane" {
            let coop = e.property("CoopStart").is_some_and(|v| v.trim() != "0");
            planes.insert(
                index,
                PlaneInfo {
                    index,
                    slot: e
                        .property("NumberInFormation")
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0),
                    generated: !coop && e.name().and_then(generated_mark).is_some(),
                },
            );
            plane_order.push(index);
        } else if e.block_type == "MCU_TR_Entity"
            && let Some(plane) = e
                .property("MisObjID")
                .and_then(|v| v.trim().parse::<i32>().ok())
        {
            entity_plane.insert(index, plane);
            entity_targets.push((plane, e.targets.clone()));
        }
    });

    // Each plane's lead: the plane behind the first plane entity its own
    // entity targets, or itself.
    let mut lead_of: HashMap<i32, i32> = HashMap::new();
    for (plane, targets) in &entity_targets {
        if !planes.contains_key(plane) {
            continue;
        }
        let lead = targets
            .iter()
            .filter_map(|t| entity_plane.get(t))
            .find(|p| planes.contains_key(p) && *p != plane)
            .copied()
            .unwrap_or(*plane);
        lead_of.insert(*plane, lead);
    }
    let mut flights: Vec<Flight> = Vec::new();
    let mut flight_at: HashMap<i32, usize> = HashMap::new();
    for plane in &plane_order {
        let lead = lead_of.get(plane).copied().unwrap_or(*plane);
        let at = *flight_at.entry(lead).or_insert_with(|| {
            flights.push((lead, Vec::new()));
            flights.len() - 1
        });
        flights[at].1.push(*plane);
    }

    (planes, flights)
}

/// Number again, in file order, any flight in which two planes share a
/// `NumberInFormation`. Generated names follow (the lead's colour, its flight
/// digit, seat digit = new slot + 1). Returns how many flights changed.
pub fn repair_repeated_slots(root: &mut Il2Entity) -> usize {
    let (planes, flights) = collect_flights(root);
    let mut names: HashMap<i32, String> = HashMap::new();
    root.for_each(&mut |e| {
        if e.block_type == "Plane"
            && let Some(index) = e.index
        {
            names.insert(index, e.name().unwrap_or("").to_string());
        }
    });
    let mut fixes: HashMap<i32, (u32, Option<Mark>)> = HashMap::new();
    let mut count = 0usize;
    for (lead, members) in &flights {
        let mut seen = HashSet::new();
        if members.iter().all(|p| seen.insert(planes[p].slot)) {
            continue;
        }
        let lead_mark = names.get(lead).and_then(|n| generated_mark(n));
        let lead_slot = planes[lead].slot;
        for (k, plane) in members.iter().enumerate() {
            let slot = k as u32;
            let mark = match (lead_mark, names.get(plane).and_then(|n| generated_mark(n))) {
                (Some((color, number)), Some(_)) => {
                    let tens = number.saturating_sub(lead_slot + 1) / 10;
                    Some((color, tens * 10 + slot + 1))
                }
                _ => None,
            };
            fixes.insert(*plane, (slot, mark));
        }
        count += 1;
    }
    root.for_each_mut(&mut |e| {
        if e.block_type != "Plane" {
            return;
        }
        let Some(&(slot, mark)) = e.index.and_then(|i| fixes.get(&i)) else {
            return;
        };
        e.set_property("NumberInFormation", slot.to_string());
        if let Some((color, number)) = mark {
            e.set_name(&format!("{color} {number}"));
            e.set_property("TCode", format!("\"{}\"", encode_tcode(number)));
            e.set_property(
                "TCodeColor",
                format!("\"{}\"", encode_tcode_color(color, number)),
            );
        }
    });
    count
}

/// Give every generated AI flight in `root` a random colour and flight digit.
/// Returns how many flights were renamed.
///
/// Six colours and nine digits make 54 flights. A full mission has more, so
/// the biggest flights choose first, and once every mark is in use a flight
/// takes the one the fewest aircraft already have.
pub fn shuffle_flight_marks(root: &mut Il2Entity, seed: u64) -> usize {
    let (planes, flights) = collect_flights(root);

    let mut rng = Mix(seed);
    let mut renamed: HashMap<i32, Mark> = HashMap::new();
    let mut eligible: Vec<Vec<i32>> = flights
        .into_iter()
        .map(|(_, members)| members)
        .filter(|members| members.iter().all(|p| planes[p].generated))
        .collect();
    eligible.sort_by_key(|members| std::cmp::Reverse(members.len()));
    let eligible_set: HashSet<i32> = eligible.iter().flatten().copied().collect();
    // How many aircraft have each mark. Those we leave alone count too.
    let mut used: HashMap<Mark, usize> = HashMap::new();
    let mut used_digit: HashMap<Mark, usize> = HashMap::new();
    root.for_each(&mut |e| {
        if e.block_type == "Plane"
            && e.index.is_some_and(|i| !eligible_set.contains(&i))
            && let Some(mark) = e.name().and_then(generated_mark)
        {
            *used.entry(mark).or_default() += 1;
        }
    });

    for members in &eligible {
        let slots: Vec<u32> = members.iter().map(|p| planes[p].slot).collect();
        let number = |digit: u32, slot: u32| digit * 10 + slot + 1;
        // (aircraft that share a number, flights that share the digit).
        let mut best: Option<(usize, usize)> = None;
        let mut free: Vec<Mark> = Vec::new();
        for color in COLORS {
            for digit in 1..=9 {
                let shared = slots
                    .iter()
                    .filter_map(|s| used.get(&(color, number(digit, *s))))
                    .sum();
                let cost = (shared, used_digit.get(&(color, digit)).copied().unwrap_or(0));
                if best.is_none_or(|low| cost < low) {
                    best = Some(cost);
                    free.clear();
                }
                if best == Some(cost) {
                    free.push((color, digit));
                }
            }
        }
        let (color, digit) = free[rng.below(free.len())];
        *used_digit.entry((color, digit)).or_default() += 1;
        for (plane, slot) in members.iter().zip(slots) {
            let mark = (color, number(digit, slot));
            *used.entry(mark).or_default() += 1;
            renamed.insert(planes[plane].index, mark);
        }
    }

    root.for_each_mut(&mut |e| {
        if e.block_type != "Plane" {
            return;
        }
        let Some((color, number)) = e.index.and_then(|i| renamed.get(&i)).copied() else {
            return;
        };
        e.set_name(&format!("{color} {number}"));
        e.set_property("TCode", format!("\"{}\"", encode_tcode(number)));
        e.set_property(
            "TCodeColor",
            format!("\"{}\"", encode_tcode_color(color, number)),
        );
    });
    eligible.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(index: i32, name: &str, slot: u32, entity: i32) -> Il2Entity {
        let mut p = Il2Entity::new("Plane");
        p.index = Some(index);
        p.set_property("Name", format!("\"{name}\""));
        p.set_property("Index", index.to_string());
        p.set_property("LinkTrId", entity.to_string());
        p.set_property("NumberInFormation", slot.to_string());
        p.set_property("CoopStart", "0");
        p.set_property("TCode", "\"x\"");
        p.set_property("TCodeColor", "\"x\"");
        p
    }

    fn entity(index: i32, plane: i32, lead_entity: Option<i32>) -> Il2Entity {
        let mut e = Il2Entity::new("MCU_TR_Entity");
        e.index = Some(index);
        e.set_property("Index", index.to_string());
        e.set_property("MisObjID", plane.to_string());
        e.set_targets(lead_entity.into_iter().collect());
        e
    }

    /// `flights` four-ships, each named Red 11–14 like a fresh generator.
    fn four_ships(flights: i32) -> Il2Entity {
        let mut root = Il2Entity::new("Group");
        root.index = Some(1);
        let mut next = 10;
        for _ in 0..flights {
            let lead_entity = next + 1;
            for seat in 0..4u32 {
                let p = next;
                let e = next + 1;
                next += 2;
                root.children
                    .push(plane(p, &format!("Red {}", 11 + seat), seat, e));
                root.children.push(entity(
                    e,
                    p,
                    if seat == 0 { None } else { Some(lead_entity) },
                ));
            }
        }
        root
    }

    fn names(root: &Il2Entity) -> Vec<String> {
        let mut out = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "Plane" {
                out.push(e.name().unwrap().to_string());
            }
        });
        out
    }

    #[test]
    fn every_flight_gets_its_own_colour_and_number() {
        let mut root = four_ships(6);
        assert_eq!(shuffle_flight_marks(&mut root, 42), 6);
        let all = names(&root);
        let unique: HashSet<&String> = all.iter().collect();
        assert_eq!(unique.len(), 24, "{all:?}");
        for flight in all.chunks(4) {
            let marks: Vec<(&str, u32)> =
                flight.iter().map(|n| generated_mark(n).unwrap()).collect();
            assert!(marks.iter().all(|(c, _)| *c == marks[0].0), "{flight:?}");
            let tens = marks[0].1 / 10;
            let want: Vec<u32> = (1..=4).map(|s| tens * 10 + s).collect();
            assert_eq!(marks.iter().map(|m| m.1).collect::<Vec<_>>(), want);
        }
        // The tail code follows the name.
        root.for_each(&mut |e| {
            if e.block_type == "Plane" {
                let (color, number) = generated_mark(e.name().unwrap()).unwrap();
                let code = format!("\"{}\"", encode_tcode(number));
                let paint = format!("\"{}\"", encode_tcode_color(color, number));
                assert_eq!(e.property("TCode"), Some(code.as_str()));
                assert_eq!(e.property("TCodeColor"), Some(paint.as_str()));
            }
        });
    }

    #[test]
    fn the_same_seed_writes_the_same_names_and_another_differs() {
        let mut a = four_ships(3);
        let mut b = four_ships(3);
        let mut c = four_ships(3);
        shuffle_flight_marks(&mut a, 7);
        shuffle_flight_marks(&mut b, 7);
        shuffle_flight_marks(&mut c, 8);
        assert_eq!(names(&a), names(&b));
        assert_ne!(names(&a), names(&c));
    }

    #[test]
    fn hand_named_and_player_aircraft_keep_their_marks() {
        let mut root = four_ships(1);
        let mut player = plane(200, "Red 11", 0, 201);
        player.set_property("CoopStart", "1");
        root.children.push(player);
        root.children.push(entity(201, 200, None));
        root.children.push(plane(300, "Honcho", 0, 301));
        root.children.push(entity(301, 300, None));
        assert_eq!(shuffle_flight_marks(&mut root, 3), 1);
        let all = names(&root);
        assert_eq!(&all[4..], ["Red 11", "Honcho"]);
        // The renamed flight does not take the player's Red 11.
        assert!(!all[..4].contains(&"Red 11".to_string()));
    }

    #[test]
    fn a_repeated_slot_is_numbered_in_list_order() {
        // The pre-fix B-29 box: the 16th plane is a second Red 19 in slot 8.
        let mut root = Il2Entity::new("Group");
        for seat in 0..16u32 {
            let p = 10 + 2 * seat as i32;
            let (slot, name) = if seat == 15 {
                (8, "Red 19".to_string())
            } else {
                (seat, format!("Red {}", 11 + seat))
            };
            root.children.push(plane(p, &name, slot, p + 1));
            root.children
                .push(entity(p + 1, p, if seat == 0 { None } else { Some(11) }));
        }
        assert_eq!(repair_repeated_slots(&mut root), 1);
        let want: Vec<String> = (11..=26).map(|n| format!("Red {n}")).collect();
        assert_eq!(names(&root), want);
        let mut slots = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == "Plane" {
                slots.push(e.property("NumberInFormation").unwrap().to_string());
            }
        });
        assert_eq!(slots, (0..16).map(|n| n.to_string()).collect::<Vec<_>>());
        // Nothing to do the second time.
        assert_eq!(repair_repeated_slots(&mut root), 0);
    }

    #[test]
    fn a_sixteen_ship_box_keeps_sixteen_numbers_in_one_colour() {
        let mut root = Il2Entity::new("Group");
        for seat in 0..16u32 {
            let p = 10 + 2 * seat as i32;
            root.children
                .push(plane(p, &format!("Red {}", 11 + seat), seat, p + 1));
            root.children
                .push(entity(p + 1, p, if seat == 0 { None } else { Some(11) }));
        }
        assert_eq!(shuffle_flight_marks(&mut root, 99), 1);
        let marks: Vec<(&str, u32)> = names(&root)
            .iter()
            .map(|n| generated_mark(n).unwrap())
            .collect();
        let first = marks[0].1;
        assert!(marks.iter().all(|m| m.0 == marks[0].0));
        assert_eq!(
            marks.iter().map(|m| m.1).collect::<Vec<_>>(),
            (first..first + 16).collect::<Vec<_>>()
        );
    }

    #[test]
    fn more_flights_than_marks_still_get_names() {
        let mut root = four_ships(80);
        assert_eq!(shuffle_flight_marks(&mut root, 5), 80);
        let mut count: HashMap<String, usize> = HashMap::new();
        for name in names(&root) {
            *count.entry(name).or_default() += 1;
        }
        assert_eq!(count.len(), 54 * 4, "every mark is used");
        assert!(count.values().all(|n| *n <= 2), "and shared evenly");
    }
}
