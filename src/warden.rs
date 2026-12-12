//! Warden reference icons: one Bullseye and one Home Plate per side.
//!
//! Warden reads these from the mission to know each side's bullseye and home
//! plate. They are drawn shapes made of linked `MCU_Icon`s (`IconId` 0), each
//! shown only to its own coalition (DPRK `[1]`, NATO `[2]`). The Bullseye is
//! drawn in a muted [`BULLSEYE_RGB`] for both sides (the side colours were too
//! loud in game); the Home Plate keeps its side's colour:
//!
//! * **Bullseye:** concentric range rings, `LineType` 19 (Position type 6 on
//!   the game map), closed loops of [`RING_SIDES`] corners. NATO rings are at
//!   10, 20, 30 and 40 nautical miles, DPRK rings every 15 km out to 75 km.
//!   Each ring's range ("10 nm", "15 km") is on its top (north) corner. A
//!   small cross (`LineType` 22) marks the centre; its middle point carries
//!   the name "Bullseye".
//! * **Home Plate:** a closed five-corner home plate, point south, `LineType`
//!   22 (Position type 9), [`HOME_PLATE_WIDTH_M`] wide. Its first corner
//!   carries the name "Home Plate". The corners average to the runway point.
//!
//! The game draws an icon's text at that icon, so only the icons named above
//! carry text; every other corner has `LCName = 0`.
//!
//! Layout when the AO is set: both Bullseyes sit at the centre of the AO, and
//! each Home Plate sits at the middle of the longest runway that side holds
//! inside the AO. The user can drag any of the four afterwards; those moves
//! (`WardenPins`) belong to the AO they were made on, so setting a new AO lays
//! all four out again.
//!
//! ## Used by
//! * ui/map.rs — auto layout, drawing and dragging the icons, base map export
//!   (`apply_warden`) and Load base map (`recall_warden`)
//! * frontlines.rs — the "Warden" group is a map layer, not an army

use crate::ast::Il2Entity;
use crate::locale::LocaleTable;
use crate::mapclip::WorldAabb;

/// Bullseye range rings: Position type 6 (circle outline) on the game map.
pub const BULLSEYE_LINE: &str = "19";
/// Home Plate outline and the Bullseye centre cross: Position type 9.
pub const HOME_PLATE_LINE: &str = "22";
/// Corners per range ring.
pub const RING_SIDES: usize = 72;
/// Home Plate outline width (east-west).
pub const HOME_PLATE_WIDTH_M: f64 = 3_000.0;
/// Half the length of each arm of the Bullseye centre cross.
pub const CROSS_HALF_M: f64 = 1_500.0;
const NM_M: f64 = 1_852.0;
/// NATO Bullseye rings: 10, 20, 30 and 40 nautical miles.
pub const NATO_RINGS: [(f64, &str); 4] = [
    (10.0 * NM_M, "10 nm"),
    (20.0 * NM_M, "20 nm"),
    (30.0 * NM_M, "30 nm"),
    (40.0 * NM_M, "40 nm"),
];
/// DPRK Bullseye rings: every 15 km out to 75 km.
pub const DPRK_RINGS: [(f64, &str); 5] = [
    (15_000.0, "15 km"),
    (30_000.0, "30 km"),
    (45_000.0, "45 km"),
    (60_000.0, "60 km"),
    (75_000.0, "75 km"),
];
/// Top-level group in the base map that holds the four icons.
pub const GROUP_NAME: &str = "Warden";
pub const BULLSEYE: &str = "Bullseye";
pub const HOME_PLATE: &str = "Home Plate";

/// Icon colours: the front-line faction colours of `frontlines.rs`.
const DPRK_RGB: (i32, i32, i32) = (155, 0, 0);
const NATO_RGB: (i32, i32, i32) = (0, 120, 150);
/// Bullseye rings, labels and centre cross, both sides: a muted grey-brown.
pub const BULLSEYE_RGB: (i32, i32, i32) = (100, 90, 80);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Bullseye,
    HomePlate,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Bullseye => BULLSEYE,
            Kind::HomePlate => HOME_PLATE,
        }
    }
}

/// One of the four icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Mark {
    pub nato: bool,
    pub kind: Kind,
}

impl Mark {
    pub fn side(self) -> &'static str {
        if self.nato { "NATO" } else { "DPRK" }
    }

    /// Subgroup name in the base map, e.g. "DPRK Bullseye".
    pub fn group_name(self) -> String {
        format!("{} {}", self.side(), self.kind.label())
    }

    /// The coalition that may see the icon: DPRK (500-series) is 1, NATO
    /// (600-series) is 2, as `PlaneCoalitions` on the harvested fields.
    pub fn coalitions(self) -> &'static str {
        if self.nato { "[2]" } else { "[1]" }
    }

    fn slot(self) -> usize {
        MARKS.iter().position(|m| *m == self).unwrap_or(0)
    }

    /// Range rings (radius in metres, label) for a Bullseye; none for a
    /// Home Plate.
    pub fn rings(self) -> &'static [(f64, &'static str)] {
        match (self.kind, self.nato) {
            (Kind::HomePlate, _) => &[],
            (Kind::Bullseye, true) => &NATO_RINGS,
            (Kind::Bullseye, false) => &DPRK_RINGS,
        }
    }
}

/// The four icons, in the order they are written.
pub const MARKS: [Mark; 4] = [
    Mark {
        nato: false,
        kind: Kind::Bullseye,
    },
    Mark {
        nato: false,
        kind: Kind::HomePlate,
    },
    Mark {
        nato: true,
        kind: Kind::Bullseye,
    },
    Mark {
        nato: true,
        kind: Kind::HomePlate,
    },
];

/// A field in the AO that a side can use as Home Plate.
#[derive(Clone, Debug, PartialEq)]
pub struct RunwayField {
    pub name: String,
    pub nato: bool,
    pub runway: Runway,
}

/// A runway between two thresholds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Runway {
    pub a: (f64, f64),
    pub b: (f64, f64),
}

impl Runway {
    pub fn length(&self) -> f64 {
        (self.a.0 - self.b.0).hypot(self.a.1 - self.b.1)
    }

    pub fn midpoint(&self) -> (f64, f64) {
        ((self.a.0 + self.b.0) * 0.5, (self.a.1 + self.b.1) * 0.5)
    }
}

/// Where Home Plate came from.
#[derive(Clone, Debug, PartialEq)]
pub enum HomeSource {
    /// The field with the side's longest runway in the AO (name, length m).
    Field(String, f64),
    /// No field of that side has a runway in the AO: the middle of the side's
    /// own edge of the AO (DPRK north, NATO south).
    AoEdge,
}

/// The four icons as the AO and the fields place them.
#[derive(Clone, Debug, PartialEq)]
pub struct WardenLayout {
    pub ao: WorldAabb,
    /// Positions in `MARKS` order.
    pub at: [(f64, f64); 4],
    /// Home Plate source, DPRK then NATO.
    pub home: [HomeSource; 2],
}

impl WardenLayout {
    #[cfg(test)]
    pub fn get(&self, mark: Mark) -> (f64, f64) {
        self.at[mark.slot()]
    }

    pub fn home_source(&self, nato: bool) -> &HomeSource {
        &self.home[usize::from(nato)]
    }
}

/// Lay the four icons out for `ao`. `fields` are the fields in play inside
/// the AO, each with its longest runway.
pub fn auto_layout(ao: WorldAabb, fields: &[RunwayField]) -> WardenLayout {
    let centre = ((ao.x_min + ao.x_max) * 0.5, (ao.z_min + ao.z_max) * 0.5);
    let mut at = [centre; 4];
    let mut home = [HomeSource::AoEdge, HomeSource::AoEdge];
    for nato in [false, true] {
        let best = fields
            .iter()
            .filter(|f| f.nato == nato)
            // Longest first; equal lengths keep the earlier field.
            .fold(None::<&RunwayField>, |best, f| match best {
                Some(b) if b.runway.length() >= f.runway.length() => Some(b),
                _ => Some(f),
            });
        let slot = Mark {
            nato,
            kind: Kind::HomePlate,
        }
        .slot();
        match best {
            Some(field) => {
                at[slot] = field.runway.midpoint();
                home[usize::from(nato)] =
                    HomeSource::Field(field.name.clone(), field.runway.length());
            }
            None => {
                // X is north: DPRK holds the north edge, NATO the south.
                let x = if nato { ao.x_min } else { ao.x_max };
                at[slot] = (x, centre.1);
            }
        }
    }
    WardenLayout { ao, at, home }
}

/// Icons the user dragged, for the AO they were dragged on. A pin made on
/// another AO is ignored, so setting the AO lays every icon out again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WardenPins {
    pub ao: Option<WorldAabb>,
    pub at: [Option<(f64, f64)>; 4],
}

impl WardenPins {
    /// Pins as they were read from a saved base map with that AO.
    pub fn for_ao(ao: WorldAabb, at: [Option<(f64, f64)>; 4]) -> Self {
        Self { ao: Some(ao), at }
    }

    fn live(&self, ao: WorldAabb) -> bool {
        self.ao == Some(ao)
    }

    pub fn pinned(&self, ao: WorldAabb, mark: Mark) -> Option<(f64, f64)> {
        if self.live(ao) {
            self.at[mark.slot()]
        } else {
            None
        }
    }

    pub fn any_pinned(&self, ao: WorldAabb) -> bool {
        self.live(ao) && self.at.iter().any(Option::is_some)
    }

    /// Put `mark` at (x, z) on `ao`. Pins left from another AO are dropped.
    pub fn pin(&mut self, ao: WorldAabb, mark: Mark, x: f64, z: f64) {
        if !self.live(ao) {
            *self = Self {
                ao: Some(ao),
                at: [None; 4],
            };
        }
        self.at[mark.slot()] = Some((x, z));
    }

    /// Where each icon is now: the pin when there is one, else the layout.
    pub fn resolve(&self, auto: &WardenLayout) -> [(f64, f64); 4] {
        let mut at = auto.at;
        if self.live(auto.ao) {
            for (slot, pin) in self.at.iter().enumerate() {
                if let Some(p) = pin {
                    at[slot] = *p;
                }
            }
        }
        at
    }
}

/// The longest runway in a harvested airfield group: the two thresholds
/// (`Runway = 0`, `RunwayEnd = 0` taxi nodes) joined by runway nodes that lie
/// farthest apart. `None` when the group has no taxi graph with two ends.
pub fn longest_runway(group: &Il2Entity) -> Option<Runway> {
    let mut best: Option<Runway> = None;
    let mut consider = |r: Runway| {
        if best.is_none_or(|b| r.length() > b.length()) {
            best = Some(r);
        }
    };
    let mut graphs = Vec::new();
    collect_graphs(group, &mut graphs);
    for graph in graphs {
        let nodes = graph_nodes(graph);
        for r in graph_runways(&nodes) {
            consider(r);
        }
    }
    best
}

struct Node {
    x: f64,
    z: f64,
    runway: bool,
    end: bool,
    links: Vec<usize>,
}

fn collect_graphs<'a>(e: &'a Il2Entity, out: &mut Vec<&'a Il2Entity>) {
    if e.block_type == "MCU_TR_TaxiGraph" {
        out.push(e);
    }
    for child in &e.children {
        collect_graphs(child, out);
    }
}

fn collect_nodes<'a>(e: &'a Il2Entity, out: &mut Vec<&'a Il2Entity>) {
    for child in &e.children {
        if child.block_type == "Node" {
            out.push(child);
        } else if child.block_type != "MCU_TR_TaxiGraph" {
            collect_nodes(child, out);
        }
    }
}

fn graph_nodes(graph: &Il2Entity) -> Vec<Node> {
    let num = |e: &Il2Entity, key: &str| e.property(key).and_then(|v| v.trim().parse::<f64>().ok());
    // Nodes sit in the graph's `Shape` block; `Links` count them in order.
    let mut blocks = Vec::new();
    collect_nodes(graph, &mut blocks);
    let mut nodes = Vec::new();
    for child in blocks {
        let (Some(x), Some(z)) = (num(child, "X"), num(child, "Z")) else {
            continue;
        };
        let mut runway = false;
        let mut end = false;
        for data in child.children.iter().filter(|d| d.block_type == "Data") {
            runway |= num(data, "Runway") == Some(0.0);
            end |= num(data, "RunwayEnd") == Some(0.0);
        }
        let links = child
            .property("Links")
            .map(|v| {
                v.trim_matches(|c| c == '[' || c == ']')
                    .split(',')
                    .filter_map(|n| n.trim().parse::<usize>().ok())
                    .collect()
            })
            .unwrap_or_default();
        nodes.push(Node {
            x,
            z,
            runway: runway || end,
            end,
            links,
        });
    }
    nodes
}

/// One runway per set of thresholds joined through runway nodes. A graph
/// whose runway nodes are not linked falls back to its two farthest ends.
fn graph_runways(nodes: &[Node]) -> Vec<Runway> {
    let ends: Vec<usize> = (0..nodes.len()).filter(|&i| nodes[i].end).collect();
    if ends.len() < 2 {
        return Vec::new();
    }
    // Links can be written one way only: make them both ways.
    let mut adj = vec![Vec::new(); nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        for &j in &n.links {
            if j < nodes.len() && nodes[i].runway && nodes[j].runway {
                adj[i].push(j);
                adj[j].push(i);
            }
        }
    }
    let mut comp = vec![usize::MAX; nodes.len()];
    let mut next = 0;
    for &start in &ends {
        if comp[start] != usize::MAX {
            continue;
        }
        let mut stack = vec![start];
        comp[start] = next;
        while let Some(i) = stack.pop() {
            for &j in &adj[i] {
                if comp[j] == usize::MAX {
                    comp[j] = next;
                    stack.push(j);
                }
            }
        }
        next += 1;
    }
    let farthest = |set: &[usize]| -> Option<Runway> {
        let mut best: Option<Runway> = None;
        for (k, &i) in set.iter().enumerate() {
            for &j in &set[k + 1..] {
                let r = Runway {
                    a: (nodes[i].x, nodes[i].z),
                    b: (nodes[j].x, nodes[j].z),
                };
                if best.is_none_or(|b| r.length() > b.length()) {
                    best = Some(r);
                }
            }
        }
        best
    };
    let mut out = Vec::new();
    for c in 0..next {
        let set: Vec<usize> = ends.iter().copied().filter(|&i| comp[i] == c).collect();
        out.extend(farthest(&set));
    }
    if out.is_empty() {
        out.extend(farthest(&ends));
    }
    out
}

/// Add the "Warden" group with the four marks to `root`. `at` is in `MARKS`
/// order. Text goes into `locale` from `lc_start`. Returns the next free LC id.
pub fn apply_warden(
    root: &mut Il2Entity,
    locale: &mut LocaleTable,
    at: &[(f64, f64); 4],
    lc_start: i32,
) -> i32 {
    let mut next = root.max_index().saturating_add(1);
    let mut lc = lc_start.max(1);
    let mut group = named_group(GROUP_NAME, &mut next);
    for (mark, &(x, z)) in MARKS.iter().zip(at.iter()) {
        let mut sub = named_group(&mark.group_name(), &mut next);
        let mut w = Writer {
            mark: *mark,
            next: &mut next,
            lc: &mut lc,
            locale,
            out: &mut sub.children,
        };
        match mark.kind {
            Kind::Bullseye => {
                // Centre cross: N-centre-S carries the name on its middle
                // point, W-E crosses it.
                w.chain(
                    &[(x + CROSS_HALF_M, z), (x, z), (x - CROSS_HALF_M, z)],
                    HOME_PLATE_LINE,
                    false,
                    Some((1, BULLSEYE)),
                );
                w.chain(
                    &[(x, z - CROSS_HALF_M), (x, z + CROSS_HALF_M)],
                    HOME_PLATE_LINE,
                    false,
                    None,
                );
                for &(r, label) in mark.rings() {
                    w.chain(&ring(x, z, r), BULLSEYE_LINE, true, Some((0, label)));
                }
            }
            Kind::HomePlate => {
                w.chain(
                    &home_plate(x, z),
                    HOME_PLATE_LINE,
                    true,
                    Some((0, HOME_PLATE)),
                );
            }
        }
        group.children.push(sub);
    }
    root.children.push(group);
    lc
}

/// Corners of a range ring, the first one due north (+X).
pub fn ring(x: f64, z: f64, r: f64) -> Vec<(f64, f64)> {
    (0..RING_SIDES)
        .map(|k| {
            let a = std::f64::consts::TAU * k as f64 / RING_SIDES as f64;
            (x + r * a.cos(), z + r * a.sin())
        })
        .collect()
}

/// Corners of the Home Plate outline: flat edge north, point south. The
/// corners average to `(x, z)`.
pub fn home_plate(x: f64, z: f64) -> Vec<(f64, f64)> {
    // Baseball plate proportions: 17 wide, 8.5 straight sides, point 8.5 deep.
    let u = HOME_PLATE_WIDTH_M / 17.0;
    let shape = [
        (8.5, -8.5),
        (8.5, 8.5),
        (0.0, 8.5),
        (-8.5, 0.0),
        (0.0, -8.5),
    ];
    let n = shape.len() as f64;
    let (cx, cz) = shape
        .iter()
        .fold((0.0, 0.0), |(a, b), &(dx, dz)| (a + dx / n, b + dz / n));
    shape
        .iter()
        .map(|&(dx, dz)| (x + (dx - cx) * u, z + (dz - cz) * u))
        .collect()
}

/// Writes one mark's linked icons into its subgroup.
struct Writer<'a> {
    mark: Mark,
    next: &'a mut i32,
    lc: &'a mut i32,
    locale: &'a mut LocaleTable,
    out: &'a mut Vec<Il2Entity>,
}

impl Writer<'_> {
    /// One polyline. `closed` links the last corner back to the first.
    /// `label` puts text on one corner (the game shows it at that icon).
    fn chain(
        &mut self,
        pts: &[(f64, f64)],
        line: &str,
        closed: bool,
        label: Option<(usize, &str)>,
    ) {
        let ids: Vec<i32> = (0..pts.len() as i32).map(|k| *self.next + k).collect();
        *self.next += pts.len() as i32;
        for (k, &(x, z)) in pts.iter().enumerate() {
            let targets = match ids.get(k + 1) {
                Some(&id) => vec![id],
                None if closed => vec![ids[0]],
                None => Vec::new(),
            };
            let (name, desc) = match label {
                Some((at, text)) if at == k => {
                    let n = *self.lc;
                    *self.lc += 2;
                    self.locale.insert(n, text);
                    self.locale.insert(n + 1, "");
                    (n, n + 1)
                }
                _ => (0, 0),
            };
            self.out
                .push(icon(self.mark, x, z, ids[k], targets, line, name, desc));
        }
    }
}

/// The icon positions in a saved base map's "Warden" group, by mark.
pub fn recall_warden(root: &Il2Entity) -> Option<[Option<(f64, f64)>; 4]> {
    let group = root
        .children
        .iter()
        .find(|c| c.block_type == "Group" && c.name() == Some(GROUP_NAME))?;
    let mut at = [None; 4];
    for mark in MARKS {
        let name = mark.group_name();
        let Some(sub) = group
            .children
            .iter()
            .find(|c| c.block_type == "Group" && c.name() == Some(name.as_str()))
        else {
            continue;
        };
        at[mark.slot()] = mark_centre(sub, mark.kind);
    }
    at.iter().any(Option::is_some).then_some(at)
}

/// Where a mark's subgroup puts it: the average of the Bullseye ring corners
/// or the Home Plate outline corners. A subgroup from before the drawn shapes
/// (one point icon) gives that icon's position.
fn mark_centre(sub: &Il2Entity, kind: Kind) -> Option<(f64, f64)> {
    let icons: Vec<&Il2Entity> = sub
        .children
        .iter()
        .filter(|c| c.block_type == "MCU_Icon")
        .collect();
    let line = match kind {
        Kind::Bullseye => BULLSEYE_LINE,
        Kind::HomePlate => HOME_PLATE_LINE,
    };
    let shape: Vec<&Il2Entity> = icons
        .iter()
        .copied()
        .filter(|i| i.property("LineType") == Some(line) && !i.targets.is_empty())
        .collect();
    let pick = if shape.len() >= 3 { shape } else { icons };
    let pts: Vec<(f64, f64)> = pick.iter().filter_map(|i| i.pos_xz()).collect();
    if pts.is_empty() {
        return None;
    }
    let n = pts.len() as f64;
    Some(
        pts.iter()
            .fold((0.0, 0.0), |(a, b), &(x, z)| (a + x / n, b + z / n)),
    )
}

fn named_group(name: &str, next: &mut i32) -> Il2Entity {
    let mut g = Il2Entity::new("Group");
    g.set_name(name);
    g.index = Some(*next);
    g.set_property("Index", next.to_string());
    *next += 1;
    g.set_property("Desc", "\"\"");
    g
}

#[allow(clippy::too_many_arguments)]
fn icon(
    mark: Mark,
    x: f64,
    z: f64,
    id: i32,
    targets: Vec<i32>,
    line: &str,
    lc_name: i32,
    lc_desc: i32,
) -> Il2Entity {
    let (r, g, b) = match (mark.kind, mark.nato) {
        (Kind::Bullseye, _) => BULLSEYE_RGB,
        (Kind::HomePlate, true) => NATO_RGB,
        (Kind::HomePlate, false) => DPRK_RGB,
    };
    let mut e = Il2Entity::new("MCU_Icon");
    e.index = Some(id);
    e.set_property("Index", id.to_string());
    e.set_targets(targets);
    e.set_objects(Vec::new());
    e.set_property("XPos", format!("{x:.3}"));
    e.set_property("YPos", "0.000");
    e.set_property("ZPos", format!("{z:.3}"));
    e.set_property("XOri", "0");
    e.set_property("YOri", "0");
    e.set_property("ZOri", "0");
    e.set_property("Enabled", "1");
    e.set_property("LCName", lc_name.to_string());
    e.set_property("LCDesc", lc_desc.to_string());
    e.set_property("IconId", "0");
    e.set_property("RColor", r.to_string());
    e.set_property("GColor", g.to_string());
    e.set_property("BColor", b.to_string());
    e.set_property("LineType", line);
    e.set_property("Coalitions", mark.coalitions());
    e
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_group_file;
    use crate::serialize::serialize_group;

    fn ao() -> WorldAabb {
        WorldAabb::from_corners(100_000.0, 200_000.0, 180_000.0, 300_000.0)
    }

    fn field(name: &str, nato: bool, len: f64, x: f64) -> RunwayField {
        RunwayField {
            name: name.into(),
            nato,
            runway: Runway {
                a: (x, 250_000.0),
                b: (x + len, 250_000.0),
            },
        }
    }

    const DPRK_BULL: Mark = MARKS[0];
    const DPRK_HOME: Mark = MARKS[1];
    const NATO_BULL: Mark = MARKS[2];
    const NATO_HOME: Mark = MARKS[3];

    #[test]
    fn bullseye_is_the_centre_and_home_plate_the_longest_runway() {
        let fields = [
            field("Kimpo", true, 1_800.0, 110_000.0),
            field("Suwon", true, 2_400.0, 120_000.0),
            field("Pyongyang", false, 1_500.0, 170_000.0),
        ];
        let layout = auto_layout(ao(), &fields);
        assert_eq!(layout.get(DPRK_BULL), (140_000.0, 250_000.0));
        assert_eq!(layout.get(NATO_BULL), (140_000.0, 250_000.0));
        assert_eq!(layout.get(NATO_HOME), (121_200.0, 250_000.0));
        assert_eq!(layout.get(DPRK_HOME), (170_750.0, 250_000.0));
        assert_eq!(
            layout.home_source(true),
            &HomeSource::Field("Suwon".into(), 2_400.0)
        );
    }

    #[test]
    fn a_side_without_a_runway_gets_its_own_ao_edge() {
        let layout = auto_layout(ao(), &[field("Kimpo", true, 1_800.0, 110_000.0)]);
        assert_eq!(layout.get(DPRK_HOME), (180_000.0, 250_000.0));
        assert_eq!(layout.home_source(false), &HomeSource::AoEdge);
    }

    #[test]
    fn pins_hold_on_their_ao_only() {
        let layout = auto_layout(ao(), &[]);
        let mut pins = WardenPins::default();
        pins.pin(ao(), NATO_BULL, 1.0, 2.0);
        assert_eq!(pins.resolve(&layout)[2], (1.0, 2.0));
        assert_eq!(pins.resolve(&layout)[0], layout.get(DPRK_BULL));
        // A new AO lays everything out again.
        let other = WorldAabb::from_corners(0.0, 0.0, 50_000.0, 50_000.0);
        let moved = auto_layout(other, &[]);
        assert_eq!(pins.resolve(&moved), moved.at);
        assert!(!pins.any_pinned(other));
        pins.pin(other, DPRK_HOME, 5.0, 6.0);
        assert_eq!(pins.pinned(other, NATO_BULL), None);
        assert_eq!(pins.pinned(other, DPRK_HOME), Some((5.0, 6.0)));
    }

    fn graph(nodes: &[(f64, f64, &str, &str)]) -> Il2Entity {
        let mut text = String::from(
            "Group\n{\n  Name = \"F\";\n  Index = 1;\n  Desc = \"\";\n  MCU_TR_TaxiGraph\n  {\n    Index = 2;\n    Shape\n    {\n",
        );
        for (x, z, data, links) in nodes {
            text.push_str(&format!(
                "    Node\n    {{\n      X = {x};\n      Z = {z};\n      Links = [{links}];\n      Data\n      {{\n{data}      }}\n    }}\n"
            ));
        }
        text.push_str("    }\n  }\n}\n");
        parse_group_file(&text).expect("graph parses")
    }

    #[test]
    fn longest_runway_follows_the_linked_thresholds() {
        let end = "        Runway = 0;\n        RunwayEnd = 0;\n";
        let mid = "        Runway = 0;\n";
        let taxi = "        Type = 0;\n";
        // Runway A: nodes 0-1-2 (2 km). Runway B: 3-4 (1 km), far off to the
        // side so a diagonal between the runways would be longest of all.
        let g = graph(&[
            (0.0, 0.0, end, "1"),
            (1_000.0, 0.0, mid, "0, 2"),
            (2_000.0, 0.0, end, "1"),
            (0.0, 5_000.0, end, "4"),
            (1_000.0, 5_000.0, end, "3"),
            (500.0, 2_000.0, taxi, "1"),
        ]);
        let r = longest_runway(&g).expect("runway");
        assert!((r.length() - 2_000.0).abs() < 1e-6, "{r:?}");
        assert_eq!(r.midpoint(), (1_000.0, 0.0));
        assert_eq!(longest_runway(&graph(&[(0.0, 0.0, taxi, "")])), None);
    }

    /// Closed loops of linked icons in `icons`, as lists of icons.
    fn loops(icons: &[Il2Entity]) -> Vec<Vec<Il2Entity>> {
        let by_id: std::collections::HashMap<i32, &Il2Entity> =
            icons.iter().filter_map(|i| Some((i.index?, i))).collect();
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for start in icons {
            let id = start.index.unwrap();
            if seen.contains(&id) {
                continue;
            }
            let mut chain = vec![start.clone()];
            let mut cur = start;
            while let Some(&next) = cur.targets.first() {
                if next == id {
                    for c in &chain {
                        seen.insert(c.index.unwrap());
                    }
                    out.push(chain);
                    break;
                }
                let Some(n) = by_id.get(&next) else { break };
                if chain.len() > icons.len() {
                    break;
                }
                chain.push((*n).clone());
                cur = n;
            }
        }
        out
    }

    fn xz(i: &Il2Entity) -> (f64, f64) {
        i.pos_xz().unwrap()
    }

    #[test]
    fn marks_are_drawn_shapes_for_their_own_side_and_load_back() {
        let mut root = Il2Entity::new("Group");
        root.set_name("Korea Base Map");
        let mut locale = LocaleTable::default();
        let layout = auto_layout(ao(), &[field("Suwon", true, 2_400.0, 120_000.0)]);
        let next = apply_warden(&mut root, &mut locale, &layout.at, 10);
        // Labels: DPRK Bullseye 1 + 5 rings, DPRK Home Plate 1,
        // NATO Bullseye 1 + 4 rings, NATO Home Plate 1; two LC ids each.
        assert_eq!(next, 10 + 2 * 13);
        let text = serialize_group(&root);
        let back = parse_group_file(&text).expect("parses");
        let group = back.find_by_name(GROUP_NAME).expect("Warden group");
        for mark in MARKS {
            let (cx, cz) = layout.at[mark.slot()];
            let sub = group.find_by_name(&mark.group_name()).expect("subgroup");
            let icons: Vec<Il2Entity> = sub
                .children
                .iter()
                .filter(|c| c.block_type == "MCU_Icon")
                .cloned()
                .collect();
            assert!(icons.iter().all(|i| i.property("IconId") == Some("0")));
            let rgb = match (mark.kind, mark.nato) {
                (Kind::Bullseye, _) => ("100", "90", "80"),
                (Kind::HomePlate, true) => ("0", "120", "150"),
                (Kind::HomePlate, false) => ("155", "0", "0"),
            };
            assert!(
                icons.iter().all(|i| (
                    i.property("RColor").unwrap(),
                    i.property("GColor").unwrap(),
                    i.property("BColor").unwrap()
                ) == rgb),
                "{} colour",
                mark.group_name()
            );
            assert!(
                icons
                    .iter()
                    .all(|i| i.property("Coalitions") == Some(mark.coalitions()))
            );
            let named: Vec<(&Il2Entity, &str)> = icons
                .iter()
                .filter(|i| i.property("LCName") != Some("0"))
                .map(|i| {
                    let lc: i32 = i.property("LCName").unwrap().parse().unwrap();
                    (i, locale.get(lc).unwrap())
                })
                .collect();
            let shapes = loops(&icons);
            match mark.kind {
                Kind::Bullseye => {
                    let rings: Vec<_> = shapes
                        .iter()
                        .filter(|l| l[0].property("LineType") == Some(BULLSEYE_LINE))
                        .collect();
                    assert_eq!(rings.len(), mark.rings().len(), "{}", mark.group_name());
                    assert_eq!(shapes.len(), rings.len(), "the cross is not a loop");
                    for (ring, &(r, label)) in rings.iter().zip(mark.rings()) {
                        assert_eq!(ring.len(), RING_SIDES);
                        for c in ring.iter() {
                            let (x, z) = xz(c);
                            assert!(((x - cx).hypot(z - cz) - r).abs() < 0.01);
                        }
                        // The range sits on the top (north) corner.
                        let (i, t) = named
                            .iter()
                            .find(|(_, t)| *t == label)
                            .expect("range label");
                        assert_eq!(*t, label);
                        let (x, z) = xz(i);
                        assert!((x - (cx + r)).abs() < 0.01 && (z - cz).abs() < 0.01);
                    }
                    // The name sits on the centre point of the cross.
                    let (i, _) = named.iter().find(|(_, t)| *t == BULLSEYE).unwrap();
                    let (x, z) = xz(i);
                    assert!((x - cx).abs() < 0.01 && (z - cz).abs() < 0.01);
                    assert_eq!(named.len(), 1 + mark.rings().len());
                }
                Kind::HomePlate => {
                    assert_eq!(shapes.len(), 1);
                    let plate = &shapes[0];
                    assert_eq!(plate.len(), 5);
                    assert!(
                        plate
                            .iter()
                            .all(|c| c.property("LineType") == Some(HOME_PLATE_LINE))
                    );
                    assert_eq!(named.len(), 1);
                    assert_eq!(named[0].1, HOME_PLATE);
                    let (sx, sz) = plate
                        .iter()
                        .map(xz)
                        .fold((0.0, 0.0), |(a, b), (x, z)| (a + x / 5.0, b + z / 5.0));
                    assert!((sx - cx).abs() < 0.01 && (sz - cz).abs() < 0.01);
                    // Point south: the southernmost corner is on the centre line.
                    let south = plate
                        .iter()
                        .map(xz)
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .unwrap();
                    assert!((south.1 - cz).abs() < 0.01);
                }
            }
        }
        assert_eq!(MARKS[0].coalitions(), "[1]");
        assert_eq!(MARKS[3].coalitions(), "[2]");
        let recalled = recall_warden(&back).expect("recalled");
        for (slot, at) in recalled.iter().enumerate() {
            let (x, z) = at.expect("each mark loads back");
            let (ex, ez) = layout.at[slot];
            assert!((x - ex).abs() < 0.01 && (z - ez).abs() < 0.01, "{slot}");
        }
    }

    /// A base map written before the drawn shapes (one point icon per mark)
    /// still loads its positions back.
    #[test]
    fn point_icons_from_older_files_still_load_back() {
        let text = "Group\n{\n  Name = \"Warden\";\n  Index = 1;\n  Desc = \"\";\n  Group\n  {\n    Name = \"NATO Bullseye\";\n    Index = 2;\n    Desc = \"\";\n    MCU_Icon\n    {\n      Index = 3;\n      Targets = [];\n      Objects = [];\n      XPos = 1000.000;\n      YPos = 0.000;\n      ZPos = 2000.000;\n      IconId = 902;\n      LineType = 0;\n      Coalitions = [2];\n    }\n  }\n}\n";
        let mut root = Il2Entity::new("Group");
        root.children.push(parse_group_file(text).expect("parses"));
        let at = recall_warden(&root).expect("recalled");
        assert_eq!(at[2], Some((1_000.0, 2_000.0)));
        assert_eq!(at[0], None);
    }
}

#[cfg(test)]
mod bundled {
    use super::*;

    /// Every shipped airfield with a taxi graph gives a real runway length.
    #[test]
    fn bundled_airfields_have_plausible_runways() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/airfields");
        let mut seen = 0;
        for entry in std::fs::read_dir(dir).expect("assets/airfields") {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("Group")
                || path.file_name().and_then(|n| n.to_str()) == Some("catalog.Group")
            {
                continue;
            }
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            let Ok(root) = crate::parser::parse_group_file(&text) else {
                continue;
            };
            if let Some(r) = longest_runway(&root) {
                assert!((600.0..4_500.0).contains(&r.length()), "{path:?}: {r:?}");
                seen += 1;
            }
        }
        assert!(seen > 0);
    }
}
