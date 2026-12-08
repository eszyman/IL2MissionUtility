//! chokepoint.rs — traffic jams in front of a road bridge
//!
//! Erik's `RecceCP` group (DPRK Forces - Choke Point) is a column of
//! vehicles backed up on a road, bomb craters on and beside the road ahead
//! of it, and AAA and infantry off to the sides: units bunched up where a
//! road narrows, a good target for an air strike. This module places any
//! ground group that way at a road bridge from `highways.ini`.
//!
//! * A **site** is one approach to one road bridge: the stretch of the same
//!   road polyline that leads onto the bridge. Each bridge has two.
//! * **Layout** (`lay_out`): every road vehicle of the copy queues on that
//!   road, nose toward the bridge, the head [`HEAD_GAP_M`] short of it and
//!   12–24 m apart (a second lane when the road runs out). Guns, infantry
//!   and supply blocks stand 25–80 m to either side. Craters go on and next
//!   to the road between the head of the queue and the bridge, in a
//!   `Choke Point` subgroup so a reload knows the group is a choke point.
//!   Logic MCUs move with the group.
//! * **Convoys** (`stop_before_chokes`): a road convoy whose path to a
//!   waypoint runs into a choke point stops 60 m short of it; later
//!   waypoints stop there too.
//!
//! ## Public API
//! * `CHOKE_GROUP`, `ChokeSite` (`center`, `heading`, `zone`)
//! * `all_sites`, `pick_sites`, `nearest_site`
//! * `lay_out`, `is_choke_point`, `road_unit_count`
//! * `stop_before_chokes`
//!
//! ## Used by
//! * ui/map.rs — Forces › Ground units › Choke point (placement, export,
//!   convoy waypoints), base map load.

use std::sync::OnceLock;

use crate::ast::Il2Entity;
use crate::mapclip::WorldAabb;
use crate::mapnet::{self, PolyLine};
use crate::placement::mix_index;

pub const CHOKE_GROUP: &str = "Choke Point";
/// Head of the queue this far short of the bridge.
pub const HEAD_GAP_M: f64 = 170.0;
/// Craters between this far short of the bridge…
const CRATER_NEAR_M: f64 = 15.0;
/// …and this far.
const CRATER_FAR_M: f64 = 150.0;
/// Room a site needs on its road behind the head of the queue.
const SITE_ROOM_M: f64 = 450.0;
/// Column length used to place a site before its group is known.
const NOMINAL_COLUMN_M: f64 = 300.0;
/// Bridges shorter than this are culverts, not choke points.
const MIN_BRIDGE_M: f64 = 30.0;
/// Two choke points (or a choke point and another unit) at least this far apart.
pub const SITE_SPACING_M: f64 = 2_500.0;
/// A convoy stops this far short of a choke point.
const CONVOY_STOP_M: f64 = 60.0;
/// A convoy path closer than this to the queue runs into it.
const CONVOY_HIT_M: f64 = 30.0;
/// Upper bound of the queue spacing, for the convoy zone.
const MAX_GAP_M: f64 = 24.0;

/// One approach to one road bridge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChokeSite {
    pub line: usize,
    /// Bridge span along the line.
    pub bridge_start: f64,
    pub bridge_end: f64,
    /// +1: the queue sits below `bridge_start` and drives toward higher
    /// distances. −1: it sits above `bridge_end` and drives down.
    pub toward: i8,
    pub bridge: (f64, f64),
}

impl ChokeSite {
    fn line(&self) -> &'static PolyLine {
        &mapnet::roads().lines[self.line]
    }

    /// Line distance of the bridge end the queue faces.
    fn near_end(&self) -> f64 {
        if self.toward > 0 { self.bridge_start } else { self.bridge_end }
    }

    fn far_end(&self) -> f64 {
        if self.toward > 0 { self.bridge_end } else { self.bridge_start }
    }

    /// Line distance `back` metres short of the bridge.
    fn dist_back(&self, back: f64) -> f64 {
        self.near_end() - f64::from(self.toward) * back
    }

    /// Room on this road behind the bridge end.
    fn room(&self) -> f64 {
        if self.toward > 0 {
            self.bridge_start
        } else {
            self.line().len() - self.bridge_end
        }
    }

    /// Point `back` metres short of the bridge, and the heading toward it.
    fn pose(&self, back: f64) -> Option<(f64, f64, f64)> {
        let (x, z, h) = self.line().at(self.dist_back(back.min(self.room())))?;
        let heading = if self.toward > 0 { h } else { (h + 180.0).rem_euclid(360.0) };
        Some((x, z, heading))
    }

    /// Middle of a queue `column_m` long.
    pub fn center(&self, column_m: f64) -> (f64, f64) {
        self.pose(HEAD_GAP_M + column_m * 0.5)
            .map_or(self.bridge, |(x, z, _)| (x, z))
    }

    /// Map anchor for a site before its group is laid out. `nearest_site`
    /// finds the site again from this point.
    pub fn anchor(&self) -> (f64, f64) {
        self.center(NOMINAL_COLUMN_M)
    }

    /// Heading of the queue (toward the bridge).
    pub fn heading(&self) -> f64 {
        self.pose(HEAD_GAP_M).map_or(0.0, |p| p.2)
    }

    /// Road points a convoy must not run into: the queue of `road_units`
    /// vehicles, the craters and the bridge.
    pub fn zone(&self, road_units: usize) -> Vec<(f64, f64)> {
        let back = (HEAD_GAP_M + road_units as f64 * MAX_GAP_M + 30.0).min(self.room());
        let line = self.line();
        let pts = line.slice(self.dist_back(back), self.far_end());
        densify(&pts, 15.0)
    }
}

fn densify(pts: &[(f64, f64)], step: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for w in pts.windows(2) {
        let len = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        let n = (len / step).ceil().max(1.0) as usize;
        for k in 0..n {
            let t = k as f64 / n as f64;
            out.push((w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t));
        }
    }
    if let Some(&last) = pts.last() {
        out.push(last);
    }
    out
}

/// Every usable bridge approach on the Korea road network.
pub fn all_sites() -> &'static [ChokeSite] {
    static S: OnceLock<Vec<ChokeSite>> = OnceLock::new();
    S.get_or_init(|| {
        let roads = mapnet::roads();
        let mut out = Vec::new();
        for b in mapnet::road_bridges() {
            if b.end - b.start < MIN_BRIDGE_M {
                continue;
            }
            let line = &roads.lines[b.line];
            for toward in [1i8, -1] {
                let site = ChokeSite {
                    line: b.line,
                    bridge_start: b.start,
                    bridge_end: b.end,
                    toward,
                    bridge: b.mid,
                };
                if site.room() < HEAD_GAP_M + SITE_ROOM_M {
                    continue;
                }
                // The queue and its craters must not sit on another bridge.
                let a = site.dist_back(HEAD_GAP_M + SITE_ROOM_M);
                let z = site.near_end();
                let (lo, hi) = if a < z { (a, z) } else { (z, a) };
                let other = line
                    .bridges
                    .iter()
                    .any(|&(s, e)| (s, e) != (b.start, b.end) && s < hi && e > lo);
                if other {
                    continue;
                }
                out.push(site);
            }
        }
        out
    })
}

/// The site whose queue centre is nearest to `(x, z)`.
pub fn nearest_site(x: f64, z: f64) -> Option<ChokeSite> {
    all_sites()
        .iter()
        .min_by(|a, b| {
            let da = dist2(a.center(NOMINAL_COLUMN_M), (x, z));
            let db = dist2(b.center(NOMINAL_COLUMN_M), (x, z));
            da.total_cmp(&db)
        })
        .copied()
}

fn dist2(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)
}

/// Up to `n` sites inside `aabb` on ground `allowed` accepts, at least
/// [`SITE_SPACING_M`] from `occupied` and from each other. Sites about
/// 10 km behind `front` come first (supply roads, not the front line).
pub fn pick_sites(
    n: usize,
    aabb: WorldAabb,
    allowed: &dyn Fn(f64, f64) -> bool,
    front: &[(f64, f64)],
    occupied: &[(f64, f64)],
    seed: u64,
) -> Vec<ChokeSite> {
    let mut scored: Vec<(f64, ChokeSite)> = all_sites()
        .iter()
        .enumerate()
        .filter_map(|(i, site)| {
            let c = site.center(NOMINAL_COLUMN_M);
            if !aabb.contains(c.0, c.1) || !aabb.contains(site.bridge.0, site.bridge.1) {
                return None;
            }
            if !allowed(c.0, c.1) || !allowed(site.bridge.0, site.bridge.1) {
                return None;
            }
            let behind = if front.len() >= 2 {
                (dist_to_polyline(c, front) - 10_000.0).abs()
            } else {
                0.0
            };
            let jitter = (mix_index(seed, i as u64) % 1_000) as f64 * 4.0;
            Some((behind + jitter, *site))
        })
        .collect();
    scored.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut used: Vec<(f64, f64)> = occupied.to_vec();
    let mut out = Vec::new();
    for (_, site) in scored {
        if out.len() >= n {
            break;
        }
        let c = site.center(NOMINAL_COLUMN_M);
        if used.iter().any(|&p| dist2(p, c) < SITE_SPACING_M * SITE_SPACING_M) {
            continue;
        }
        used.push(c);
        out.push(site);
    }
    out
}

fn dist_to_polyline(p: (f64, f64), line: &[(f64, f64)]) -> f64 {
    line.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let (dx, dz) = (b.0 - a.0, b.1 - a.1);
            let len2 = dx * dx + dz * dz;
            let t = if len2 < 1e-9 {
                0.0
            } else {
                (((p.0 - a.0) * dx + (p.1 - a.1) * dz) / len2).clamp(0.0, 1.0)
            };
            (a.0 + dx * t - p.0).hypot(a.1 + dz * t - p.1)
        })
        .fold(f64::INFINITY, f64::min)
}

/// True when the copy was laid out as a choke point (has the crater
/// subgroup), or is a hand-built one: "choke" in its name and craters in it.
pub fn is_choke_point(copy: &Il2Entity) -> bool {
    let named = copy
        .name()
        .is_some_and(|n| n.to_ascii_lowercase().contains("choke"));
    let mut hit = false;
    copy.for_each(&mut |e| {
        if (e.block_type == "Group" && e.name() == Some(CHOKE_GROUP)) || (named && is_crater(e)) {
            hit = true;
        }
    });
    hit
}

/// Remove the `Choke Point` crater subgroup (Choke point turned off).
pub fn strip_choke(copy: &mut Il2Entity) {
    copy.children
        .retain(|c| !(c.block_type == "Group" && c.name() == Some(CHOKE_GROUP)));
    for child in &mut copy.children {
        if child.block_type == "Group" {
            strip_choke(child);
        }
    }
}

fn is_crater(e: &Il2Entity) -> bool {
    e.block_type == "Ground"
        && e.property("Model").is_some_and(|m| m.to_ascii_lowercase().contains("crater"))
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// Drives on the road: trucks, tanks, guns on wheels.
    Road,
    /// Stands beside it: fixed guns, infantry.
    Side,
}

struct Unit {
    vehicle: i32,
    link: i32,
    role: Role,
}

fn role_of(e: &Il2Entity) -> Role {
    let hay = format!(
        "{} {}",
        e.property("Script").unwrap_or(""),
        e.property("Model").unwrap_or("")
    )
    .to_ascii_lowercase();
    if hay.contains("fixedobjects") || hay.contains("infantry") || hay.contains("squad") {
        Role::Side
    } else {
        Role::Road
    }
}

fn units(copy: &Il2Entity) -> Vec<Unit> {
    let mut out = Vec::new();
    walk_units(copy, &mut out);
    out
}

fn walk_units(e: &Il2Entity, out: &mut Vec<Unit>) {
    if e.block_type == "Vehicle"
        && let Some(vehicle) = e.index
    {
        let link = e
            .property("LinkTrId")
            .and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or(0);
        out.push(Unit {
            vehicle,
            link,
            role: role_of(e),
        });
    }
    for child in &e.children {
        if child.block_type == "Group" && child.name().is_some_and(crate::recon::is_overlay_group_name) {
            continue;
        }
        walk_units(child, out);
    }
}

/// Road vehicles in the copy: the length of its queue.
pub fn road_unit_count(copy: &Il2Entity) -> usize {
    units(copy).iter().filter(|u| u.role == Role::Road).count()
}

fn set_xz_yaw(e: &mut Il2Entity, x: f64, z: f64, yaw: Option<f64>) {
    e.set_property("XPos", format!("{x:.3}"));
    e.set_property("ZPos", format!("{z:.3}"));
    if let Some(yaw) = yaw {
        e.set_property("YOri", format!("{:.2}", yaw.rem_euclid(360.0)));
        // Lying flat on the road; the game pins the unit to the ground.
        e.set_existing_property("XOri", "0");
        e.set_existing_property("ZOri", "0");
    }
}

fn find_mut(e: &mut Il2Entity, id: i32) -> Option<&mut Il2Entity> {
    if e.index == Some(id) && e.block_type != "Group" {
        return Some(e);
    }
    e.children.iter_mut().find_map(|c| find_mut(c, id))
}

/// Lay the copy out as a choke point at `site`. Ids for the craters come
/// from `next_id`. Returns false when the copy has no units.
pub fn lay_out(copy: &mut Il2Entity, site: &ChokeSite, seed: u64, next_id: &mut i32) -> bool {
    let list = units(copy);
    if list.is_empty() {
        return false;
    }
    strip_craters(copy);
    let road_n = list.iter().filter(|u| u.role == Role::Road).count();
    let column = (road_n as f64 * 18.0).max(60.0);
    // Move the whole copy (logic, zones and all) to the queue first.
    if let Some(from) = crate::placement::visual_centroid(copy) {
        let to = site.center(column);
        copy.translate_xz(to.0 - from.0, to.1 - from.1);
    }
    let unit = |k: u64| (mix_index(seed, k) % 10_000) as f64 / 10_000.0;
    if site.pose(HEAD_GAP_M).is_none() {
        return false;
    }
    let room = (site.room() - HEAD_GAP_M).max(60.0);
    let mut ys = Vec::new();
    copy.for_each(&mut |e| {
        if e.block_type == "Vehicle"
            && let Some(y) = e.property("YPos").and_then(|v| v.parse::<f64>().ok())
        {
            ys.push(y);
        }
    });
    let y = if ys.is_empty() { 0.0 } else { ys.iter().sum::<f64>() / ys.len() as f64 };

    // Queue: head first, in file order. When the road behind runs out the
    // queue doubles up in a second lane.
    let mut back = HEAD_GAP_M;
    let mut lane = 0.0;
    let mut k = 0u64;
    let mut side_i = 0usize;
    let side_n = list.iter().filter(|u| u.role == Role::Side).count().max(1);
    let queue_len = (road_n as f64 * 18.0).clamp(60.0, room);
    for u in &list {
        k += 1;
        let (x, z, yaw) = match u.role {
            Role::Road => {
                if back - HEAD_GAP_M > room {
                    back = HEAD_GAP_M;
                    lane += 1.0;
                }
                let Some((px, pz, h)) = site.pose(back) else { continue };
                let across = (unit(k * 7) - 0.5) * 3.0 + if lane > 0.0 { 4.5 * lane } else { 0.0 };
                let (ox, oz) = side_offset(h, across);
                back += 12.0 + 12.0 * unit(k * 7 + 1);
                (px + ox, pz + oz, h + (unit(k * 7 + 2) - 0.5) * 10.0)
            }
            Role::Side => {
                let along = HEAD_GAP_M + queue_len * (side_i as f64 + 0.5) / side_n as f64;
                let Some((px, pz, h)) = site.pose(along) else { continue };
                let sign = if side_i.is_multiple_of(2) { 1.0 } else { -1.0 };
                side_i += 1;
                let across = sign * (45.0 + 35.0 * unit(k * 7 + 3));
                let (ox, oz) = side_offset(h, across);
                (px + ox, pz + oz, h + sign * 90.0 + (unit(k * 7 + 4) - 0.5) * 40.0)
            }
        };
        if let Some(v) = find_mut(copy, u.vehicle) {
            set_xz_yaw(v, x, z, Some(yaw));
        }
        if u.link > 0
            && let Some(ent) = find_mut(copy, u.link)
        {
            set_xz_yaw(ent, x, z, None);
        }
    }

    // Supply blocks (ammo boxes) beside the queue.
    let mut blocks = Vec::new();
    collect_blocks(copy, &mut blocks);
    let block_n = blocks.len().max(1);
    for (i, id) in blocks.into_iter().enumerate() {
        k += 1;
        let along = HEAD_GAP_M + queue_len * (i as f64 + 0.5) / block_n as f64;
        let Some((px, pz, h)) = site.pose(along) else { continue };
        let sign = if i.is_multiple_of(2) { -1.0 } else { 1.0 };
        let (ox, oz) = side_offset(h, sign * (22.0 + 15.0 * unit(k * 7 + 5)));
        if let Some(b) = find_mut(copy, id) {
            set_xz_yaw(b, px + ox, pz + oz, Some(unit(k * 7 + 6) * 360.0));
        }
    }

    // Craters on and beside the road ahead of the queue.
    let mut g = Il2Entity::new("Group");
    g.set_name(CHOKE_GROUP);
    let gid = *next_id;
    *next_id += 1;
    g.index = Some(gid);
    g.set_property("Index", gid.to_string());
    g.set_property("Desc", "\"Craters in front of the bridge\"");
    for c in 0..8u64 {
        let along = CRATER_NEAR_M + (CRATER_FAR_M - CRATER_NEAR_M) * (c as f64 + unit(100 + c)) / 8.0;
        let Some((px, pz, h)) = site.pose(along) else { continue };
        let across = if c % 3 == 2 {
            (if unit(200 + c) < 0.5 { -1.0 } else { 1.0 }) * (10.0 + 20.0 * unit(300 + c))
        } else {
            (unit(200 + c) - 0.5) * 8.0
        };
        let (ox, oz) = side_offset(h, across);
        let small = c == 3 || c == 6;
        let id = *next_id;
        *next_id += 1;
        g.children.push(crater(id, px + ox, y, pz + oz, unit(400 + c) * 360.0, small));
    }
    copy.children.push(g);
    true
}

/// `(dx, dz)` of a point `across` metres to the right of heading `h`.
fn side_offset(h: f64, across: f64) -> (f64, f64) {
    let r = (h + 90.0).to_radians();
    (across * r.cos(), across * r.sin())
}

fn collect_blocks(e: &Il2Entity, out: &mut Vec<i32>) {
    if e.block_type == "Block"
        && e.property("LinkTrId").is_none_or(|v| v.trim() == "0")
        && let Some(id) = e.index
    {
        out.push(id);
    }
    for child in &e.children {
        collect_blocks(child, out);
    }
}

fn strip_craters(copy: &mut Il2Entity) {
    copy.children
        .retain(|c| !(c.block_type == "Group" && c.name() == Some(CHOKE_GROUP)) && !is_crater(c));
    for child in &mut copy.children {
        if child.block_type == "Group" {
            strip_craters(child);
        }
    }
}

fn crater(id: i32, x: f64, y: f64, z: f64, yaw: f64, small: bool) -> Il2Entity {
    let mut e = Il2Entity::new("Ground");
    e.set_name("Ground");
    e.index = Some(id);
    e.set_property("Index", id.to_string());
    e.set_property("XPos", format!("{x:.3}"));
    e.set_property("YPos", format!("{y:.3}"));
    e.set_property("ZPos", format!("{z:.3}"));
    e.set_property("XOri", "0");
    e.set_property("YOri", format!("{yaw:.2}"));
    e.set_property("ZOri", "0");
    let model = if small {
        "graphics\\grounds\\crater_tnt25kg.mgm"
    } else {
        "graphics\\grounds\\crater_tnt250kg.mgm"
    };
    e.set_property("Model", format!("\"{model}\""));
    e.set_property("Desc", "\"\"");
    e.set_property("Baked", "0");
    e
}

/// Stop a road convoy short of every choke point in `zones` that its
/// path runs into. `lead` is where it starts; `waypoints` are in order.
/// Returns true when a waypoint moved.
pub fn stop_before_chokes(
    lead: (f64, f64),
    waypoints: &mut [(f64, f64)],
    zones: &[Vec<(f64, f64)>],
) -> bool {
    let zones: Vec<&Vec<(f64, f64)>> = zones
        .iter()
        .filter(|zone| !zone.iter().any(|&p| dist2(p, lead) < CONVOY_HIT_M * CONVOY_HIT_M))
        .collect();
    if zones.is_empty() || waypoints.is_empty() {
        return false;
    }
    let mut prev = lead;
    for k in 0..waypoints.len() {
        let Some(path) = mapnet::road_path(prev, waypoints[k]) else {
            prev = waypoints[k];
            continue;
        };
        if let Some(stop) = stop_on_path(&path, &zones) {
            for wp in &mut waypoints[k..] {
                *wp = stop;
            }
            return true;
        }
        prev = waypoints[k];
    }
    false
}

/// First point on `path` that comes within reach of a zone, backed off
/// [`CONVOY_STOP_M`] along the path.
fn stop_on_path(path: &[(f64, f64)], zones: &[&Vec<(f64, f64)>]) -> Option<(f64, f64)> {
    let near = |p: (f64, f64)| {
        zones
            .iter()
            .any(|zone| zone.iter().any(|&q| dist2(p, q) < CONVOY_HIT_M * CONVOY_HIT_M))
    };
    let mut arc = 0.0;
    let mut walked: Vec<((f64, f64), f64)> = vec![(path[0], 0.0)];
    for w in path.windows(2) {
        let len = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        let n = (len / 10.0).ceil().max(1.0) as usize;
        for s in 1..=n {
            let t = s as f64 / n as f64;
            let p = (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t);
            let a = arc + len * t;
            if near(p) {
                let want = (a - CONVOY_STOP_M).max(0.0);
                let at = walked
                    .iter()
                    .rev()
                    .find(|(_, d)| *d <= want)
                    .map_or(path[0], |(q, _)| *q);
                return Some(at);
            }
            walked.push((p, a));
        }
        arc += len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_group_file;

    fn cp() -> Il2Entity {
        parse_group_file(include_str!("../TemplateExamples/Recce/RecceCP.Group")).expect("parse")
    }

    #[test]
    fn every_site_is_a_bridge_approach_with_room() {
        let sites = all_sites();
        assert!(sites.len() > 500, "{} sites", sites.len());
        for s in sites.iter().take(200) {
            let (hx, hz, _) = s.pose(HEAD_GAP_M).unwrap();
            let d = (hx - s.bridge.0).hypot(hz - s.bridge.1);
            assert!(d > 50.0, "head is short of the bridge");
            assert!(s.room() >= HEAD_GAP_M + SITE_ROOM_M);
        }
    }

    #[test]
    fn known_highway_bridge_is_found() {
        // The bridge point from mapnet's test.
        let b = mapnet::road_bridges()
            .iter()
            .find(|b| (b.mid.0 - 165_033.0).hypot(b.mid.1 - 293_247.0) < 5.0);
        assert!(b.is_some());
    }

    #[test]
    fn choke_point_group_queues_toward_the_bridge_with_craters() {
        let mut copy = cp();
        assert!(is_choke_point(&copy), "hand-built craters count");
        let c = (153_150.0, 232_900.0);
        let site = nearest_site(c.0, c.1).expect("site");
        let mut next = copy.max_index() + 1;
        assert!(lay_out(&mut copy, &site, 7, &mut next));
        let g = copy.find_by_name(CHOKE_GROUP).expect("crater group");
        assert_eq!(g.children.len(), 8);
        let mut loose = 0;
        copy.for_each(&mut |e| {
            if e.block_type == "Ground" {
                loose += 1;
            }
        });
        assert_eq!(loose, 8, "the hand-placed craters were replaced");
        // Every unit is within 100 m of the road stretch before the bridge,
        // and its entity sits with it.
        let zone = site.zone(road_unit_count(&copy));
        let mut vehicles = Vec::new();
        copy.for_each(&mut |e| {
            if e.block_type == "Vehicle" {
                vehicles.push((e.pos_xz().unwrap(), e.property("LinkTrId").unwrap().to_string()));
            }
        });
        for (p, link) in &vehicles {
            let near = zone.iter().map(|&q| dist2(*p, q).sqrt()).fold(f64::MAX, f64::min);
            assert!(near < 100.0, "unit {near:.0} m from the road");
            let ent = copy.for_each_find(link);
            assert!(dist2(ent, *p) < 0.01);
        }
        // Road vehicles face the bridge.
        let mut faced = 0;
        copy.for_each(&mut |e| {
            if e.block_type == "Vehicle" && role_of(e) == Role::Road {
                let yaw: f64 = e.property("YOri").unwrap().parse().unwrap();
                let to = crate::placement::heading_toward(e.pos_xz().unwrap(), site.bridge);
                assert!(crate::placement::heading_delta(to, yaw).abs() < 60.0);
                faced += 1;
            }
        });
        assert_eq!(faced, 15);
    }

    trait FindLink {
        fn for_each_find(&self, id: &str) -> (f64, f64);
    }

    impl FindLink for Il2Entity {
        fn for_each_find(&self, id: &str) -> (f64, f64) {
            let id: i32 = id.parse().unwrap();
            let mut out = None;
            self.for_each(&mut |e| {
                if e.block_type == "MCU_TR_Entity" && e.index == Some(id) {
                    out = e.pos_xz();
                }
            });
            out.expect("entity")
        }
    }

    #[test]
    fn a_convoy_through_a_choke_point_stops_short_of_it() {
        let site = *all_sites()
            .iter()
            .find(|s| s.room() > 3_000.0)
            .expect("long approach");
        let zone = site.zone(12);
        // Start 2.5 km back on the same road, drive across the bridge.
        let (sx, sz, _) = site.pose(2_500.0).unwrap();
        let line = &mapnet::roads().lines[site.line];
        let beyond = site.far_end() + f64::from(site.toward) * 200.0;
        let (ex, ez, _) = line.at(beyond).unwrap();
        let mut wps = vec![(ex, ez), (ex, ez)];
        assert!(stop_before_chokes((sx, sz), &mut wps, std::slice::from_ref(&zone)));
        let nearest = zone.iter().map(|&q| dist2(wps[1], q).sqrt()).fold(f64::MAX, f64::min);
        assert!(nearest > 25.0 && nearest < 120.0, "stopped {nearest:.0} m short");
        assert_eq!(wps[0], wps[1]);
        // A convoy that never reaches it keeps its waypoints.
        let (fx, fz, _) = site.pose(2_000.0).unwrap();
        let mut keep = vec![(fx, fz)];
        assert!(!stop_before_chokes((sx, sz), &mut keep, &[zone]));
    }

    #[test]
    fn road_path_crosses_a_junction() {
        let roads = mapnet::roads();
        // Two lines that meet at an end point.
        let mut pair = None;
        'outer: for (i, a) in roads.lines.iter().enumerate().take(400) {
            let end = *a.pts.last().unwrap();
            for (j, b) in roads.lines.iter().enumerate() {
                if i != j && a.len() > 500.0 && b.len() > 500.0 && dist2(b.pts[0], end) < 4.0 {
                    pair = Some((i, j));
                    break 'outer;
                }
            }
        }
        let (i, j) = pair.expect("a junction");
        let (a, b) = (&roads.lines[i], &roads.lines[j]);
        let p = a.at(a.len() - 200.0).unwrap();
        let q = b.at(200.0).unwrap();
        let path = mapnet::road_path((p.0, p.1), (q.0, q.1)).expect("connected");
        let len: f64 = path.windows(2).map(|w| dist2(w[0], w[1]).sqrt()).sum();
        assert!((len - 400.0).abs() < 30.0, "path {len:.0} m");
    }
}
