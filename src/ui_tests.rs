//! ui_tests.rs — end-to-end UI tests on a headless `egui::Context`
//!
//! A `Harness` runs real frames of `GroupGeneratorApp::ui`, reads the
//! AccessKit tree egui builds each frame to find widgets by label, and
//! clicks, drags and types through synthetic input events. File dialogs are
//! answered from a queue (`dialog::answer`), so Load… / Generate paths run
//! exactly as in the app, writing into a temp folder. Generation logic has
//! its own unit tests in each module; these check that the UI drives it.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use eframe::egui::accesskit::{self as ak, Role};
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};

use super::airfield::country_name;
use super::builder::{FIELD_LABEL_W, skill_name};
use super::map::{fighter_svg_north, rasterize_svg};
use super::*;
use crate::heightprobe;
use crate::template::{OrderKind, TemplateOptions, append_seat};

/// Test stand-in for `rfd::FileDialog`: every pick pops the next prepared
/// answer. A dialog with no prepared answer is a test bug and panics.
pub mod dialog {
    use super::*;

    thread_local! {
        static ANSWERS: RefCell<VecDeque<Vec<PathBuf>>> = const { RefCell::new(VecDeque::new()) };
    }

    /// Queue the paths the next dialog returns (one path for single picks).
    pub fn answer(paths: Vec<PathBuf>) {
        ANSWERS.with(|a| a.borrow_mut().push_back(paths));
    }

    pub fn pending() -> usize {
        ANSWERS.with(|a| a.borrow().len())
    }

    fn next() -> Vec<PathBuf> {
        ANSWERS
            .with(|a| a.borrow_mut().pop_front())
            .expect("a file dialog opened with no prepared answer")
    }

    pub struct FileDialog;

    impl FileDialog {
        pub fn new() -> Self {
            FileDialog
        }
        pub fn add_filter(self, _name: impl Into<String>, _extensions: &[impl ToString]) -> Self {
            self
        }
        pub fn set_file_name(self, _name: impl Into<String>) -> Self {
            self
        }
        pub fn set_directory(self, _dir: impl AsRef<std::path::Path>) -> Self {
            self
        }
        pub fn pick_file(self) -> Option<PathBuf> {
            next().into_iter().next()
        }
        pub fn pick_files(self) -> Option<Vec<PathBuf>> {
            Some(next())
        }
        pub fn save_file(self) -> Option<PathBuf> {
            next().into_iter().next()
        }
        pub fn pick_folder(self) -> Option<PathBuf> {
            next().into_iter().next()
        }
    }
}

/// Test stand-in for the formatted text on the Windows clipboard.
pub mod clipboard {
    use super::*;

    thread_local! {
        static HTML: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    pub fn set_html(html: Option<&str>) {
        HTML.with(|slot| *slot.borrow_mut() = html.map(str::to_owned));
    }

    pub fn html() -> Option<String> {
        HTML.with(|slot| slot.borrow().clone())
    }
}

const SCREEN: Vec2 = Vec2::new(1400.0, 1280.0);
const CTRL: Modifiers = Modifiers {
    alt: false,
    ctrl: true,
    shift: false,
    mac_cmd: false,
    command: true,
};

#[derive(Clone, Debug)]
struct Node {
    label: String,
    role: Role,
    rect: Rect,
    disabled: bool,
    toggled: Option<bool>,
}

struct Harness {
    ctx: egui::Context,
    app: GroupGeneratorApp,
    nodes: Vec<Node>,
    time: f64,
    mods: Modifiers,
    pointer: Pos2,
    screen: Vec2,
    dir: PathBuf,
}

fn repo(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

impl Harness {
    /// A fresh app with every output folder and the height store in a temp dir.
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("il2_ui_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::apply(&ctx);
        let mut app = GroupGeneratorApp::default();
        app.terrain_store_path = dir.join("store").join("korea_100m.hgt");
        app.terrain_use_builtin = false;
        app.harvest_db_dir = dir.join("airfields").display().to_string();
        app.harvest_missions_dir = dir.join("missions").display().to_string();
        app.map_template_dir = dir.join("template").display().to_string();
        // Random flight names stay on, with one seed, so two builds match.
        app.marks_seed = Some(1);
        app.mark_saved(AppMode::Template);
        app.mark_saved(AppMode::Map);
        let mut h = Harness {
            ctx,
            app,
            nodes: Vec::new(),
            time: 0.0,
            mods: Modifiers::NONE,
            pointer: Pos2::ZERO,
            screen: SCREEN,
            dir,
        };
        h.settle();
        h
    }

    fn step(&mut self, events: Vec<Event>) {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            modifiers: self.mods,
            events,
            // A real GPU allows large textures; the high-resolution map needs one.
            max_texture_side: Some(16_384),
            ..Default::default()
        };
        self.time += 1.0 / 60.0;
        let app = &mut self.app;
        let out = self.ctx.run(raw, |ctx| app.ui(ctx));
        if let Some(update) = out.platform_output.accesskit_update {
            self.nodes = update
                .nodes
                .iter()
                .filter_map(|(_, n)| to_node(n))
                .collect();
        }
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            self.step(Vec::new());
        }
        // Opening the map starts the folder parse on a worker and returns.
        // A settled click is one where that result has been applied, so a
        // later assert sees the landscape list. A single step does not wait.
        for _ in 0..400 {
            if self.app.map_open_rx.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.step(Vec::new());
        }
    }

    fn all(&self, label: &str) -> Vec<Node> {
        self.nodes
            .iter()
            .filter(|n| n.label == label)
            .cloned()
            .collect()
    }

    fn find(&self, label: &str) -> Node {
        let hits = self.all(label);
        assert!(
            !hits.is_empty(),
            "no widget labelled {label:?}. Labels: {:?}",
            self.labels()
        );
        hits[0].clone()
    }

    fn find_prefix(&self, prefix: &str) -> Node {
        self.nodes
            .iter()
            .find(|n| n.label.starts_with(prefix))
            .cloned()
            .unwrap_or_else(|| panic!("no widget starting {prefix:?}. Labels: {:?}", self.labels()))
    }

    fn has(&self, label: &str) -> bool {
        self.nodes.iter().any(|n| n.label == label)
    }

    fn labels(&self) -> Vec<String> {
        self.nodes
            .iter()
            .map(|n| n.label.clone())
            .filter(|l| !l.is_empty())
            .collect()
    }

    fn move_to(&mut self, pos: Pos2) {
        self.pointer = pos;
        self.step(vec![Event::PointerMoved(pos)]);
    }

    fn click_at(&mut self, pos: Pos2) {
        self.click_at_with(pos, PointerButton::Primary);
    }

    fn click_at_with(&mut self, pos: Pos2, button: PointerButton) {
        self.move_to(pos);
        let mods = self.mods;
        self.step(vec![Event::PointerButton {
            pos,
            button,
            pressed: true,
            modifiers: mods,
        }]);
        self.step(vec![Event::PointerButton {
            pos,
            button,
            pressed: false,
            modifiers: mods,
        }]);
        self.settle();
    }

    fn click(&mut self, label: &str) {
        let n = self.find(label);
        assert!(!n.disabled, "{label:?} is disabled");
        self.click_at(n.rect.center());
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.move_to(from);
        let mods = self.mods;
        self.step(vec![Event::PointerButton {
            pos: from,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: mods,
        }]);
        for k in 1..=8 {
            let p = from + (to - from) * (k as f32 / 8.0);
            self.move_to(p);
        }
        self.step(vec![Event::PointerButton {
            pos: to,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: mods,
        }]);
        self.settle();
    }

    fn key_with(&mut self, key: Key, modifiers: Modifiers) {
        let before = self.mods;
        self.mods = modifiers;
        self.step(vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
        self.step(vec![Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers,
        }]);
        self.mods = before;
        self.settle();
    }

    fn key(&mut self, key: Key) {
        self.key_with(key, Modifiers::NONE);
    }

    /// Open a page by its old tab name or its rail label. Every page is an
    /// item of the rail tree; a sub-mode is one more click in the header.
    fn tab(&mut self, label: &str) {
        match label {
            "Fighter Pack" => self.nav("Automatic Fighters"),
            "Exclusive Activation" | "Exclusive" => {
                self.nav("Activation");
                self.click("Exclusive");
            }
            "Air Tasking" | "Mission Tasking" => self.nav("Air Support Library"),
            "Airfield" => self.nav("Airfields"),
            "Order of battle" => {
                self.nav("Template");
                self.click("2 · Order of battle");
            }
            "Harvester" => {
                self.nav("Airfields");
                self.click("Harvester");
            }
            "Airfield Scramble" => {
                self.nav("Airfields");
                self.click("Scramble");
            }
            "Activation Scramble" => {
                self.nav("Activation");
                self.click("Scramble");
            }
            other => self.nav(other),
        }
    }

    /// Click a rail tree item. Pages repeat some of those words (the Forces
    /// overview names Template), so only the rail's buttons count.
    fn nav(&mut self, label: &str) {
        let node = self
            .nodes
            .iter()
            .find(|n| n.label == label && n.role == Role::Button && n.rect.right() <= shell::RAIL_W + 1.0)
            .cloned()
            .unwrap_or_else(|| panic!("no rail item {label:?}. Labels: {:?}", self.labels()));
        self.click_at(node.rect.center());
    }

    /// Step until the map can draw and the background folder parse has been
    /// applied. The lod0 extents picture is ready as soon as its georef file
    /// loads. Without that capture, the small JPEG arrives on a worker.
    fn wait_for_map(&mut self) {
        for _ in 0..2000 {
            let picture = self.app.overview_extents.is_some()
                || self.app.overview_map_on
                || self.app.map_lo_tex.is_some();
            if picture && self.app.map_open_rx.is_none() {
                self.settle();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.step(Vec::new());
        }
        panic!("map texture never loaded");
    }

    fn status(&self) -> String {
        self.app.status_text()
    }

    fn out(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

fn to_node(n: &ak::Node) -> Option<Node> {
    let r = n.bounds()?;
    Some(Node {
        // Buttons carry their text as the label; plain labels and links as the value.
        label: n
            .label()
            .or_else(|| n.value())
            .unwrap_or_default()
            .to_string(),
        role: n.role(),
        rect: Rect::from_min_max(
            Pos2::new(r.x0 as f32, r.y0 as f32),
            Pos2::new(r.x1 as f32, r.y1 as f32),
        ),
        disabled: n.is_disabled(),
        toggled: n.toggled().map(|t| t == ak::Toggled::True),
    })
}

fn assert_group_file(path: &Path) {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert!(text.len() > 100, "{} is nearly empty", path.display());
    crate::parser::parse_group_file(&text)
        .unwrap_or_else(|e| panic!("{} does not parse: {e}", path.display()));
}

// ── Shell ─────────────────────────────────────────────────────────────────

#[test]
fn rail_and_ctrl_numbers_switch_every_tab() {
    let mut h = Harness::new("rail");
    for (mode, label) in MODES {
        h.tab(label);
        assert!(h.app.mode == mode, "rail {label}");
    }
    for (i, key) in [Key::Num1, Key::Num2, Key::Num3]
    .into_iter()
    .enumerate()
    {
        h.key_with(key, CTRL);
        assert!(h.app.mode == MODES[i].0, "Ctrl {}", i + 1);
    }
}

#[test]
fn f1_and_rail_help_open_the_help_for_the_tab() {
    let mut h = Harness::new("help");
    h.tab("Exclusive Activation");
    h.key(Key::F1);
    assert!(h.app.help_open);
    assert!(h.app.help_topic == HelpTopic::Exclusive);
    h.app.help_open = false;
    h.tab("Map");
    h.click("Help");
    assert!(h.app.help_open && h.app.help_topic == HelpTopic::Front);
}

#[test]
fn every_tab_has_a_primary_button_with_its_shortcut() {
    let mut h = Harness::new("primary");
    for (mode, label) in MODES {
        h.tab(label);
        let primary = match h.app.work_mode() {
            AppMode::Map | AppMode::Forces => "Export Base Map",
            AppMode::Settings => "Saved automatically",
            AppMode::Mission => "Save Mission As…",
            AppMode::Template | AppMode::Recon => "Export Group",
            _ => "Generate File",
        };
        let _ = mode;
        let n = h.find(primary);
        assert!(
            n.rect.height() >= 28.0,
            "{label}: primary button {} px tall",
            n.rect.height()
        );
    }
}

#[test]
fn the_mission_type_is_only_a_switch_and_map_can_create_one() {
    use crate::frontlines::Season;
    use crate::mission::{CloudPreset, MissionKind};

    let mut h = Harness::new("missionpkg");
    h.tab("Map");
    let create = h.find("Save Mission As…");
    assert!(create.rect.height() >= 28.0);
    h.tab("Mission");
    assert!(h.app.mode == AppMode::Mission);
    assert_eq!(h.app.mission.package.title, "Korea");
    // A winter dawn with its own wind and briefing.
    h.app.mission.date_override = Some((12, 1, 1951));
    let pkg = &mut h.app.mission.package;
    pkg.title = "Dawn strike".into();
    pkg.hour = 5;
    pkg.minute = 40;
    pkg.clouds = CloudPreset::new(40);
    pkg.climate_custom = true;
    pkg.wind_from_deg = 75;
    pkg.briefing.rebase("Hit the bridge");
    pkg.briefing.toggle(0, 3, crate::mission::StyleBit::Bold);
    h.settle();
    let package = h.app.mission.package.clone();
    for (label, kind) in [
        ("Co-op", MissionKind::Coop),
        ("Deathmatch", MissionKind::Deathmatch),
        ("Single-player", MissionKind::Single),
    ] {
        h.click(label);
        assert_eq!(h.app.mission.active, kind);
        assert_eq!(h.app.mission.package, package, "{label}");
        assert_eq!(h.app.mission.date_override, Some((12, 1, 1951)), "{label}");
        assert_eq!(h.app.mission_scene().season, Season::Winter, "{label}");
    }
    assert!(h.find("SEA STATE").rect.height() > 0.0);
    assert!(h.find("BRIEFING").rect.width() > 0.0);
    assert!(h.find("Load mission…").rect.height() >= 28.0);
}

/// The Briefing page with `text` in the editor and all of it selected.
fn briefing_editor(name: &str, text: &str) -> Harness {
    clipboard::set_html(None);
    let mut h = Harness::new(name);
    h.app.mission.package.briefing = crate::mission::Briefing::empty();
    h.app.mission.package.briefing.rebase(text);
    h.tab("Briefing");
    let editor = h
        .nodes
        .iter()
        .find(|n| n.role == Role::MultilineTextInput)
        .expect("the briefing editor")
        .rect;
    h.click_at(editor.min + Vec2::new(12.0, 10.0));
    h.key_with(Key::A, CTRL);
    h
}

#[test]
fn pasted_tags_become_styles_in_the_briefing() {
    let mut h = briefing_editor("pastetags", "old");
    h.step(vec![Event::Paste("<b>bold words</b> and <ul>underlined words</ul>".into())]);
    h.settle();
    let brief = &h.app.mission.package.briefing;
    assert_eq!(brief.text, "bold words and underlined words");
    assert_eq!(brief.to_html(), "<b>bold words</b> and <u>underlined words</u>");
    // The cursor is after the paste, and typing there goes on as usual.
    h.step(vec![Event::Text("!".into())]);
    h.settle();
    assert!(h.app.mission.package.briefing.text.ends_with("words!"));
    // A plain paste stays plain, also one with a loose angle bracket.
    h.key_with(Key::A, CTRL);
    h.step(vec![Event::Paste("alt < 500 m".into())]);
    h.settle();
    assert_eq!(h.app.mission.package.briefing.to_html(), "alt &lt; 500 m");
}

#[test]
fn formatted_clipboard_text_keeps_its_styles_in_the_briefing() {
    let mut h = briefing_editor("pastehtml", "old");
    clipboard::set_html(Some("<p><b>Primary</b> hit <u>the bridge</u></p>"));
    h.step(vec![Event::Paste("Primary hit the bridge".into())]);
    h.settle();
    clipboard::set_html(None);
    let html = "<b>Primary</b> hit <u>the bridge</u>";
    assert_eq!(h.app.mission.package.briefing.to_html(), html);
    // Copy in the briefing, then paste after it: only the text is on the
    // clipboard, and the styles come from the copy.
    h.key_with(Key::A, CTRL);
    h.step(vec![Event::Copy]);
    h.settle();
    h.key(Key::ArrowRight);
    h.step(vec![Event::Text(" ".into())]);
    h.step(vec![Event::Paste("Primary hit the bridge".into())]);
    h.settle();
    let twice = h.app.mission.package.briefing.to_html();
    assert_eq!(twice.matches("<b>Primary</b>").count(), 2, "{twice}");
}

#[test]
fn mission_wind_is_the_takeoff_heading() {
    let mut app = GroupGeneratorApp::default();
    app.mission.package.climate_custom = true;
    app.mission.package.wind_from_deg = 90;
    app.mission.package.wind_speed_mps = 12;
    assert_eq!(app.mission_takeoff_heading(), Some(90.0));
    app.mission.package.wind_from_deg = -10;
    assert_eq!(app.mission_takeoff_heading(), Some(350.0));
    app.mission.package.wind_speed_mps = 0;
    assert_eq!(app.mission_takeoff_heading(), None);
}

#[test]
fn load_mission_button_restores_a_utility_file() {
    use crate::frontlines::Season;
    use crate::locale::{encode_locale_utf16le, serialize_locale};
    use crate::mission::{
        MissionKind, MissionPackage, MissionScene, describe, render_mission, stamp_briefing,
    };

    let mut h = Harness::new("missionload");
    let mut package = MissionPackage {
        title: "Furball".into(),
        ..Default::default()
    };
    package.hour = 16;
    package.briefing.rebase("Meet over the river");
    let scene = MissionScene {
        season: Season::Summer,
        year: 1952,
        month: 6,
        day: 8,
    };
    let html = describe(&package, &scene);
    let mut tables = std::collections::HashMap::new();
    let (name, desc, author) = stamp_briefing(&mut tables, "Furball", &html);
    let text = render_mission(
        MissionKind::Deathmatch,
        &package,
        &scene,
        name,
        desc,
        author,
        "Group\r\n{\r\n  Name = \"Korea Base Map\";\r\n}\r\n",
    );
    let path = h.dir.join("Furball.mission");
    std::fs::write(&path, text).unwrap();
    let eng = encode_locale_utf16le(&serialize_locale(&tables["eng"]));
    std::fs::write(path.with_extension("eng"), eng).unwrap();

    h.app.custom_front_xz = vec![(1.0, 2.0), (3.0, 4.0)];
    h.tab("Mission");
    dialog::answer(vec![path]);
    h.click("Load mission…");
    // The front just drawn is not saved: it asks first.
    assert!(h.app.confirm == Some(Confirm::LoadMission), "asks before replacing");
    assert!(h.has("Save mission first") && h.has("Open without saving"));
    assert_eq!(dialog::pending(), 1, "nothing opened yet");
    h.click("Open without saving");
    assert_eq!(h.app.mission.active, MissionKind::Deathmatch);
    assert_eq!(h.app.mission.package.title, "Furball");
    assert!(!h.app.is_dirty(AppMode::Mission), "the loaded mission counts as saved");
    assert_eq!(h.app.mission.package.hour, 16);
    assert_eq!(h.app.mission.package.wind_speed_mps, 5);
    assert!(
        h.app.custom_front_xz.is_empty(),
        "the group in the mission replaces the map front"
    );
    let mark = crate::frontlines::mark_on_or_before(8, 6, 1952);
    assert_eq!(
        h.app.front_t, mark as f32,
        "the file date sets the Map strip"
    );
    assert_eq!(h.app.mission.date_override, Some((8, 6, 1952)));
    h.settle();
    assert_eq!(
        h.app.mission.date_override,
        Some((8, 6, 1952)),
        "the file's day stays after the strip moves to its mark"
    );
    assert!(matches!(
        h.app.status,
        Status::Info(ref text) if text.contains("Furball.mission") && text.contains("Loaded base map")
    ));
}

#[test]
fn map_date_overrides_the_mission_date_and_not_the_reverse() {
    use crate::frontlines::{Season, TIMELINE};

    let mut h = Harness::new("missiondate");
    h.tab("Mission");
    let front_t = h.app.front_t;
    h.app.mission.date_override = Some((3, 12, 1951));
    h.settle();
    assert_eq!(
        h.app.front_t, front_t,
        "a Mission date leaves the front alone"
    );
    let scene = h.app.mission_scene();
    assert_eq!((scene.day, scene.month, scene.year), (3, 12, 1951));
    assert_eq!(
        scene.season,
        Season::Winter,
        "the Mission date sets the season"
    );
    assert_eq!(scene.prefix(), "wi");

    h.app.front_t = front_t + 1.0;
    h.settle();
    let mark = TIMELINE[front_t as usize + 1];
    let scene = h.app.mission_scene();
    assert_eq!(h.app.mission.date_override, None);
    assert_eq!(
        (scene.day, scene.month, scene.year),
        (mark.day, mark.month, mark.year)
    );
    assert_eq!(scene.season, mark.season);
}

// ── Template ──────────────────────────────────────────────────────────────

/// "+ Add" sits at the right end of each model row.
fn add_model(h: &mut Harness, model: &str) {
    formation(h);
    let row = h.find(&format!("Model {model}"));
    h.click_at(Pos2::new(row.rect.right() - 20.0, row.rect.center().y));
}

/// Template sub-mode 1: models on the left, the formation in the middle.
fn formation(h: &mut Harness) {
    if h.app.tpl_view != TplView::Formation {
        h.click("1 · Formation");
    }
}

/// Template sub-mode 2: the order tree, with the selection on the right.
fn battle(h: &mut Harness) {
    if h.app.tpl_view != TplView::Battle {
        h.click("2 · Order of battle");
    }
}

#[test]
fn template_add_select_remove_undo_reset_and_generate() {
    let mut h = Harness::new("template");
    h.tab("Template");
    add_model(&mut h, "F-51D");
    add_model(&mut h, "F-51D");
    add_model(&mut h, "Il-10");
    assert_eq!(h.app.tpl_seats.len(), 3);
    assert_eq!(h.app.tpl_seats[2].unit.label(), "Il-10");

    // Select card 1: the right panel shows the unit.
    battle(&mut h);
    h.click("Unit card 1");
    assert!(matches!(h.app.tpl_select, Some(TplSelect::Seat(0))));
    assert!(h.has("SELECTED · UNIT 1"), "{:?}", h.labels());

    // + Order ▾ → Goto WP adds an order to the selected unit.
    let orders = h.app.tpl_seats[0].orders.len();
    h.click("+ Order ▾");
    h.click("Goto WP");
    assert_eq!(h.app.tpl_seats[0].orders.len(), orders + 1);

    // Remove unit 2 from the inspector, then Ctrl Z brings it back identical.
    let before = h.app.tpl_fingerprint();
    h.click("Unit card 2");
    h.click("Remove unit");
    assert_eq!(h.app.tpl_seats.len(), 2);
    assert!(h.status().is_empty() || !h.status().contains("Undone"));
    assert!(h.has("Undo"), "status bar offers Undo");
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.tpl_seats.len(), 3);
    assert_eq!(h.app.tpl_fingerprint(), before);

    // Reset asks first; Esc cancels; confirming clears; Ctrl Z restores.
    h.click("Reset");
    assert!(h.app.confirm == Some(Confirm::ResetTemplate));
    h.key(Key::Escape);
    assert!(h.app.confirm.is_none());
    assert_eq!(h.app.tpl_seats.len(), 3);
    h.click("Reset");
    let dialog_reset = h
        .all("Reset")
        .into_iter()
        .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .unwrap();
    h.click_at(dialog_reset.rect.center());
    assert!(h.app.tpl_seats.is_empty());
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.tpl_seats.len(), 3);

    // Ctrl G writes the file the Generate button writes.
    let out = h.out("tpl.Group");
    dialog::answer(vec![out.clone()]);
    h.key_with(Key::G, CTRL);
    assert_group_file(&out);
    assert!(
        !h.app.is_dirty(AppMode::Template),
        "Generate marks the template saved"
    );
    assert_eq!(dialog::pending(), 0);
}

#[test]
fn template_mission_menu_adds_a_cap() {
    let mut h = Harness::new("mission");
    h.tab("Template");
    add_model(&mut h, "F-51D");
    battle(&mut h);
    h.click("Unit card 1");
    h.click("+ Mission ▾");
    h.click("CAP");
    assert!(
        h.app.tpl_seats[0]
            .orders
            .iter()
            .any(|o| o.kind == crate::template::OrderKind::GotoWaypoint && o.loop_to == Some(1)),
        "CAP closes the diamond"
    );
    assert_eq!(h.app.tpl_seats[0].events.len(), 5);
    assert!(h.app.tpl_seats[0].events.iter().any(|e| {
        e.kind == crate::template::EntityEvent::OnKilled
            && e.then == crate::template::EventThen::AllDestroyed
    }));
    assert!(h.status().contains("CAP"));
}

#[test]
fn template_cards_reorder_by_drag() {
    let mut h = Harness::new("drag");
    h.tab("Template");
    for m in ["F-51D", "Il-10", "B-29 (simple)"] {
        add_model(&mut h, m);
    }
    battle(&mut h);
    let c3 = h.find("Unit card 3").rect;
    let c1 = h.find("Unit card 1").rect;
    h.drag(c3.center(), Pos2::new(c1.center().x, c1.top() + 4.0));
    let order: Vec<&str> = h.app.tpl_seats.iter().map(|s| s.unit.label()).collect();
    assert_eq!(order, ["B-29 (simple)", "F-51D", "Il-10"]);
}

#[test]
fn template_load_over_edits_asks_first() {
    let mut h = Harness::new("load");
    h.tab("Template");
    add_model(&mut h, "F-51D");
    h.click("Load…");
    assert!(
        h.app.confirm == Some(Confirm::LoadTemplate),
        "unsaved edits ask before Load"
    );
    let file = repo("TemplateExamples/Historical1950/1950_US_F51_ArmedRecon_2plus2.Group");
    dialog::answer(vec![file]);
    let confirm = h
        .all("Load…")
        .into_iter()
        .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .unwrap();
    h.click_at(confirm.rect.center());
    assert_eq!(h.app.tpl_seats.len(), 4, "{}", h.status());
    assert!(!h.app.is_dirty(AppMode::Template));
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.tpl_seats.len(), 1, "Ctrl Z undoes the load");
}

#[test]
fn template_preview_shows_the_highlighted_model_before_add() {
    let mut h = Harness::new("tplpreview");
    h.tab("Template");
    assert!(h.app.tpl_seats.is_empty());
    let pick = h.app.displayed_catalog()[h.app.tpl_add_pick]
        .label()
        .to_string();
    assert!(
        h.has(&pick),
        "the highlighted model is named in the preview"
    );
    let specs = h.find_prefix("Type: ");
    let formation = h.find("Formation view");
    let models = h.find("MODELS");
    assert!(
        specs.rect.top() < models.rect.top(),
        "preview sits above Models"
    );
    assert!(
        specs.rect.right() < formation.rect.left(),
        "preview stays in the model panel"
    );
    assert!(
        formation.rect.width() > 400.0,
        "the formation view keeps the center"
    );
    assert!(
        h.has("Placement & Checkzones"),
        "place and spawn stay reachable before a unit is added"
    );
    assert!(h.has("Activate or Spawn"));
    let script = h.app.displayed_catalog()[h.app.tpl_add_pick].script.clone();
    let plain = super::builder::plain_class_line(crate::model_spec::class_for(&script));
    assert!(h.has(plain), "a plain description of the highlighted model");

    add_model(&mut h, "Il-10");
    let formation = h.find("Formation view");
    let kicker = h.find("SELECTED · UNIT 1");
    assert!(
        (kicker.rect.left() - (formation.rect.left() + 14.0)).abs() < 2.0,
        "unit options use the formation's 14 px left margin"
    );
    let about = h.find("A ground-attack aircraft. It strikes targets on the ground.");
    let models = h.find("MODELS");
    assert!(
        about.rect.top() < models.rect.top(),
        "the description stays above Models"
    );
    assert!(
        !h.has("Unit card 1"),
        "the order of battle is its own sub-mode, so it does not repeat it"
    );
    assert!(h.has("Change Model"));
    assert!(
        h.has("Placement & Checkzones"),
        "selecting a unit does not hide place and spawn"
    );
    assert!(h.has("Activate or Spawn"));
}

#[test]
fn template_empty_view_names_the_first_step_and_adds_the_pick() {
    let mut h = Harness::new("tplempty");
    h.tab("Template");
    assert!(
        h.has("Pick a model on the left, then + Add to begin."),
        "{:?}",
        h.labels()
    );
    let pick = h.app.displayed_catalog()[h.app.tpl_add_pick]
        .label()
        .to_string();
    h.click(&format!("+ Add {pick}"));
    assert_eq!(h.app.tpl_seats.len(), 1);
    assert_eq!(h.app.tpl_seats[0].unit.label(), pick);
    assert!(!h.has("Pick a model on the left, then + Add to begin."));

    // A kind with no models offers to show the list instead.
    h.app.tpl_seats.clear();
    h.app
        .tpl_catalog
        .retain(|u| u.kind != CatalogKind::UserAdded);
    h.click("User Added");
    h.click("Show model list");
    assert!(
        !h.app.tpl_show_models,
        "the left panel consumed the request"
    );
    assert!(h.app.tpl_seats.is_empty());
}

#[test]
fn template_kind_cells_and_both_filters() {
    let mut h = Harness::new("tplkinds");
    h.tab("Template");
    // Two rows of equal cells: four, then three.
    let row1: Vec<Node> = ["Planes", "Vehicles", "Infantry", "Trains"]
        .iter()
        .map(|l| h.find(l))
        .collect();
    let row2: Vec<Node> = ["Ships", "Fixed Units", "User Added"]
        .iter()
        .map(|l| h.find(l))
        .collect();
    for row in [&row1, &row2] {
        for n in row.iter() {
            assert!(
                (n.rect.width() - row[0].rect.width()).abs() < 1.0,
                "{} is {} px",
                n.label,
                n.rect.width()
            );
            assert!((n.rect.top() - row[0].rect.top()).abs() < 0.5 && n.rect.height() >= 28.0);
        }
    }
    assert!(row2[0].rect.top() > row1[0].rect.top());
    h.click("Vehicles");
    assert!(h.app.tpl_kind == CatalogKind::Vehicle);
    h.click("Planes");

    // Planes have both a class and a country filter; the list obeys both.
    let countries = h.app.countries_for_kind(CatalogKind::Plane);
    assert!(countries.len() > 1 && h.app.classes_for_kind(CatalogKind::Plane).len() > 1);
    let panel_right = h.find("Planes").rect.left() + 270.0;
    let mut combos: Vec<Node> = h
        .nodes
        .iter()
        .filter(|n| n.role == Role::ComboBox && n.rect.left() < panel_right)
        .cloned()
        .collect();
    combos.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
    assert_eq!(combos.len(), 2, "class and country combos");
    h.click_at(combos[1].rect.center());
    let country = countries[countries.len() - 1];
    h.click(&country_short(country));
    assert_eq!(h.app.tpl_country, Some(country));
    let shown = h.app.displayed_catalog();
    assert!(!shown.is_empty() && shown.iter().all(|u| u.country() == country));
    for u in &shown {
        assert!(h.has(&format!("Model {}", u.label())));
    }
    let hidden = h
        .app
        .tpl_catalog
        .iter()
        .find(|u| u.kind == CatalogKind::Plane && u.country() != country)
        .unwrap();
    assert!(
        !h.has(&format!("Model {}", hidden.label())),
        "{} is filtered out",
        hidden.label()
    );
}

/// The class combo and Change Model both have to pick one type, not only
/// open. A parent scroll or the formation canvas used to eat that click.
#[test]
fn template_class_filter_and_change_model_pick_a_type() {
    let mut h = Harness::new("tpltypes");
    h.tab("Template");
    let classes = h.app.classes_for_kind(CatalogKind::Plane);
    let fighter = classes
        .iter()
        .copied()
        .find(|c| c.label() == "Fighter")
        .expect("planes include fighters");
    let panel_right = h.find("Planes").rect.left() + 270.0;
    let mut combos: Vec<Node> = h
        .nodes
        .iter()
        .filter(|n| n.role == Role::ComboBox && n.rect.left() < panel_right)
        .cloned()
        .collect();
    combos.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
    h.click_at(combos[0].rect.center());
    assert!(
        h.has("Fighter"),
        "class popup lists Fighter: {:?}",
        h.labels()
    );
    h.click("Fighter");
    assert_eq!(h.app.tpl_class, Some(fighter));
    let shown = h.app.displayed_catalog();
    assert!(
        !shown.is_empty()
            && shown
                .iter()
                .all(|u| crate::model_spec::class_for(&u.script) == fighter)
    );

    // Clicking the model name selects it. + Add is the right-hand end.
    let other = shown
        .iter()
        .find(|u| u.label() != shown[0].label())
        .unwrap();
    let row = h.find(&format!("Model {}", other.label()));
    h.click_at(Pos2::new(row.rect.left() + 24.0, row.rect.center().y));
    assert_eq!(
        h.app.tpl_add_pick,
        shown
            .iter()
            .position(|u| u.label() == other.label())
            .unwrap()
    );

    add_model(&mut h, "F-51D");
    let change = h.find("Change Model");
    let model_combo = h
        .nodes
        .iter()
        .filter(|n| {
            n.role == Role::ComboBox
                && n.rect.top() >= change.rect.top() - 4.0
                && (n.rect.left() - change.rect.left()).abs() < 40.0
        })
        .min_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .cloned()
        .expect("model combo under Change Model");
    h.click_at(model_combo.rect.center());
    let last = h
        .app
        .tpl_catalog
        .iter()
        .filter(|u| u.kind == CatalogKind::Plane)
        .map(|u| u.label().to_string())
        .max()
        .unwrap();
    let before = h.find(&last).rect.top();
    // Wheel while the pointer is on the open list. The formation view must
    // not eat this, or types below the fold cannot be reached.
    let hover = h.find("Il-10").rect.center();
    h.move_to(hover);
    for _ in 0..8 {
        h.step(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -80.0),
            modifiers: Modifiers::NONE,
        }]);
    }
    h.settle();
    let after = h.find(&last).rect.top();
    assert!(
        after < before - 20.0,
        "{last} did not scroll into reach ({before} -> {after})"
    );
    h.click(&last);
    assert_eq!(h.app.tpl_seats[0].unit.label(), last);

    // The widget under the pointer has to be the control, not a preview or
    // list row painted over it.
    let top_at = |h: &Harness, pos: Pos2| -> String {
        h.nodes
            .iter()
            .rev()
            .find(|n| n.rect.contains(pos) && n.rect.width() > 0.0 && n.rect.height() > 0.0)
            .map(|n| n.label.clone())
            .unwrap_or_default()
    };
    let vehicles = h.find("Vehicles");
    let over = top_at(&h, vehicles.rect.center());
    assert_eq!(over, "Vehicles", "something covers the kind cell: {over}");
    h.click("Fixed Units");
    let classes = h.app.classes_for_kind(CatalogKind::Fixed);
    let lower = classes
        .iter()
        .copied()
        .find(|c| c.label() == "Artillery")
        .expect("fixed units include artillery");
    let mut combos: Vec<Node> = h
        .nodes
        .iter()
        .filter(|n| n.role == Role::ComboBox && n.rect.left() < panel_right)
        .cloned()
        .collect();
    combos.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
    let over = top_at(&h, combos[0].rect.center());
    assert!(
        over.is_empty() || over == "All types" || over.contains("type"),
        "class combo is covered by {over:?} at {:?}",
        combos[0].rect
    );
    h.click_at(combos[0].rect.center());
    let item = h.find("Artillery");
    h.click_at(item.rect.center());
    assert_eq!(h.app.tpl_class, Some(lower));
}

/// The minimum window used to push the model list under the order tree.
/// Those rows were painted and then could not be selected.
#[test]
fn template_models_stay_selectable_on_a_short_window() {
    let mut h = Harness::new("tplshort");
    h.screen = Vec2::new(1280.0, 800.0);
    h.settle();
    h.tab("Template");
    // Formation has no order tree under the columns any more (it has its own
    // sub-mode), so the list only has to stay above the status bar.
    let tree_top = h.screen.y - shell::STATUS_H;
    let planes = h.find("Planes");
    assert!(
        planes.rect.bottom() < tree_top,
        "kind buttons end at {}, tree starts at {tree_top}",
        planes.rect.bottom()
    );
    let panel_right = planes.rect.left() + 270.0;
    let class_combo = h
        .nodes
        .iter()
        .filter(|n| n.role == Role::ComboBox && n.rect.left() < panel_right)
        .min_by(|a, b| a.rect.left().total_cmp(&b.rect.left()))
        .cloned()
        .expect("class combo");
    assert!(
        class_combo.rect.bottom() < tree_top,
        "type filter ends at {}",
        class_combo.rect.bottom()
    );
    let first = h
        .nodes
        .iter()
        .filter(|n| n.label.starts_with("Model "))
        .min_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .cloned()
        .expect("a model row");
    assert!(
        first.rect.bottom() < tree_top,
        "first model row ends at {} under the order tree",
        first.rect.bottom()
    );
    h.click_at(class_combo.rect.center());
    h.click("Fighter");
    assert_eq!(
        h.app.tpl_class,
        Some(crate::model_spec::ModelClass::Fighter)
    );
    let shown = h.app.displayed_catalog();
    let target = shown
        .iter()
        .find(|u| u.label() != shown[0].label())
        .unwrap();
    let row = h.find(&format!("Model {}", target.label()));
    // A few pixels of movement used to cancel the click on a drag-sensing row.
    let from = Pos2::new(row.rect.left() + 24.0, row.rect.center().y);
    let to = from + Vec2::new(8.0, 0.0);
    h.move_to(from);
    h.step(vec![Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    h.move_to(to);
    h.step(vec![Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.settle();
    let pick = shown
        .iter()
        .position(|u| u.label() == target.label())
        .unwrap();
    assert_eq!(h.app.tpl_add_pick, pick);
}

#[test]
fn template_card_meta_tree_hint_and_selection_grid() {
    let mut h = Harness::new("tplmeta");
    h.tab("Template");
    add_model(&mut h, "F-51D");
    let seat = &h.app.tpl_seats[0];
    let country = country_short(seat.country);
    let country = country
        .split_once(' ')
        .map_or(country.as_str(), |(_, n)| n.trim())
        .to_string();
    let k = seat.orders.len();
    let meta = format!(
        "{country} · {} · {k} {}",
        skill_name(seat.skill),
        if k == 1 { "order" } else { "orders" }
    );
    assert!(h.has("Add to Template"));
    battle(&mut h);
    assert!(h.has(&meta), "{meta:?} in {:?}", h.labels());
    assert!(h.has("UNIT → OnSpawned → orders. ‹ › or drag a chip left and right."));

    // Nothing selected: the inspector is the template settings, including Zone In.
    formation(&mut h);
    h.app.tpl_select = None;
    h.settle();
    assert!(h.has("Placement & Checkzones"), "{:?}", h.labels());
    assert!(
        h.has(&format!("{:.1} km", h.app.tpl_zone_in / 1000.0)),
        "{:?}",
        h.labels()
    );
    assert!(h.app.tpl_zone_in > 1000.0);
    assert!(!h.has("Change Model"));

    // Seat fields: labels in a 96 px column, controls to the right of it.
    battle(&mut h);
    h.click("Unit card 1");
    formation(&mut h);
    assert!(h.has("Change Model"));
    assert!(
        h.has("Placement & Checkzones"),
        "place and spawn stay open while a unit is selected"
    );
    assert!(h.has("Activate or Spawn"));
    let role = h.find("Role").rect;
    let country_label = h.find("Country").rect;
    assert!((role.left() - country_label.left()).abs() < 0.5);
    let role_combo = h
        .nodes
        .iter()
        .find(|n| n.role == Role::ComboBox && (n.rect.center().y - role.center().y).abs() < 8.0)
        .expect("Role combo on the Role row")
        .clone();
    assert!(
        (role_combo.rect.left() - role.left() - FIELD_LABEL_W - 8.0).abs() < 1.0,
        "control column starts after 96 px"
    );
}

#[test]
fn template_remove_order_selects_its_unit() {
    let mut h = Harness::new("tplrmorder");
    h.tab("Template");
    add_model(&mut h, "F-51D");
    battle(&mut h);
    h.click("+ Order ▾");
    h.click("Goto WP");
    h.click("+ Order ▾");
    h.click("AttackArea");
    let before = h.app.tpl_seats[0].orders.len();
    let gi = h.app.tpl_seats[0]
        .orders
        .iter()
        .position(|o| o.kind == OrderKind::GotoWaypoint)
        .unwrap();
    assert!(gi + 1 < before, "an order follows Goto WP");
    let wp = h.app.tpl_seats[0].orders[gi].waypoint.max(1);
    h.click_at(h.find(&format!("{} Goto WP {wp}", gi + 1)).rect.center());
    h.click("Remove order");
    assert_eq!(h.app.tpl_seats[0].orders.len(), before - 1);
    assert!(
        matches!(h.app.tpl_select, Some(TplSelect::Seat(0))),
        "the unit is selected, not a neighbouring order"
    );
    assert!(h.has("SELECTED · UNIT 1"));
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.tpl_seats[0].orders.len(), before);
}

#[test]
fn template_copy_attributes_needs_a_unit_and_undoes() {
    let mut h = Harness::new("tplcopy");
    h.tab("Template");
    add_model(&mut h, "F-51D");
    add_model(&mut h, "Il-10");
    h.app.tpl_select = None;
    h.settle();
    assert!(
        !h.has("Copy attributes to all"),
        "copy belongs to the selected unit"
    );
    assert!(h.has("Placement & Checkzones"));

    h.app.tpl_seats[0].skill = 4;
    h.app.tpl_seats[1].skill = 1;
    battle(&mut h);
    h.click("Unit card 1");
    h.click("Copy attributes to all");
    assert_eq!(h.app.tpl_seats[1].skill, 4);
    assert_eq!(h.app.undo_label(), Some("Copied attributes from F-51D"));
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.tpl_seats[1].skill, 1);
}

#[test]
fn template_unit_menu_duplicates_and_deletes() {
    let mut h = Harness::new("tplmenu");
    h.tab("Template");
    add_model(&mut h, "F-51D");
    battle(&mut h);
    h.click_at_with(
        h.find("Unit card 1").rect.center(),
        PointerButton::Secondary,
    );
    h.click("Duplicate");
    assert_eq!(h.app.tpl_seats.len(), 2);
    assert_eq!(h.app.tpl_seats[1].unit.label(), "F-51D");
    h.click_at_with(
        h.find("Unit card 2").rect.center(),
        PointerButton::Secondary,
    );
    h.click("Delete");
    assert_eq!(h.app.tpl_seats.len(), 1);
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.tpl_seats.len(), 2);
}

// ── Army Generator ────────────────────────────────────────────────────────

/// A Template Builder vehicle group: the input the Army Generator expects.
fn write_ground_template(path: &Path, name: &str) {
    let unit = crate::template::bundled_catalog()
        .into_iter()
        .find(|u| u.kind == CatalogKind::Vehicle)
        .expect("a catalog vehicle");
    let mut seats = Vec::new();
    for _ in 0..3 {
        append_seat(&mut seats, unit.clone(), 4);
    }
    let opts = TemplateOptions {
        name: name.into(),
        seats,
        zone_in: 10_000.0,
        zone_out: 19_000.0,
        ..TemplateOptions::default()
    };
    let root = crate::template::generate_template(&opts).expect("generate ground template");
    std::fs::write(path, serialize_group(&root)).unwrap();
}

#[test]
fn army_add_retype_remove_undo_and_generate() {
    let mut h = Harness::new("army");
    h.tab("Army Generator");
    let (a, b) = (h.out("armor_a.Group"), h.out("armor_b.Group"));
    write_ground_template(&a, "Armor A");
    write_ground_template(&b, "Armor B");
    dialog::answer(vec![a, b]);
    h.click("Add templates…");
    assert_eq!(h.app.recon_slots.len(), 2, "{}", h.status());
    assert!(h.has("ARMY MIX"), "center shows the army mix");

    // Type buttons on card 1 (left panel; the right panel has the import picker).
    let supply = h
        .all("Supply")
        .into_iter()
        .filter(|n| n.role == Role::Button)
        .min_by(|a, b| {
            a.rect
                .left()
                .total_cmp(&b.rect.left())
                .then(a.rect.top().total_cmp(&b.rect.top()))
        })
        .expect("Supply type button");
    h.click_at(supply.rect.center());
    assert!(h.app.recon_slots[0].kind == UnitKind::Supply);

    let remove = h.all("Remove")[0].clone();
    h.click_at(remove.rect.center());
    assert_eq!(h.app.recon_slots.len(), 1);
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.recon_slots.len(), 2);

    let out = h.out("army.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Group");
    assert_group_file(&out);
}

#[test]
fn army_rework_detects_copies() {
    let mut h = Harness::new("rework");
    h.tab("Army Generator");
    h.click("Rework existing");
    assert!(h.app.recon_submode == ReconSubmode::Rework);
    dialog::answer(vec![repo(
        "TemplateExamples/Random_Ground_Units_22of72.Group",
    )]);
    h.click("Add packs…");
    assert!(!h.app.recon_rework.is_empty(), "{}", h.status());
    let detected: usize = h.app.recon_rework.iter().filter_map(|s| s.detected).sum();
    assert_eq!(detected, 72);
    assert!(h.has("ARMY MIX") && h.has("On map"));
    // The same randomizer label in both submodes.
    h.click("Spawn all copies (no randomizer)");
    assert!(h.app.recon_strip_randomizer);
    h.click("Spawn all copies (no randomizer)");
    let out = h.out("rework.Group");
    dialog::answer(vec![out.clone()]);
    h.key_with(Key::G, CTRL);
    assert_group_file(&out);
}

#[test]
fn army_cards_mix_block_import_row_and_settings() {
    let mut h = Harness::new("armylayout");
    h.tab("Army Generator");
    let (a, b) = (h.out("armor_a.Group"), h.out("armor_b.Group"));
    write_ground_template(&a, "Armor A");
    write_ground_template(&b, "Armor B");
    dialog::answer(vec![a, b]);
    h.click("Add templates…");

    // Type buttons are 36 × 28; the import picker is one row of six.
    let kinds = ["Ship", "Armor", "Supply", "Artillery", "Infantry", "Train"];
    for label in kinds {
        let buttons: Vec<Node> = h
            .all(label)
            .into_iter()
            .filter(|n| n.role == Role::Button)
            .collect();
        assert_eq!(buttons.len(), 3, "{label}: two cards and the import picker");
        for n in &buttons {
            assert!(
                (n.rect.width() - 36.0).abs() < 0.5 && (n.rect.height() - 28.0).abs() < 0.5,
                "{label} is {:?}",
                n.rect.size()
            );
        }
    }
    let picker = |h: &Harness, label: &str| {
        h.all(label)
            .into_iter()
            .filter(|n| n.role == Role::Button)
            .max_by(|a, b| a.rect.left().total_cmp(&b.rect.left()))
            .unwrap()
    };
    let top = picker(&h, "Ship").rect.top();
    assert!(
        kinds
            .iter()
            .all(|k| (picker(&h, k).rect.top() - top).abs() < 0.5),
        "one row"
    );
    h.click_at(picker(&h, "Train").rect.center());
    assert!(h.app.recon_import_kind == UnitKind::Train);

    // Card meta line: file and counts, zero counts left out.
    let info = &h.app.recon_slots[0].info;
    assert_eq!(info.ship_count + info.train_count + info.block_count, 0);
    assert!(
        h.has(&format!("armor_a.Group · {} vehicles", info.vehicle_count)),
        "{:?}",
        h.labels()
    );
    assert!(h.has("Zone In checkzones"));
    assert!(
        !h.labels()
            .iter()
            .any(|l| l.contains("confirm the group is valid"))
    );

    // ARMY MIX holds every count control, above the parking grid.
    let grid = h.find_prefix("PARKING GRID").rect;
    let mix = h.find("ARMY MIX").rect;
    assert!(mix.bottom() < grid.top(), "ARMY MIX sits above the grid");
    let ratio = h.find("Activate ratio").rect;
    let total = h.find("Total copies").rect;
    let influence = h.find("Influence").rect;
    for (name, r) in [("ratio", ratio), ("total", total), ("influence", influence)] {
        assert!(
            r.top() > mix.top() && r.bottom() < grid.top(),
            "{name} is inside the mix block"
        );
    }

    // Activate ratio shows a percent value.
    assert!(h.has("Activate ratio"));
    assert!(
        h.has(&format!("{}%", h.app.recon_percent)),
        "{:?}",
        h.labels()
    );

    // Timing stays visible with spawn-all on; its sliders are disabled.
    h.click("Timing");
    h.click("Spawn all copies (no randomizer)");
    assert!(h.app.recon_strip_randomizer);
    assert!(h.has(&format!(
        "Start {} s · {} ms apart",
        h.app.recon_start_delay_s, h.app.recon_group_delay_ms
    )));
    assert!(h.has("Timing applies only with the randomizer."));
    let timing = h.find("Timing").rect;
    let sliders: Vec<Node> = h
        .nodes
        .iter()
        .filter(|n| {
            n.role == Role::Slider
                && n.rect.top() > timing.top()
                && n.rect.left() >= timing.left() - 20.0
        })
        .cloned()
        .collect();
    assert_eq!(sliders.len(), 2, "start delay and group delay");
    assert!(sliders.iter().all(|n| n.disabled));
}

#[test]
fn recon_counts_line_omits_zero_counts() {
    let info = |vehicle_count, ship_count, train_count, block_count| UnitPlanInfo {
        name: String::new(),
        vehicle_count,
        ship_count,
        train_count,
        block_count,
        checkzones: Vec::new(),
        suggested_triggers: Vec::new(),
        restore_starts: Vec::new(),
        weapon_range_m: None,
        route: None,
        wp_ahead: Vec::new(),
    };
    assert_eq!(recon_counts_line(&info(6, 0, 0, 0)), "6 vehicles");
    assert_eq!(
        recon_counts_line(&info(3, 0, 1, 2)),
        "2 vehicles, 1 train, 2 blocks"
    );
    assert_eq!(recon_counts_line(&info(1, 0, 1, 0)), "1 train");
    assert_eq!(recon_counts_line(&info(2, 2, 0, 1)), "2 ships, 1 block");
    assert_eq!(recon_counts_line(&info(0, 0, 0, 0)), "no units");
}

// ── Fighter Pack ──────────────────────────────────────────────────────────

#[test]
fn fighter_types_reset_confirm_and_generate() {
    let mut h = Harness::new("fighter");
    h.tab("Fighter Pack");
    let yak = AIRCRAFT_TYPES
        .iter()
        .position(|a| a.label == "Yak-9P")
        .unwrap();
    assert!(!h.app.type_enabled[yak]);
    h.click("Yak-9P");
    assert!(h.app.type_enabled[yak]);
    assert!(
        h.has("3 of Group 1 flights") || h.has("GROUP 1 · FLIGHTS"),
        "preview renders"
    );

    h.click("Reset");
    assert!(h.app.confirm == Some(Confirm::ResetFighter));
    let dialog_reset = h
        .all("Reset")
        .into_iter()
        .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .unwrap();
    h.click_at(dialog_reset.rect.center());
    assert!(!h.app.type_enabled[yak], "Reset restores the default types");

    let out = h.out("fighter.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Fighter Pack");
    assert_group_file(&out);
}

#[test]
fn fighter_steps_change_flights_and_altitude() {
    let mut h = Harness::new("fightersteps");
    h.tab("Fighter Pack");
    let flights = h.app.flight_count;
    let in_flight = h.app.max_in_flight;
    let low = h.app.altitude_min;
    let high = h.app.altitude_max;
    let between = |h: &Harness, mark: &str, above: f32, below: f32| {
        h.all(mark)
            .into_iter()
            .find(|n| n.rect.top() >= above - 2.0 && n.rect.top() < below)
            .unwrap_or_else(|| panic!("{mark} between {above} and {below}"))
    };
    let flights_bottom = h.find("Flights").rect.bottom();
    let in_flight_top = h.find("Max in a flight").rect.top();
    let in_flight_bottom = h.find("Max in a flight").rect.bottom();
    let country_top = h.find("COUNTRY").rect.top();
    h.click_at(
        between(&h, "+", flights_bottom, in_flight_top)
            .rect
            .center(),
    );
    assert_eq!(h.app.flight_count, flights + 1);
    h.click_at(
        between(&h, "+", in_flight_bottom, country_top)
            .rect
            .center(),
    );
    assert_eq!(h.app.max_in_flight, in_flight + 1);
    let on_row = |h: &Harness, mark: &str, y: f32| {
        h.all(mark)
            .into_iter()
            .find(|n| (n.rect.center().y - y).abs() < 16.0)
            .unwrap_or_else(|| panic!("{mark} on the row at {y}"))
    };
    let min_y = h.find("Min").rect.center().y;
    let max_y = h.find("Max").rect.center().y;
    h.click_at(on_row(&h, "+", min_y).rect.center());
    h.click_at(on_row(&h, "+", max_y).rect.center());
    assert!((h.app.altitude_min - (low + 100.0)).abs() < 0.1);
    assert!((h.app.altitude_max - (high + 100.0)).abs() < 0.1);
    h.click_at(
        between(&h, "-", flights_bottom, in_flight_top)
            .rect
            .center(),
    );
    assert_eq!(h.app.flight_count, flights);
}

#[test]
fn fighter_preview_sentence_table_and_empty_state() {
    let mut h = Harness::new("fighter_preview");
    h.tab("Fighter Pack");
    h.app.linked_groups = 3;
    h.app.flight_count = 3;
    h.app.max_in_flight = 4;
    h.settle();
    assert!(
        h.has("Group logic is built in. 3 linked groups, chained through NodeGates, parked on a 10 km grid from 40000, 40000."),
        "{:?}",
        h.labels()
    );
    // Flights 4/3/2: colour + number, roles counted from the preview seats.
    for name in ["Red 11", "Blue 21", "Yellow 31"] {
        assert!(h.has(name), "flight {name}: {:?}", h.labels());
    }
    assert!(h.has("2 AttackArea · 2 Cover"));
    assert!(h.has("2 AttackArea · 1 Cover"));
    assert!(h.has("AttackArea + Cover"));
    // The 4-ship shows its low and high elements, the 2-ship one altitude.
    let flights = crate::flights::preview_flights(&h.app.fighter_flight_config());
    let (low, high) = GroupGeneratorApp::flight_element_altitudes(&flights[0].seats);
    let high = high.expect("a complete 4-ship has a high pair");
    // Both elements are editable fields, low then high.
    for alt in [low, high] {
        assert!(h.has(&format!("{alt:.0} m")), "{alt} in {:?}", h.labels());
    }
    assert_eq!(
        GroupGeneratorApp::flight_element_altitudes(&flights[2].seats).1,
        None
    );
    assert!(h.has("Group 3 · 9 aircraft"));

    h.app.linked_groups = 1;
    h.app.custom_path = Some(PathBuf::from("My_Pack.Group"));
    h.settle();
    assert!(
        h.has("Group logic from My_Pack.Group. One group, parked at 40000, 40000."),
        "{:?}",
        h.labels()
    );
    h.app.custom_path = None;

    // No types: an empty state instead of the fallback type, and Generate is off.
    h.app.type_enabled.iter_mut().for_each(|e| *e = false);
    h.settle();
    assert!(h.has("Select at least one aircraft type to preview the pack."));
    assert!(!h.has("GROUP 1 · FLIGHTS"));
    assert!(!h.has("Red 11"));
    assert!(h.find("Export Fighter Pack").disabled);
}

#[test]
fn fighter_flight_names_stay_unique_up_to_ten_flights() {
    let names: Vec<String> = (0..10)
        .map(|f| crate::aircraft::plane_display_name(f, 0))
        .collect();
    let unique: std::collections::HashSet<&String> = names.iter().collect();
    assert_eq!(unique.len(), names.len(), "{names:?}");
    assert_eq!(names[0], "Red 11");
    assert_eq!(names[6], "Red 71", "the colour list wraps after six");
}

#[test]
fn fighter_role_and_altitude_text() {
    assert_eq!(
        GroupGeneratorApp::flight_role_text(&[(1.0, true)]),
        "AttackArea"
    );
    assert_eq!(
        GroupGeneratorApp::flight_role_text(&[(1.0, true), (1.0, false)]),
        "AttackArea + Cover"
    );
    assert_eq!(
        GroupGeneratorApp::flight_role_text(&[
            (1.0, true),
            (1.0, false),
            (3.0, true),
            (3.0, false)
        ]),
        "2 AttackArea · 2 Cover"
    );
    assert_eq!(
        GroupGeneratorApp::altitude_text(1800.0, Some(3800.0)),
        "1 800 / 3 800 m"
    );
    assert_eq!(GroupGeneratorApp::altitude_text(5200.0, None), "5 200 m");
    assert_eq!(group_digits(227_880.4), "227 880");
    assert_eq!(group_digits(950.0), "950");
    assert_eq!(group_digits(-1234.0), "-1 234");
}

#[test]
fn fighter_nodegate_links_never_end_a_row() {
    for groups in 1..=10 {
        let mut w = 130.0;
        while w < 1400.0 {
            let rows = GroupGeneratorApp::pack_card_rows(groups, w);
            let mut next = 0;
            for (r, row) in rows.iter().enumerate() {
                assert_eq!(row.start, next, "rows are contiguous");
                assert!(!row.is_empty());
                next = row.end;
                // A row is its cards plus the link in front of each card after group 1,
                // so every link sits directly before a card on the same row.
                let n = row.len() as f32;
                let links = if r == 0 { n - 1.0 } else { n };
                let row_w = n * PACK_CARD_W + links * PACK_LINK_W;
                assert!(
                    row_w <= w || row.len() == 1,
                    "{groups} groups at {w} px: row {r} is {row_w} px"
                );
            }
            assert_eq!(next, groups);
            w += 37.0;
        }
    }
    // Ten groups render as cards, each inside the window.
    let mut h = Harness::new("fighter_cards");
    h.tab("Fighter Pack");
    h.app.linked_groups = 10;
    h.settle();
    for g in 1..=10 {
        let card = h.find_prefix(&format!("Group {g} · "));
        assert!(
            card.rect.right() <= SCREEN.x,
            "Group {g} card off screen: {:?}",
            card.rect
        );
    }
}

#[test]
fn fighter_altitude_strip_skips_crowded_labels_but_every_tick_hovers() {
    // Skipping: a label that would touch the last drawn one is left out.
    let shown = strip_labels_shown(&[0.0, 20.0, 45.0, 100.0], &[40.0, 40.0, 40.0, 40.0], 6.0);
    assert_eq!(shown, vec![true, false, false, true]);
    let shown = strip_labels_shown(&[100.0, 0.0], &[40.0, 40.0], 6.0);
    assert_eq!(
        shown,
        vec![true, true],
        "order follows position, not flight number"
    );

    let mut h = Harness::new("fighter_strip");
    h.tab("Fighter Pack");
    h.app.flight_count = 10;
    h.settle();
    let ticks: Vec<Node> = h
        .nodes
        .iter()
        .filter(|n| n.label.starts_with("Altitude tick "))
        .cloned()
        .collect();
    assert_eq!(ticks.len(), 10, "one tick per flight: {:?}", h.labels());
    // Hovering a tick names its flight (whether or not its label was drawn).
    let tick = h.find("Altitude tick Green 11");
    h.move_to(tick.rect.center());
    for _ in 0..40 {
        h.step(Vec::new());
    }
    assert!(
        h.nodes.iter().any(|n| n.label.starts_with("Green 11 · ")),
        "hover names the flight: {:?}",
        h.labels()
    );
}

// ── Exclusive Activation ──────────────────────────────────────────────────

#[test]
fn exclusive_plans_select_remove_undo_and_generate() {
    let mut h = Harness::new("exclusive");
    h.tab("Exclusive Activation");
    dialog::answer(vec![repo(
        "TemplateExamples/Exclusive_Activation_6plan.Group",
    )]);
    h.click("Add templates…");
    assert_eq!(h.app.bomber_slots.len(), 6, "{}", h.status());
    h.click("Plan card 3");
    assert_eq!(h.app.bomber_selected, Some(2));
    h.click("Sequence 5");
    assert_eq!(h.app.bomber_selected, Some(4));
    h.click("Remove");
    assert_eq!(h.app.bomber_slots.len(), 5);
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.bomber_slots.len(), 6);
    let out = h.out("exclusive.Group");
    dialog::answer(vec![out.clone()]);
    h.key_with(Key::G, CTRL);
    assert_group_file(&out);
}

#[test]
fn exclusive_header_tags_kicker_and_idle_problem() {
    let mut h = Harness::new("exclusive_tags");
    h.tab("Exclusive Activation");
    assert!(
        !h.labels().iter().any(|l| l.starts_with("Editing")),
        "no pack loaded yet"
    );
    dialog::answer(vec![repo(
        "TemplateExamples/Exclusive_Activation_6plan.Group",
    )]);
    h.click("Add templates…");
    assert!(
        h.has("Editing Exclusive_Activation_6plan"),
        "{:?}",
        h.labels()
    );
    assert!(h.has("Plan 1"), "kicker in sentence case");
    assert!(!h.has("PLAN 1"));

    // Plan 2 loses its end timer, then its checkzones: tags and the idle status follow.
    h.app.bomber_slots[1].selected_completion = None;
    h.app.status = Status::Idle;
    h.settle();
    assert_eq!(
        plan_tags(&h.app.bomber_slots[1]),
        vec![("⚠ End timer", false)]
    );
    assert!(h.has("Plan 2 has no end timer"), "{:?}", h.labels());
    h.app.bomber_slots[1].selected_triggers.clear();
    h.settle();
    assert_eq!(
        plan_tags(&h.app.bomber_slots[1]),
        vec![("⚠ Checkzone", false), ("⚠ End timer", false)]
    );
    assert!(h.has("Plan 2 has no start checkzone"));
    assert!(h.find("Export Exclusive Pack").disabled);

    // A plan with a wiring warning is not Ready.
    let mut warned = h.app.bomber_slots[0].clone();
    let zone = warned.selected_triggers[0];
    warned
        .info
        .trigger_warnings
        .insert(zone, "zone is not Closer".into());
    assert_eq!(plan_tags(&warned), vec![("⚠ Check", false)]);

    // A long name truncates and leaves room for the tag.
    let long = "Very long plan name ".repeat(12);
    h.app.bomber_slots[0].info.name = long.clone();
    h.settle();
    let card = h.find("Plan card 1");
    let title = h.find(&format!("1 · {long}"));
    assert!(
        title.rect.right() + 30.0 < card.rect.right(),
        "title {:?} leaves no room in {:?}",
        title.rect,
        card.rect
    );
}

#[test]
fn exclusive_editing_clears_on_generate_and_when_emptied() {
    let mut h = Harness::new("exclusive_editing");
    h.tab("Exclusive Activation");
    dialog::answer(vec![repo(
        "TemplateExamples/Exclusive_Activation_6plan.Group",
    )]);
    h.click("Add templates…");
    assert!(h.has("Editing Exclusive_Activation_6plan"));
    let out = h.out("exclusive.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Exclusive Pack");
    assert_group_file(&out);
    assert!(h.app.bomber_loaded_path.is_none());
    assert!(!h.has("Editing Exclusive_Activation_6plan"));

    dialog::answer(vec![repo(
        "TemplateExamples/Exclusive_Activation_6plan.Group",
    )]);
    h.click("Add templates…");
    h.app
        .bomber_slots
        .retain(|s| s.path != repo("TemplateExamples/Exclusive_Activation_6plan.Group"));
    h.settle();
    assert!(
        !h.labels().iter().any(|l| l.starts_with("Editing")),
        "no plans from the pack, no Editing"
    );
}

// ── Airfield ──────────────────────────────────────────────────────────────

#[test]
fn map_imports_landscape_and_harvested_airfields() {
    let mut h = Harness::new("provisions");
    let template = PathBuf::from(&h.app.map_template_dir);
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&template).unwrap();
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(
        template.join("landscape_Korea_Cities.Group"),
        tiny_named_group("CitiesProvision"),
    )
    .unwrap();
    std::fs::write(
        db.join("catalog.Group"),
        tiny_named_group("NotAnAirfieldCatalog"),
    )
    .unwrap();
    std::fs::write(db.join("Yonpo_502.Group"), tiny_named_group("YonpoField")).unwrap();
    h.app.custom_front_xz = vec![(100_000.0, 0.0), (100_000.0, 499_200.0)];

    h.tab("Map");
    let tab = h.find_prefix("References");
    h.click_at(tab.rect.center());
    assert!(
        h.has("landscape_Korea_Cities"),
        "landscape group is listed: {:?}",
        h.labels()
    );
    assert!(
        !h.has("Yonpo_502"),
        "a harvested airfield is not an automatic map group: {:?}",
        h.labels()
    );
    assert!(
        !h.has("NotAnAirfieldCatalog"),
        "the catalog is not an airfield"
    );
    assert!(h.has("TEMPLATE FOLDER"));
    assert!(
        h.has("1 airfield(s) from the Airfield tab are placed on this base map. 0 sit outside this area and are left out."),
        "{:?}",
        h.labels()
    );

    let out = h.out("provisioned.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Base Map");
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("CitiesProvision"), "{text}");
    assert_eq!(
        text.matches("YonpoField").count(),
        1,
        "the airfield list places Yonpo once"
    );
    assert!(!text.contains("NotAnAirfieldCatalog"), "{text}");
}

#[test]
fn map_export_places_only_airfields_kept_on_the_airfield_tab() {
    let mut h = Harness::new("airfield_export_owner");
    let template = PathBuf::from(&h.app.map_template_dir);
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&template).unwrap();
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(
        template.join("landscape_Korea_Cities.Group"),
        tiny_named_group("CitiesProvision"),
    )
    .unwrap();
    let suwon = tiny_airfield_at("Suwon", "150000.000", "150000.000", "502");
    std::fs::write(db.join("Suwon_502.Group"), &suwon).unwrap();
    let extra = crate::parser::parse_il2_document(&tiny_airfield_at(
        "ExtraField",
        "151000.000",
        "151000.000",
        "502",
    ))
    .unwrap();
    let copy = crate::parser::parse_il2_document(&suwon).unwrap();
    h.app.map_refs.push(crate::frontlines::MapRefGroup {
        path: PathBuf::from("loaded-suwon.Group"),
        entity: copy,
    });
    h.app.map_refs.push(crate::frontlines::MapRefGroup {
        path: PathBuf::from("loaded-extra.Group"),
        entity: extra,
    });
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(140_000.0, 140_000.0, 160_000.0, 160_000.0);
    h.app.custom_front_xz = vec![(148_000.0, 0.0), (148_000.0, 499_200.0)];

    h.tab("Map");
    let out = h.out("once.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Base Map");
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("CitiesProvision"), "{text}");
    assert_eq!(text.matches("Name = \"Suwon\";").count(), 2, "{text}");
    assert!(
        !text.contains("ExtraField"),
        "an airfield that is only a map reference is left out"
    );

    h.tab("Airfield");
    let right = |node: &Node| in_airbase_list(node);
    let removes: Vec<_> = h.all("Remove").into_iter().filter(&right).collect();
    let suwon_row = h
        .all("Suwon")
        .into_iter()
        .filter(&right)
        .min_by(|a, b| {
            let nearest = |row: &Node| {
                removes
                    .iter()
                    .map(|n| (n.rect.center().y - row.rect.center().y).abs())
                    .fold(f32::MAX, f32::min)
            };
            nearest(a).total_cmp(&nearest(b))
        })
        .expect("Suwon row");
    let remove = removes
        .iter()
        .min_by(|a, b| {
            (a.rect.center().y - suwon_row.rect.center().y)
                .abs()
                .total_cmp(&(b.rect.center().y - suwon_row.rect.center().y).abs())
        })
        .expect("Remove");
    h.click_at(remove.rect.center());
    h.tab("Map");
    let out = h.out("removed.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Base Map");
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("CitiesProvision"), "{text}");
    assert!(
        !text.contains("Suwon"),
        "removing the airfield on the Airfield tab leaves it out of the base map"
    );
    assert!(!text.contains("ExtraField"));
}

#[test]
fn airfield_scramble_has_its_own_page_shows_on_activation_and_reaches_the_base_map() {
    let kimpo = std::fs::read_to_string(format!(
        "{}/assets/airfields/K-14_Kimpo_AF_601.Group",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let setup = |h: &mut Harness| {
        let template = PathBuf::from(&h.app.map_template_dir);
        let db = PathBuf::from(&h.app.harvest_db_dir);
        std::fs::create_dir_all(&template).unwrap();
        std::fs::create_dir_all(&db).unwrap();
        std::fs::write(
            template.join("landscape_Korea_Cities.Group"),
            tiny_named_group("CitiesProvision"),
        )
        .unwrap();
        std::fs::write(db.join("K-14_Kimpo_AF_601.Group"), &kimpo).unwrap();
        h.app.front_aabb =
            crate::mapclip::WorldAabb::from_corners(95_000.0, 255_000.0, 118_000.0, 285_000.0);
        // Front north of Kimpo: the field is on the NATO side.
        h.app.custom_front_xz = vec![(125_000.0, 0.0), (125_000.0, 499_200.0)];
    };
    let slot = |h: &Harness| {
        h.app
            .airbases
            .iter()
            .find(|s| s.path.to_string_lossy().contains("Kimpo"))
            .expect("Kimpo slot")
            .scramble
            .clone()
    };
    let mut h = Harness::new("scramble_page");
    setup(&mut h);
    h.tab("Airfield");
    assert!(
        !h.has("Scramble from this airfield"),
        "Airbases no longer carries the scramble settings"
    );
    h.click("Scramble");
    assert!(h.app.airfield_view == AirfieldView::Scramble);
    for label in [
        "SCRAMBLE AIRFIELDS",
        "AIRCRAFT POOL",
        "HOW MANY",
        "Scramble from this airfield",
    ] {
        assert!(h.has(label), "{label}: {:?}", h.labels());
    }
    assert!(!slot(&h).enabled, "off until asked for");
    assert_eq!(
        slot(&h).types[0].id,
        "f86a5",
        "a NATO field rolls NATO fighters"
    );
    h.click("Scramble from this airfield");
    assert!(slot(&h).enabled);
    assert!(h.has("Climb out past the runway end"), "{:?}", h.labels());
    // Add the F-51D to the pool.
    h.click("F-51D Mustang");
    assert!(slot(&h).types.iter().any(|t| t.id == "f51d"));
    let mut problems = layout_problems(&h, "Airfields › Scramble", 300.0, 330.0);

    // Activation › Scramble lists it and holds the shared cap.
    h.click("Activation › Scramble ›");
    assert!(h.app.air_view == AirView::Scramble, "{:?}", h.labels());
    assert!(h.has("Server load"), "{:?}", h.labels());
    assert!(h.has("K-14 Kimpo AF"), "{:?}", h.labels());
    assert!(h.has("NATO in the air together"), "{:?}", h.labels());
    problems.extend(layout_problems(&h, "Activation › Scramble", 290.0, 290.0));
    assert!(problems.is_empty(), "{}", problems.join("\n"));

    h.tab("Map");
    let out = h.out("scramble.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Base Map");
    let text = std::fs::read_to_string(&out).unwrap_or_else(|_| panic!("{}", h.status()));
    assert!(
        text.contains("Name = \"Scramble alert zone\";"),
        "{}",
        h.status()
    );
    assert!(text.contains("Name = \"Scramble ramp 1 F-51D 1\";"));
    assert!(
        text.contains("Name = \"Scramble NATO Gate 1\";"),
        "no Air Tasking: scrambles get their own Active at once pool"
    );
    let written = crate::parser::parse_il2_document(&text).unwrap();
    let cfg = crate::scramble::read_scramble(&written).expect("scramble read back");
    assert_eq!(cfg, slot(&h));

    // A fresh session loading that base map gets the scramble back.
    let mut h2 = Harness::new("scramble_load");
    setup(&mut h2);
    h2.tab("Map");
    h2.click("Load base map…");
    dialog::answer(vec![out]);
    if h2.app.confirm.is_some() {
        let confirm = h2
            .all("Load…")
            .into_iter()
            .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
            .unwrap();
        h2.click_at(confirm.rect.center());
    }
    assert!(
        h2.status().contains("1 airfield scramble"),
        "{}",
        h2.status()
    );
    assert_eq!(slot(&h2), cfg);
}

#[test]
fn a_dprk_field_harvested_with_us_objects_turns_soviet_in_the_base_map() {
    // The game's Yangsu-ri harvest: the airfield is DPRK (503) but every
    // truck, bomb rack and fuel stack is a US object with Country 601.
    let us = std::fs::read_to_string(format!(
        "{}/assets/airfields/K-49_Yangsu-ri_AF_601.Group",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let mut root = crate::parser::parse_il2_document(&us).unwrap();
    root.for_each_mut(&mut |e| {
        if e.block_type == "Airfield" {
            e.set_property("Country", "503");
        }
    });
    let harvested = crate::serialize::serialize_group(&root);
    assert!(crate::field_convert::wrong_side_objects(&root, false) > 100);
    let mut h = Harness::new("field_convert");
    let template = PathBuf::from(&h.app.map_template_dir);
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&template).unwrap();
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(
        template.join("landscape_Korea_Cities.Group"),
        tiny_named_group("CitiesProvision"),
    )
    .unwrap();
    std::fs::write(db.join("K-49_Yangsu-ri_AF_503.Group"), harvested).unwrap();
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(90_000.0, 300_000.0, 115_000.0, 330_000.0);
    // Front south of Yangsu-ri: the field is on the DPRK side.
    h.app.custom_front_xz = vec![(80_000.0, 0.0), (80_000.0, 499_200.0)];
    h.tab("Airfield");
    let i = h
        .app
        .airbases
        .iter()
        .position(|s| s.path.to_string_lossy().contains("Yangsu"))
        .expect("Yangsu-ri slot");
    h.app.show_airbase(i);
    h.settle();
    assert!(
        h.labels()
            .iter()
            .any(|l| l.contains("They become DPRK objects with Soviet models")),
        "{:?}",
        h.labels()
    );
    h.tab("Map");
    let out = h.out("converted.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Base Map");
    let text = std::fs::read_to_string(&out).unwrap_or_else(|_| panic!("{}", h.status()));
    let written = crate::parser::parse_il2_document(&text).unwrap();
    let mut us_objects = 0;
    let mut dprk_objects = 0;
    written.for_each(&mut |e| {
        if e.block_type == "Plane" {
            return;
        }
        match e.property("Country").and_then(|c| c.parse::<i32>().ok()) {
            Some(601) => us_objects += 1,
            Some(503) => dprk_objects += 1,
            _ => {}
        }
    });
    assert_eq!(us_objects, 0, "{}", h.status());
    assert!(dprk_objects > 100);
    assert!(!text.contains("static_car_gmccckw"));
    assert!(!text.contains("static_munition_us_"));
    assert!(text.contains("static_car_gaz63"));
}

/// The guard tests' rules on a page with content: controls stay inside the
/// side panels, targets are at least 28 px, button labels stay on one line.
fn layout_problems(h: &Harness, tab: &str, left_w: f32, right_w: f32) -> Vec<String> {
    let mut out = Vec::new();
    let left = (shell::RAIL_W, shell::RAIL_W + left_w);
    let right = (SCREEN.x - right_w, SCREEN.x);
    for n in &h.nodes {
        if n.rect.width() <= 0.0 || n.rect.top() < shell::HEADER_H {
            continue;
        }
        let control = matches!(
            n.role,
            Role::Button
                | Role::CheckBox
                | Role::ComboBox
                | Role::Slider
                | Role::SpinButton
                | Role::TextInput
        );
        let x = n.rect.left();
        let inside = |(a, b): (f32, f32)| x >= a - 0.5 && x < b;
        if control && inside(left) && n.rect.right() > left.1 + 0.5 {
            out.push(format!(
                "{tab} left: {:?} ends at {}",
                n.label,
                n.rect.right()
            ));
        }
        if control && right_w > 0.0 && inside(right) && n.rect.right() > right.1 + 0.5 {
            out.push(format!(
                "{tab} right: {:?} ends at {}",
                n.label,
                n.rect.right()
            ));
        }
        let target = matches!(
            n.role,
            Role::Button | Role::CheckBox | Role::ComboBox | Role::Slider | Role::SpinButton
        );
        if target && !n.disabled && n.rect.height() < 27.5 {
            out.push(format!(
                "{tab}: {:?} {:?} {}px",
                n.label,
                n.role,
                n.rect.height()
            ));
        }
    }
    collect_tall_buttons(h, tab, &mut out);
    out
}

fn tiny_airfield_at(name: &str, x: &str, z: &str, country: &str) -> String {
    let mut root = crate::ast::Il2Entity::new("Group");
    root.set_name(name);
    root.index = Some(1);
    root.set_property("Index", "1");
    root.set_property("Desc", "\"\"");
    let mut field = crate::ast::Il2Entity::new("Airfield");
    field.set_name(name);
    field.index = Some(2);
    field.set_property("Index", "2");
    field.set_property("XPos", x);
    field.set_property("YPos", "0.000");
    field.set_property("ZPos", z);
    field.set_property("Country", country);
    root.children.push(field);
    crate::serialize::serialize_group(&root)
}

#[test]
fn airfield_lists_each_harvested_airbase() {
    let mut h = Harness::new("airbases");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(
        db.join("Suwon_601.Group"),
        tiny_named_group_at("Suwon", "140000.000", "150000.000"),
    )
    .unwrap();
    std::fs::write(
        db.join("Yonpo_502.Group"),
        tiny_named_group_at("Yonpo", "160000.000", "150000.000"),
    )
    .unwrap();
    h.app.custom_front_xz = vec![(148_000.0, 0.0), (148_000.0, 499_200.0)];
    h.tab("Airfield");
    assert!(h.has("AIRBASES"));
    assert!(h.has("Suwon"), "{:?}", h.labels());
    assert!(h.has("Yonpo"));
    h.click("Add aircraft");
    h.settle();
    assert!(
        h.has("Suwon · 1"),
        "the selected airbase keeps the aircraft"
    );
    h.click("Yonpo");
    assert!(h.has("Yonpo"), "{:?}", h.labels());
    assert!(!h.app.field_spawn_nato, "Yonpo is a DPRK field");
    assert!(
        h.app.field_planes.is_empty(),
        "Yonpo starts with no aircraft"
    );
    let suwon = h
        .app
        .airbases
        .iter()
        .find(|s| s.info.name == "Suwon")
        .expect("Suwon slot");
    assert_eq!(suwon.planes.len(), 1);
    assert!(suwon.nato);
}

#[test]
fn airbases_in_the_map_area_mark_missing_data() {
    let mut h = Harness::new("airbase_area");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(db.join("Suwon_502.Group"), tiny_named_group("Suwon")).unwrap();
    std::fs::write(
        db.join("Kimpo_601.Group"),
        tiny_named_group_at("Kimpo", "142000.000", "150000.000"),
    )
    .unwrap();
    std::fs::write(
        db.join("Yonpo_502.Group"),
        tiny_named_group_at("Yonpo", "200000.000", "20000.000"),
    )
    .unwrap();
    std::fs::write(
        db.join("Justout_502.Group"),
        tiny_named_group_at("Justout", "165000.000", "150000.000"),
    )
    .unwrap();
    let mut catalog = crate::ast::Il2Entity::new("Group");
    catalog.set_name("AirfieldDB");
    let mut missing = crate::ast::Il2Entity::new("AirfieldRecord");
    missing.set_name("Wonsan");
    missing.set_property("File", "\"Wonsan_502.Group\"");
    missing.set_property("XPos", "155000.000");
    missing.set_property("ZPos", "155000.000");
    missing.set_property("TaxiNodes", "0");
    catalog.children.push(missing);
    std::fs::write(
        db.join("catalog.Group"),
        crate::serialize::serialize_group(&catalog),
    )
    .unwrap();
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(140_000.0, 140_000.0, 160_000.0, 160_000.0);
    h.app.custom_front_xz = vec![(148_000.0, 0.0), (148_000.0, 499_200.0)];
    h.tab("Airfield");
    assert!(h.has("IN THE AREA"), "{:?}", h.labels());
    assert!(!h.has("OUTSIDE THE AREA"), "{:?}", h.labels());
    let row = |label: &str| {
        let mut hits: Vec<_> = h
            .all(label)
            .into_iter()
            .filter(|node| in_airbase_list(node))
            .collect();
        assert!(!hits.is_empty(), "no {label} in the airbases list");
        hits.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        hits.remove(0)
    };
    let notice_under = |row: &Node| {
        h.all("Data required").iter().any(|node| {
            in_airbase_list(node)
                && node.rect.top() >= row.rect.bottom() - 2.0
                && node.rect.top() < row.rect.bottom() + 30.0
        })
    };
    let dprk = row("DPRK");
    let nato = row("NATO");
    let suwon = row("Suwon");
    let wonsan = row("Wonsan");
    let kimpo = row("Kimpo");
    assert!(dprk.rect.bottom() <= suwon.rect.top() + 1.0);
    assert!(suwon.rect.bottom() <= wonsan.rect.top() + 1.0);
    assert!(wonsan.rect.bottom() <= nato.rect.top() + 1.0);
    assert!(nato.rect.bottom() <= kimpo.rect.top() + 1.0);
    assert!(notice_under(&suwon), "Suwon has no runway group");
    assert!(notice_under(&wonsan), "Wonsan has no harvested file");
    assert!(notice_under(&kimpo), "Kimpo has no runway group");
    assert!(!h.has("Yonpo"), "Yonpo is outside the map area");
    let justout = h
        .app
        .airbases
        .iter()
        .find(|slot| slot.info.name == "Justout")
        .expect("Justout was scanned");
    assert!(
        !h.app.airbase_in_play(justout),
        "a field 5 km outside the box stays off the list"
    );
}

#[test]
fn preloaded_airbase_can_be_removed_restored_and_added() {
    let mut h = Harness::new("airbase_remove");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    let suwon_path = db.join("Suwon_502.Group");
    std::fs::write(
        &suwon_path,
        tiny_named_group_at("Suwon", "150000.000", "150000.000"),
    )
    .unwrap();
    std::fs::write(
        db.join("Yonpo_601.Group"),
        tiny_named_group_at("Yonpo", "142000.000", "150000.000"),
    )
    .unwrap();
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(140_000.0, 140_000.0, 160_000.0, 160_000.0);
    h.app.custom_front_xz = vec![(148_000.0, 0.0), (148_000.0, 499_200.0)];
    h.tab("Harvester");
    assert!(h.has("Restore preloaded"));
    assert!(h.has("Add airbase…"));
    h.click("Airbases");
    let right = |node: &Node| in_airbase_list(node);
    let removes: Vec<_> = h.all("Remove").into_iter().filter(right).collect();
    let suwon = h
        .all("Suwon")
        .into_iter()
        .filter(right)
        .min_by(|a, b| {
            let da = removes
                .iter()
                .map(|n| (n.rect.center().y - a.rect.center().y).abs())
                .fold(f32::MAX, f32::min);
            let db = removes
                .iter()
                .map(|n| (n.rect.center().y - b.rect.center().y).abs())
                .fold(f32::MAX, f32::min);
            da.total_cmp(&db)
        })
        .expect("Suwon row");
    let remove = removes
        .iter()
        .min_by(|a, b| {
            (a.rect.center().y - suwon.rect.center().y)
                .abs()
                .total_cmp(&(b.rect.center().y - suwon.rect.center().y).abs())
        })
        .cloned()
        .expect("Remove beside Suwon");
    assert!(
        (remove.rect.center().y - suwon.rect.center().y).abs() < 20.0,
        "remove {:?} suwon {:?}",
        remove.rect,
        suwon.rect
    );
    h.click_at(remove.rect.center());
    assert!(!h.has("Suwon"), "{:?}", h.labels());
    assert!(h.has("Yonpo"));
    assert!(
        suwon_path.is_file(),
        "remove leaves the harvest file on disk"
    );
    h.click("Harvester");
    h.click("Restore preloaded");
    h.click("Airbases");
    assert!(h.has("Suwon"), "{:?}", h.labels());
    let extra = std::env::temp_dir().join(format!("il2_add_airbase_{}.Group", std::process::id()));
    std::fs::write(
        &extra,
        tiny_named_group_at("Kimpo", "142000.000", "151000.000"),
    )
    .unwrap();
    dialog::answer(vec![extra.clone()]);
    h.click("Harvester");
    h.click("Add airbase…");
    assert!(h.has("Kimpo"), "{:?}", h.labels());
    let _ = std::fs::remove_file(&extra);
}

#[test]
fn two_country_files_keep_the_side_that_holds_the_field() {
    let mut h = Harness::new("airbase_dup");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    let write_field = |country: i32| {
        let mut root = crate::ast::Il2Entity::new("Group");
        root.set_name("K-23_Pyongyang_AF");
        root.index = Some(1);
        root.set_property("Index", "1");
        root.set_property("Desc", "\"\"");
        let mut field = crate::ast::Il2Entity::new("Airfield");
        field.set_name("K-23_Pyongyang_AF");
        field.index = Some(2);
        field.set_property("Index", "2");
        field.set_property("LinkTrId", "3");
        field.set_property("XPos", "150000.000");
        field.set_property("YPos", "0.000");
        field.set_property("ZPos", "150000.000");
        field.set_property("Country", country.to_string());
        root.children.push(field);
        let path = db.join(format!("K-23_Pyongyang_AF_{country}.Group"));
        std::fs::write(&path, crate::serialize::serialize_group(&root)).unwrap();
        path
    };
    let prc = write_field(503);
    let usa = write_field(601);
    let mut catalog = crate::ast::Il2Entity::new("Group");
    catalog.set_name("AirfieldDB");
    for (file, country) in [
        ("K-23_Pyongyang_AF_503.Group", 503),
        ("K-23_Pyongyang_AF_601.Group", 601),
    ] {
        let mut record = crate::ast::Il2Entity::new("AirfieldRecord");
        record.set_name("K-23_Pyongyang_AF");
        record.set_property("File", format!("\"{file}\""));
        record.set_property("Country", country.to_string());
        record.set_property("XPos", "150000.000");
        record.set_property("ZPos", "150000.000");
        record.set_property("TaxiNodes", "0");
        catalog.children.push(record);
    }
    std::fs::write(
        db.join("catalog.Group"),
        crate::serialize::serialize_group(&catalog),
    )
    .unwrap();
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(140_000.0, 140_000.0, 160_000.0, 160_000.0);
    h.app.custom_front_xz = vec![(148_000.0, 0.0), (148_000.0, 499_200.0)];
    h.tab("Airfield");
    assert!(
        !h.has("Airbase loaded twice"),
        "the USA copy is north of the front, so it is dropped: {:?}",
        h.labels()
    );
    assert_eq!(h.app.airbases.len(), 1);
    assert_eq!(h.app.airbases[0].path, prc);
    assert!(
        usa.is_file(),
        "removing a copy leaves the harvest file on disk"
    );
}

#[test]
fn map_strike_uses_the_airbase_on_that_side_of_the_front() {
    let mut h = Harness::new("map_strike_airbase");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    let write_field = |country: i32| {
        let mut root = crate::ast::Il2Entity::new("Group");
        root.set_name("K-23_Pyongyang_AF");
        root.index = Some(1);
        root.set_property("Index", "1");
        root.set_property("Desc", "\"\"");
        let mut field = crate::ast::Il2Entity::new("Airfield");
        field.set_name("K-23_Pyongyang_AF");
        field.index = Some(2);
        field.set_property("Index", "2");
        field.set_property("LinkTrId", "3");
        field.set_property("XPos", "150000.000");
        field.set_property("YPos", "0.000");
        field.set_property("ZPos", "150000.000");
        field.set_property("Country", country.to_string());
        root.children.push(field);
        std::fs::write(
            db.join(format!("K-23_Pyongyang_AF_{country}.Group")),
            crate::serialize::serialize_group(&root),
        )
        .unwrap();
    };
    write_field(503);
    write_field(601);
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(140_000.0, 140_000.0, 160_000.0, 160_000.0);
    h.app.custom_front_xz = vec![(148_000.0, 0.0), (148_000.0, 499_200.0)];
    h.tab("Map");
    assert!(
        !h.has("Airbase loaded twice"),
        "map mode keeps the side of the front and does not ask: {:?}",
        h.labels()
    );
    h.app.map_strike_focus = super::map::StrikeFocus::Airbases;
    let nato_flight = h.app.strike_objectives(false);
    assert_eq!(
        nato_flight.len(),
        1,
        "a NATO strike sees the DPRK field north of the front: {nato_flight:?}"
    );
    let dprk_flight = h.app.strike_objectives(true);
    assert!(
        dprk_flight.is_empty(),
        "the NATO copy is not a target: {dprk_flight:?}"
    );
}

#[test]
fn airfield_drops_the_coalition_on_the_wrong_side_of_the_front() {
    let mut h = Harness::new("airfield_side");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    let x38 = crate::geo::parallel_38_xz()[0].0;
    let write = |name: &str, country: i32, x: f64| {
        let x = format!("{x:.3}");
        std::fs::write(
            db.join(format!("{name}_{country}.Group")),
            tiny_airfield_at(name, &x, "250000.000", &country.to_string()),
        )
        .unwrap();
    };
    write("Suwon", 601, x38 - 40_000.0);
    write("Suwon", 502, x38 - 40_000.0);
    write("Yonpo", 601, x38 + 40_000.0);
    write("Yonpo", 502, x38 + 40_000.0);
    write("SoloSouth", 502, x38 - 40_000.0);
    h.app.custom_front_xz.clear();
    h.tab("Airfield");
    let files = |h: &Harness| -> Vec<String> {
        h.app
            .airbases
            .iter()
            .filter(|slot| slot.from_folder)
            .map(|slot| {
                slot.path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("")
                    .to_string()
            })
            .collect()
    };
    let listed = files(&h);
    assert!(
        listed.iter().any(|name| name == "Suwon_601.Group"),
        "south of the 38th keeps NATO: {listed:?}"
    );
    assert!(
        listed.iter().any(|name| name == "Yonpo_502.Group"),
        "north of the 38th keeps DPRK: {listed:?}"
    );
    assert!(
        listed.iter().all(|name| name != "Suwon_502.Group"
            && name != "Yonpo_601.Group"
            && name != "SoloSouth_502.Group"),
        "the wrong coalition is left out when no front is drawn: {listed:?}"
    );

    h.app.custom_front_xz = vec![(x38 + 80_000.0, 0.0), (x38 + 80_000.0, 499_200.0)];
    h.settle();
    let listed = files(&h);
    assert!(
        listed.iter().any(|name| name == "Suwon_601.Group"),
        "a front north of Suwon still keeps NATO: {listed:?}"
    );
    assert!(
        listed.iter().any(|name| name == "Yonpo_601.Group"),
        "Yonpo is south of the drawn front, so the NATO file replaces DPRK: {listed:?}"
    );
    assert!(
        listed.iter().all(|name| name != "Yonpo_502.Group"),
        "the DPRK file is dropped once the front puts Yonpo on the NATO side: {listed:?}"
    );
}

#[test]
fn salient_airfield_can_be_either_coalition() {
    let mut h = Harness::new("salient_airfield");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    let write = |name: &str, country: i32, x: &str, z: &str| {
        std::fs::write(
            db.join(format!("{name}_{country}.Group")),
            tiny_airfield_at(name, x, z, &country.to_string()),
        )
        .unwrap();
    };
    write("Pocket", 601, "160000.000", "150000.000");
    write("Pocket", 502, "160000.000", "150000.000");
    write("South", 601, "142000.000", "150000.000");
    write("South", 502, "142000.000", "150000.000");
    write("North", 601, "190000.000", "220000.000");
    write("North", 502, "190000.000", "220000.000");
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(130_000.0, 100_000.0, 200_000.0, 250_000.0);
    h.app.custom_front_xz = vec![(148_000.0, 0.0), (148_000.0, 499_200.0)];
    h.app.salients = vec![vec![
        (155_000.0, 140_000.0),
        (170_000.0, 140_000.0),
        (170_000.0, 160_000.0),
        (155_000.0, 160_000.0),
        (155_000.0, 140_000.0),
    ]];
    h.tab("Airfield");
    let in_play = |h: &Harness| -> Vec<String> {
        h.app
            .airbases
            .iter()
            .filter(|slot| h.app.airbase_in_play(slot))
            .map(|slot| {
                slot.path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("")
                    .to_string()
            })
            .collect()
    };
    let listed = in_play(&h);
    assert!(
        listed.iter().any(|name| name == "Pocket_601.Group")
            && listed.iter().any(|name| name == "Pocket_502.Group"),
        "a field inside the salient keeps both files: {listed:?}"
    );
    assert!(
        listed.iter().any(|name| name == "South_601.Group")
            && listed.iter().all(|name| name != "South_502.Group"),
        "south of the front still drops DPRK: {listed:?}"
    );
    assert!(
        listed.iter().any(|name| name == "North_502.Group")
            && listed.iter().all(|name| name != "North_601.Group"),
        "north of the front, outside the salient, still drops NATO: {listed:?}"
    );
    assert!(
        !h.has("Airbase loaded twice"),
        "both coalitions in a salient are not a duplicate load"
    );
}

#[test]
fn aircraft_copy_between_airfields() {
    let mut h = Harness::new("aircraft_copy");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(
        db.join("Suwon_502.Group"),
        tiny_named_group_at("Suwon", "150000.000", "150000.000"),
    )
    .unwrap();
    std::fs::write(
        db.join("Yonpo_601.Group"),
        tiny_named_group_at("Yonpo", "142000.000", "150000.000"),
    )
    .unwrap();
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(140_000.0, 140_000.0, 160_000.0, 160_000.0);
    h.app.custom_front_xz = vec![(148_000.0, 0.0), (148_000.0, 499_200.0)];
    h.tab("Airfield");

    let right = |node: &Node| in_airbase_list(node);
    let click_base = |h: &mut Harness, name: &str| {
        let removes: Vec<_> = h.all("Remove").into_iter().filter(&right).collect();
        let row = h
            .all(name)
            .into_iter()
            .filter(&right)
            .min_by(|a, b| {
                let da = removes
                    .iter()
                    .map(|n| (n.rect.center().y - a.rect.center().y).abs())
                    .fold(f32::MAX, f32::min);
                let db = removes
                    .iter()
                    .map(|n| (n.rect.center().y - b.rect.center().y).abs())
                    .fold(f32::MAX, f32::min);
                da.total_cmp(&db)
            })
            .unwrap_or_else(|| panic!("{name} row"));
        h.click_at(row.rect.center());
    };

    click_base(&mut h, "Suwon");
    assert!(h.find("Paste").disabled, "paste waits for a copy");
    let mut mustang = crate::airstart::default_plane("f51d");
    mustang.altitude_m = 0;
    let mut mig = crate::airstart::default_plane("mig15bis");
    mig.altitude_m = 0;
    h.app.field_planes = vec![mustang, mig];
    h.settle();
    assert_eq!(
        h.app
            .airbases
            .iter()
            .find(|s| s.info.name == "Suwon")
            .unwrap()
            .planes
            .len(),
        2
    );

    h.click("Copy all");
    assert_eq!(h.app.plane_clip.len(), 2);
    assert_eq!(h.app.plane_clip[0].type_id, "f51d");
    assert_eq!(h.app.plane_clip[1].type_id, "mig15bis");

    click_base(&mut h, "Yonpo");
    assert!(h.app.field_planes.is_empty());
    h.click("Paste");
    assert_eq!(h.app.field_planes.len(), 2);
    assert_eq!(h.app.field_planes[0].type_id, "f51d");
    assert_eq!(h.app.field_planes[1].type_id, "mig15bis");
    h.settle();
    let suwon = h
        .app
        .airbases
        .iter()
        .find(|s| s.info.name == "Suwon")
        .unwrap();
    assert_eq!(
        suwon.planes.len(),
        2,
        "the source airfield keeps its aircraft"
    );
    assert_eq!(
        h.app
            .airbases
            .iter()
            .find(|s| s.info.name == "Yonpo")
            .unwrap()
            .planes
            .len(),
        2
    );

    h.click("Add air start");
    h.click("Paste");
    assert_eq!(h.app.air_starts[0].planes.len(), 3);
    assert_eq!(h.app.air_starts[0].planes[1].type_id, "f51d");
    assert_eq!(h.app.air_starts[0].planes[2].type_id, "mig15bis");

    click_base(&mut h, "Suwon · 2");
    h.click("F-51D Mustang · Normal · Engine running · unlimited");
    h.click("Copy aircraft");
    assert_eq!(h.app.plane_clip.len(), 1);
    assert_eq!(h.app.plane_clip[0].type_id, "f51d");
    click_base(&mut h, "Yonpo · 2");
    h.click("Paste");
    assert_eq!(h.app.field_planes.len(), 3);
    assert_eq!(h.app.field_planes[2].type_id, "f51d");
    h.settle();
    assert_eq!(
        h.app
            .airbases
            .iter()
            .find(|s| s.info.name == "Suwon")
            .unwrap()
            .planes
            .len(),
        2
    );
    assert_eq!(
        h.app
            .airbases
            .iter()
            .find(|s| s.info.name == "Yonpo")
            .unwrap()
            .planes
            .len(),
        3
    );
}

#[test]
fn only_one_single_player_start_in_the_mission() {
    let mut h = Harness::new("single_player_start");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(
        db.join("Suwon_601.Group"),
        tiny_named_group_at("Suwon", "142000.000", "150000.000"),
    )
    .unwrap();
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(140_000.0, 140_000.0, 160_000.0, 160_000.0);
    h.app.custom_front_xz = vec![(148_000.0, 0.0), (148_000.0, 499_200.0)];
    h.tab("Airfield");
    let suwon = h
        .all("Suwon")
        .into_iter()
        .find(in_airbase_list)
        .expect("Suwon row");
    h.click_at(suwon.rect.center());

    h.click("Add aircraft");
    h.click("F-51D Mustang · Normal · Engine running · unlimited");
    h.click("Single player start");
    assert!(h.app.field_planes[0].single_player);
    h.settle();
    let slot_flag = |h: &Harness| {
        h.app
            .airbases
            .iter()
            .find(|s| s.info.name == "Suwon")
            .unwrap()
            .planes
            .iter()
            .any(|p| p.single_player)
    };
    assert!(slot_flag(&h), "the airbase keeps it");
    assert!(
        h.has("F-51D Mustang · Normal · Engine running · unlimited · Single player start"),
        "{:?}",
        h.labels()
    );

    h.click("Add air start");
    h.click("F-51D Mustang · Normal · 1500 m · unlimited");
    h.click("Single player start");
    assert!(h.app.air_starts[0].planes[0].single_player);
    assert!(!slot_flag(&h), "ticking an air start clears the airbase");
    assert!(h.app.field_planes.iter().all(|p| !p.single_player));
    assert!(
        matches!(&h.app.status, Status::Info(text) if text.contains("Removed from Suwon")),
        "status names the airbase it was taken from"
    );

    // The air start's group writes the player; a second start cannot add one.
    let mut other = crate::airstart::default_field("Other", false);
    other.planes[0].single_player = true;
    let placed = vec![
        crate::airstart::PlacedAirStart {
            field: h.app.air_starts[0].clone(),
            x: 150_000.0,
            z: 150_000.0,
        },
        crate::airstart::PlacedAirStart {
            field: other,
            x: 152_000.0,
            z: 150_000.0,
        },
    ];
    let group = crate::airstart::combined_group(&placed, &[0.0, 0.0]);
    let mut players = 0;
    group.for_each(&mut |e| {
        if e.block_type == "Plane" && e.property("AILevel") == Some("0") && e.property("LinkTrId").is_some() {
            players += 1;
        }
    });
    assert_eq!(players, 1);
}

fn tiny_named_group(name: &str) -> String {
    tiny_named_group_at(name, "150000.000", "150000.000")
}

fn tiny_named_group_at(name: &str, x: &str, z: &str) -> String {
    let mut root = crate::ast::Il2Entity::new("Group");
    root.set_name(name);
    root.index = Some(1);
    root.set_property("Index", "1");
    root.set_property("Desc", "\"\"");
    let mut block = crate::ast::Il2Entity::new("Block");
    block.set_name("Hall");
    block.index = Some(2);
    block.set_property("Index", "2");
    block.set_property("XPos", x);
    block.set_property("YPos", "0.000");
    block.set_property("ZPos", z);
    root.children.push(block);
    crate::serialize::serialize_group(&root)
}

#[test]
fn airfield_load_side_and_generate() {
    let mut h = Harness::new("airfield");
    h.tab("Airfield");
    assert!(
        h.find("Export Clean Airfield").disabled,
        "Generate waits for a file"
    );
    dialog::answer(vec![repo("TemplateExamples/Airfield_Mess.Group")]);
    h.click("Load airfield…");
    assert!(h.app.airfield_info.is_some(), "{}", h.status());
    h.click("Harvester");
    assert!(h.has("KEPT"));
    h.click("Airbases");
    h.click("DPRK [1]");
    assert!(!h.app.airfield_western);
    h.click("Harvester");
    assert!(h.has("RELINKED TO DPRK [1]"));
    let out = h.out("airfield.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Clean Airfield");
    assert_group_file(&out);
}

#[test]
fn airfield_harvest_file_and_watch() {
    let mut h = Harness::new("harvest");
    h.tab("Harvester");
    // Harvest a file… (the K13 package stands in for a _gen.mission).
    dialog::answer(vec![repo("TemplateExamples/K13 AFB_mp.Group")]);
    h.click("Harvest a file…");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    assert!(db.join("catalog.Group").is_file(), "{}", h.status());
    assert!(h.has("DATABASE HARVEST"), "the log shows in the center");
    let logged = h.app.harvest_log.len();

    // Watch: a new _gen.mission in the Missions folder is harvested by itself.
    let missions = PathBuf::from(&h.app.harvest_missions_dir);
    std::fs::create_dir_all(&missions).unwrap();
    h.click("Watch for new airfields");
    assert!(h.app.harvest_watcher.is_some(), "{}", h.status());
    std::fs::copy(
        repo("TemplateExamples/K13 AFB_mp.Group"),
        missions.join("_gen.mission"),
    )
    .unwrap();
    for _ in 0..400 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step(Vec::new());
        if h.app.harvest_log.len() > logged {
            break;
        }
    }
    assert!(
        h.app.harvest_log.len() > logged,
        "watcher harvested the new file: {}",
        h.status()
    );
    h.click("Watch for new airfields");
    assert!(h.app.harvest_watcher.is_none());
}

#[test]
fn airfield_panels_order_and_wording() {
    let mut h = Harness::new("airfield_panels");
    h.tab("Harvester");
    let get = h.find("GET THE FILE").rect.top();
    let harvest = h.find("HARVEST AUTOMATICALLY").rect.top();
    assert!(get < harvest, "one file first, then automatic harvest");
    assert!(h.has("AIRFIELDS READY TO USE"));
    assert!(h.has("Restore preloaded") && h.has("Refresh airbases") && h.has("Add airbase…"));
    assert!(
        h.has("Load a Freeflight airfield from _gen.mission, then generate the cleaned group.")
    );

    dialog::answer(vec![repo("TemplateExamples/Airfield_Mess.Group")]);
    h.click("Load airfield…");
    let info = h.app.airfield_info.clone().expect("airfield loaded");
    assert!(h.has("Strips the player and SP logic, then retargets the checkzones that were linked to the player."));
    // Removed: country name only.
    for p in &info.player_planes {
        assert!(h.has(&country_name(p.country)), "{:?}", h.labels());
    }
    assert!(
        !h.labels()
            .iter()
            .any(|l| COUNTRIES.iter().any(|(_, c)| l.contains(c))),
        "no raw country labels"
    );
    // Relinked: a short count beside the side.
    let n = info.unlink_zones.len();
    assert!(
        h.has(&format!("{n} checkzone{}", if n == 1 { "" } else { "s" })),
        "{:?}",
        h.labels()
    );
    // Right panel: sentence case layout, grouped origin.
    assert!(h.has(if info.in_group {
        "Inside a Group"
    } else {
        "Blocks at the root"
    }));
    if let Some((x, z)) = info.origin_xz {
        assert!(h.has(&format!("{}, {}", group_digits(x), group_digits(z))));
    }
    // Airbases sub-mode: the coalition sits above the field's spawn aircraft.
    h.click("Airbases");
    let side = h.find("Friendly checkzones").rect.top();
    let spawn = h.find("FIELD SPAWN").rect.top();
    assert!(side < spawn, "coalition, then field spawn");
    assert!(!h.has("GET THE FILE"), "the harvester has its own sub-mode");
    assert_eq!(country_name(601), "USA");
    assert_eq!(country_name(999), "country 999");
}

#[test]
fn air_start_bank_reaches_the_map() {
    let mut h = Harness::new("air_starts");
    h.tab("Airfield");
    assert!(h.has("AIR STARTS"));
    assert!(h.has("FIELD SPAWN"));
    assert_eq!(h.app.field_planes[0].type_id, "f51d");
    assert!(!h.app.field_planes[0].parking_snap);
    h.click("Add air start");
    assert!(h.has("Air start 1"));
    assert!(h.has("Add aircraft"));
    assert_eq!(h.app.air_starts[0].planes[0].type_id, "f51d");
    let name = h.find("Air start 1");
    let dprk = h
        .all("DPRK")
        .into_iter()
        .find(|n| n.rect.top() >= name.rect.top() - 4.0)
        .expect("air start coalition");
    h.click_at(dprk.rect.center());
    assert!(!h.app.air_starts[0].nato);
    assert!(
        h.app.field_spawn_nato,
        "the field spawn coalition stays NATO"
    );
    assert_eq!(h.app.air_starts[0].country(), 502);
    h.tab("Map");
    assert!(h.has("DPRK air start"), "{:?}", h.labels());
    h.click("DPRK air start");
    assert_eq!(h.app.air_start_place, Some(0));
}

#[test]
fn every_placed_air_start_is_listed_on_the_right() {
    let mut h = Harness::new("air_start_rows");
    let north = crate::airstart::default_field("CAP North", false);
    let mut turned = north.clone();
    turned.heading_deg = 80.0;
    let south = crate::airstart::default_field("CAP South", true);
    h.app.air_starts = vec![
        north.clone(),
        south.clone(),
        crate::airstart::default_field("Reserve", true),
    ];
    h.app.placed_air_starts = vec![
        crate::airstart::PlacedAirStart {
            field: north,
            x: 150_000.0,
            z: 150_000.0,
        },
        crate::airstart::PlacedAirStart {
            field: turned,
            x: 151_000.0,
            z: 150_000.0,
        },
        crate::airstart::PlacedAirStart {
            field: south,
            x: 10_000.0,
            z: 10_000.0,
        },
    ];
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(140_000.0, 140_000.0, 160_000.0, 160_000.0);
    h.tab("Airfield");
    assert!(h.has("CAP North · 0°"), "{:?}", h.labels());
    assert!(h.has("CAP North · 80°"), "{:?}", h.labels());
    assert!(h.has("CAP South · 0°"), "{:?}", h.labels());
    assert!(h.has("Reserve · NATO"), "{:?}", h.labels());
    let hint = h.find("Fields in the map area. DPRK is north of the front and NATO south; a field in a salient can be either. Data required: no runway group yet — see Harvester.");
    let dprk = h
        .all("DPRK")
        .into_iter()
        .filter(|node| in_airbase_list(node))
        .min_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .expect("DPRK heading");
    assert!(
        hint.rect.bottom() <= dprk.rect.top() + 1.0,
        "instructions stay above the list"
    );
    assert!(!h.has("Listed with the airbases. Select one to edit its aircraft."));
    assert!(!h.has("None on this side of the front."));
    assert!(!h.has("OUTSIDE THE AREA"));

    let north_row = h
        .all("CAP North · 0°")
        .into_iter()
        .find(|node| in_airbase_list(node))
        .expect("north air start");
    h.click_at(north_row.rect.center());
    assert_eq!(h.app.air_start_placed, Some(0));
    assert_eq!(
        h.app.placed_air_starts[0].field.planes[0].type_id,
        "mig15bis"
    );
    h.app.placed_air_starts[0].field.planes[0].type_id = "la11".into();
    h.app.placed_air_starts[1].field.planes[0].type_id = "i16".into();
    h.settle();
    let turned = h
        .all("CAP North · 80°")
        .into_iter()
        .find(|node| in_airbase_list(node))
        .expect("turned air start");
    h.click_at(turned.rect.center());
    assert_eq!(h.app.air_start_placed, Some(1));
    assert_eq!(h.app.placed_air_starts[1].field.planes[0].type_id, "i16");
    assert_eq!(
        h.app.placed_air_starts[0].field.planes[0].type_id, "la11",
        "the other air start keeps its own aircraft"
    );
}

#[test]
fn field_spawn_planes_are_not_the_air_start_list() {
    let mut h = Harness::new("field_spawn_lists");
    h.tab("Airfield");
    assert!(h.has("FIELD SPAWN"));
    assert!(h.has("AIR STARTS"));
    assert!(!h.has("Export field spawn…"));
    h.app.field_planes[0].type_id = "mig15bis".into();
    h.app.field_planes[0].parking_snap = true;
    h.app.field_planes[0].fuel = 0.4;
    h.click("Add air start");
    assert_eq!(h.app.air_starts[0].planes[0].type_id, "f51d");
    assert!(!h.app.air_starts[0].planes[0].parking_snap);
    h.app.air_starts[0].planes[0].type_id = "la11".into();
    h.app.air_starts[0].planes[0].fuel = 0.2;
    assert_eq!(h.app.field_planes[0].type_id, "mig15bis");
    assert!(h.app.field_planes[0].parking_snap);
    assert!((h.app.field_planes[0].fuel - 0.4).abs() < 1e-9);
}

// ── Per-tab status and saved state ────────────────────────────────────────

#[test]
fn each_tab_keeps_its_own_status() {
    let mut h = Harness::new("tab_status");
    h.tab("Fighter Pack");
    h.app.status = Status::Info("Fighter message".into());
    h.tab("Airfield");
    assert_ne!(h.status(), "Fighter message", "a message stays on its tab");
    h.app.status = Status::Error("Airfield message".into());
    h.key_with(Key::Num1, CTRL);
    h.tab("Fighter Pack");
    assert_eq!(h.status(), "Fighter message");
    h.tab("Airfield");
    assert_eq!(h.status(), "Airfield message");
}

#[test]
fn a_second_identical_generate_marks_the_tab_saved() {
    let mut h = Harness::new("saved");
    // The empty test store would warn about unmeasured ground, and a warning
    // stays on the tab. This check is about the plain "Wrote …" line.
    h.app.terrain_apply = false;
    h.tab("Template");
    add_model(&mut h, "F-51D");
    let out = h.out("tpl.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Group");
    assert_group_file(&out);
    assert!(!h.app.is_dirty(AppMode::Template));
    let first = h.status();

    // An edit that does not change the Generate message.
    h.app.tpl_zone_in += 500.0;
    assert!(h.app.is_dirty(AppMode::Template));
    dialog::answer(vec![out.clone()]);
    h.click("Export Group");
    assert_eq!(h.status(), first, "same message as the first Generate");
    assert!(
        !h.app.is_dirty(AppMode::Template),
        "the second Generate counts as saved"
    );

    // An edit retires the "Wrote …" message (age_status); a cancelled dialog
    // then reports nothing: the status stays and the edits stay unsaved.
    h.app.tpl_zone_in += 500.0;
    h.settle();
    assert_eq!(h.status(), "", "the Generate message is gone after an edit");
    dialog::answer(Vec::new());
    h.click("Export Group");
    assert_eq!(h.status(), "");
    assert!(h.app.is_dirty(AppMode::Template));
}

/// Info messages give way to the idle hint once the tab is edited; warnings stay.
#[test]
fn status_messages_retire_after_the_next_edit() {
    let mut h = Harness::new("agestatus");
    h.tab("Fighter Pack");
    h.app.status = Status::Info("Automatic Fighters reset to the default settings.".into());
    h.settle();
    assert!(
        !h.status().is_empty(),
        "a fresh message stays while nothing changes"
    );
    h.app.flight_count += 1;
    h.settle();
    assert_eq!(h.status(), "", "an edit retires it");
    h.app.status = Status::Warn {
        lead: "Placed with notes: ".into(),
        items: vec!["one".into()],
    };
    h.settle();
    h.app.flight_count -= 1;
    h.settle();
    assert!(
        h.status().starts_with("Placed with notes"),
        "warnings stay until replaced"
    );
}

/// Undoing a Remove on Exclusive Activation selects the plan that came back.
#[test]
fn exclusive_undo_reselects_the_removed_plan() {
    let mut h = Harness::new("exundo");
    h.tab("Exclusive Activation");
    dialog::answer(vec![repo(
        "TemplateExamples/Exclusive_Activation_6plan.Group",
    )]);
    h.key_with(Key::O, CTRL);
    h.settle();
    assert_eq!(h.app.bomber_slots.len(), 6);
    h.app.bomber_selected = Some(5);
    h.settle();
    h.click("Remove");
    assert_eq!(h.app.bomber_slots.len(), 5);
    assert_eq!(
        h.app.bomber_selected,
        Some(4),
        "the neighbour is selected after Remove"
    );
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.bomber_slots.len(), 6);
    assert_eq!(
        h.app.bomber_selected,
        Some(5),
        "Undo selects the restored plan"
    );
}

// ── Map ───────────────────────────────────────────────────────────────────

#[test]
fn map_open_uses_the_extents_image_and_skips_the_hi_jpeg() {
    let extents = Path::new("References/MapCapture/lod0/korea_editor_map_extents.png");
    let mut h = Harness::new("mapjpeg");
    h.app.mode = AppMode::Map;
    h.step(Vec::new());
    assert!(
        (h.app.map_zoom - 1.0).abs() < f32::EPSILON,
        "the map opens at minimum scale"
    );
    assert!(h.app.map_hi_tex.is_none());
    assert!(!h.app.map_hi_started);
    if extents.is_file() {
        let image = h
            .app
            .overview_extents
            .as_ref()
            .expect("minimum scale uses the lod0 extents image");
        assert!(image.path.ends_with("korea_editor_map_extents.png"));
        assert!((image.x_top - 499_200.0).abs() < 1.0);
        assert!(image.z_left.abs() < 1.0);
        assert!(image.x_bottom < 1.0);
        assert!(image.z_right > 499_200.0);
        assert!(
            h.app.overview_extents_tex.is_none(),
            "the extents image is not uploaded on the first frame"
        );
        assert!(
            h.app.overview_extents_rx.is_some(),
            "the extents image decodes on a worker"
        );
        assert!(
            h.app.overview_inflight.is_empty() && h.app.overview_tex.is_empty(),
            "lod0 tiles stay idle at minimum scale"
        );
        assert!(
            h.app.provisions_loaded_for.is_empty(),
            "landscape groups are not parsed before the first frame"
        );
        assert!(
            h.app.airbase_scan_dir.is_empty(),
            "harvested airfields are not parsed before the first frame"
        );
        assert!(
            h.app.map_open_rx.is_some(),
            "the folder parse starts on a worker"
        );
        assert!(h.app.map_lo_tex.is_none());
        assert!(h.app.map_rx.is_none());
        assert!(h.has("Korea map"));
        for _ in 0..2000 {
            if h.app.overview_extents_tex.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.step(Vec::new());
        }
        assert!(
            h.app.overview_extents_tex.is_some(),
            "the extents image arrives after the first frame"
        );
        assert!(!h.app.map_hi_started);
        assert!(h.app.map_hi_tex.is_none());
        assert!(h.app.overview_inflight.is_empty());
        assert!((h.app.map_zoom - 1.0).abs() < f32::EPSILON);
    } else if Path::new("References/MapCapture/lod0/calibration.json").is_file() {
        assert!(
            h.app.overview_map_on,
            "lod0 index should drive the overview"
        );
        assert!(h.app.map_lo_tex.is_none());
        assert!(h.app.map_rx.is_none());
        assert!(
            !h.app.overview_inflight.is_empty() || !h.app.overview_tex.is_empty(),
            "lod0 tiles should start loading"
        );
        assert!(h.has("Korea map"));
    }
}

#[test]
fn map_tools_keys_escape_one_shot_objectives_and_tab_reset() {
    let mut h = Harness::new("maptools");
    h.tab("Map");
    h.wait_for_map();
    let map = h.find("Korea map").rect;
    for (i, key) in [Key::Num1, Key::Num2, Key::Num3]
    .into_iter()
    .enumerate()
    {
        h.key(key);
        assert!(h.app.map_drawing_mode == MAP_TOOLS[i].0, "key {}", i + 1);
    }
    // Esc drops a half-drawn salient and returns to Select.
    h.key(Key::Num3);
    h.click_at(map.center());
    h.click_at(map.center() + Vec2::new(30.0, 10.0));
    assert!(!h.app.current_salient.is_empty(), "salient in progress");
    assert!(h.status().is_empty() || h.has("SALIENT"), "banner shows");
    h.key(Key::Escape);
    assert!(h.app.current_salient.is_empty());
    assert!(h.app.map_drawing_mode == MapDrawingMode::None);

    // An objective tool places one, then returns to Select; Shift keeps it.
    h.key(Key::Num5);
    h.click_at(map.center());
    assert_eq!(h.app.east_objectives.len(), 1);
    assert!(h.app.map_drawing_mode == MapDrawingMode::None);
    h.key(Key::Num6);
    h.mods = Modifiers::SHIFT;
    h.click_at(map.center() + Vec2::new(40.0, 0.0));
    h.click_at(map.center() + Vec2::new(60.0, 0.0));
    h.mods = Modifiers::NONE;
    assert_eq!(h.app.nato_objectives.len(), 2);
    assert!(h.app.map_drawing_mode == MapDrawingMode::PlaceNatoObjective);

    // Leaving the tab puts the tool down.
    h.tab("Template");
    h.tab("Map");
    assert!(h.app.map_drawing_mode == MapDrawingMode::None);
}

#[test]
fn map_arrow_undo_redo_and_clear_undo() {
    let mut h = Harness::new("mapundo");
    h.tab("Map");
    h.wait_for_map();
    let map = h.find("Korea map").rect;
    h.key(Key::Num4);
    h.drag(map.center(), map.center() + Vec2::new(120.0, -60.0));
    assert_eq!(h.app.attack_arrows.len(), 1, "drag draws an attack arrow");
    h.key_with(Key::Z, CTRL);
    assert!(h.app.attack_arrows.is_empty());
    h.key_with(Key::Y, CTRL);
    assert_eq!(h.app.attack_arrows.len(), 1);

    // Clear objectives from the Forces dock, then Ctrl Z restores them.
    h.key(Key::Num5);
    h.click_at(map.center());
    h.click("Layers");
    let clear = h
        .all("Clear DPRK")
        .into_iter()
        .find(|n| !n.disabled && n.rect.top() > h.find("UNIT AIMING MARKERS").rect.top())
        .expect("objectives Clear DPRK");
    h.click_at(clear.rect.center());
    assert!(h.app.east_objectives.is_empty());
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.east_objectives.len(), 1);
}

#[test]
fn map_generate_and_load_base_map_round_trip() {
    let mut h = Harness::new("basemap");
    h.tab("Map");
    h.wait_for_map();
    let out = h.out("base.Group");
    dialog::answer(vec![out.clone()]);
    h.key_with(Key::G, CTRL);
    assert_group_file(&out);
    assert!(!h.app.is_dirty(AppMode::Map));
    // Nothing changed since: Load does not ask.
    dialog::answer(vec![out]);
    h.click("Load base map…");
    assert!(h.app.confirm.is_none(), "{}", h.status());
    assert_eq!(dialog::pending(), 0);
}

#[test]
fn map_load_imports_air_starts_and_field_aircraft() {
    let mut north = crate::airstart::default_field("CAP North", false);
    north.heading_deg = 45.0;
    north.planes[0].number = 4;
    north.planes[0].altitude_m = 2200;
    let starts = crate::airstart::combined_group(
        &[crate::airstart::PlacedAirStart {
            field: north,
            x: 120_000.0,
            z: 240_000.0,
        }],
        &[15.0],
    );

    let mut spawn = crate::airstart::default_field("ImportField", true);
    spawn.planes[0] = crate::airstart::default_plane("f86a5");
    let mut field = crate::airstart::field_group(&spawn, 130_000.0, 250_000.0, 10.0);
    let air = field
        .children
        .iter_mut()
        .find(|child| child.block_type == "Airfield")
        .unwrap();
    air.set_property("Model", r#""graphics\airfields\fakefield_rnwspawn.mgm""#);
    air.set_property(
        "Script",
        r#""LuaScripts\WorldObjects\Airfields\fakefield_rnwspawn.txt""#,
    );
    let plane = air
        .children
        .iter_mut()
        .find(|child| child.block_type == "Planes")
        .unwrap()
        .children
        .get_mut(0)
        .unwrap();
    plane.set_property("StartType", "1");
    plane.set_property("SnapTo", "0");
    plane.set_property("Altitude", "0");
    field
        .children
        .push(crate::ast::Il2Entity::new("MCU_TR_TaxiGraph"));

    let mut refs = crate::ast::Il2Entity::new("Group");
    refs.set_name("Reference groups");
    refs.children.push(field);
    let mut root = crate::ast::Il2Entity::new("Group");
    root.set_name("Korea Base Map Custom");
    root.children.push(starts);
    root.children.push(refs);

    let mut h = Harness::new("import_air");
    let path = h.out("base.Group");
    std::fs::write(&path, crate::serialize::serialize_group(&root)).unwrap();
    h.tab("Map");
    dialog::answer(vec![path]);
    h.click("Load base map…");
    assert!(h.app.confirm.is_none(), "{}", h.status());
    assert!(h.status().contains("1 air start"), "{}", h.status());
    assert!(
        h.status().contains("1 airfield aircraft list"),
        "{}",
        h.status()
    );
    assert!(h.app.map_armies.is_empty(), "{}", h.status());
    assert_eq!(h.app.placed_air_starts.len(), 1);
    let placed = &h.app.placed_air_starts[0];
    assert_eq!(placed.field.name, "CAP North");
    assert!(!placed.field.nato);
    assert_eq!(placed.field.planes[0].type_id, "mig15bis");
    assert_eq!(placed.field.planes[0].number, 4);
    assert_eq!(placed.field.planes[0].altitude_m, 2200);
    assert!((placed.field.heading_deg - 45.0).abs() < 0.01);
    assert!((placed.x - 120_000.0).abs() < 0.01);
    let bank = h
        .app
        .air_starts
        .iter()
        .find(|field| field.name == "CAP North")
        .expect("air start bank");
    assert_eq!(bank.planes[0].type_id, "mig15bis");
    assert!(!bank.nato);
    let slot = h
        .app
        .airbases
        .iter()
        .find(|slot| slot.planes.iter().any(|plane| plane.type_id == "f86a5"))
        .expect("defined airfield");
    assert_eq!(slot.planes[0].type_id, "f86a5");
    assert!(!slot.planes[0].parking_snap);

    assert!(h.has("DPRK air start"), "{:?}", h.labels());
    assert!(h.has("NATO air start"), "{:?}", h.labels());
    h.tab("Airfield");
    assert!(h.has("CAP North · 45°"), "{:?}", h.labels());
}

#[test]
fn map_terrain_import_layers_and_export() {
    let mut h = Harness::new("terrain");
    h.tab("Map");
    h.wait_for_map();
    h.click("Terrain");
    assert!(h.has_prefix("0 of "), "empty store: {:?}", h.labels());

    // A snapped probe file: nine land nodes of one tile at 100–108 m.
    let nodes: Vec<(usize, usize)> = heightprobe::tile_probe_nodes(10, 10)
        .into_iter()
        .take(9)
        .collect();
    let mut group = heightprobe::probe_group("snapped", &nodes);
    for (k, child) in group.children.iter_mut().enumerate() {
        child.set_property("YPos", format!("{:.3}", 100.0 + k as f64));
    }
    let snapped = h.out("snapped.Group");
    std::fs::write(&snapped, serialize_group(&group)).unwrap();
    dialog::answer(vec![snapped]);
    h.click("Import snapped…");
    assert_eq!(
        h.app.terrain_store.as_ref().unwrap().measured_nodes(),
        9,
        "{}",
        h.status()
    );
    assert!(h.app.terrain_store_path.is_file(), "the store is saved");
    let (i, j) = nodes[4];
    let y = h.app.terrain_store.as_ref().unwrap().node(i, j).unwrap();
    assert!((y - 104.0).abs() < 0.05);

    // An unsnapped file (all probes at 0 m) is refused.
    let raw = h.out("unsnapped.Group");
    std::fs::write(
        &raw,
        serialize_group(&heightprobe::tile_probe_group(11, 4).expect("tile 11,4 has probes")),
    )
    .unwrap();
    dialog::answer(vec![raw]);
    h.click("Import snapped…");
    assert!(h.status().contains("not merged"), "{}", h.status());

    h.click("Relief");
    assert!(h.app.terrain_relief.is_some(), "relief texture built");
    h.click("Coverage");
    assert!(h.app.terrain_show_coverage);
    assert_eq!(
        h.find("Coverage").toggled,
        Some(true),
        "the checkbox reports checked"
    );

    // Export the tiles under a small AO in the middle of tile 10_10.
    let (i_lo, i_hi, j_lo, j_hi) = crate::terrain::tile_node_range(10, 10);
    let (x, z) = ((i_lo + i_hi) as f64 * 50.0, (j_lo + j_hi) as f64 * 50.0);
    h.app.front_aabb = WorldAabb::from_corners(x - 500.0, z - 500.0, x + 500.0, z + 500.0);
    h.settle();
    let tiles = h.out("tiles");
    std::fs::create_dir_all(&tiles).unwrap();
    dialog::answer(vec![tiles.clone()]);
    let button = h.find_prefix("Export AO tiles (");
    h.click_at(button.rect.center());
    let written: Vec<_> = std::fs::read_dir(&tiles).unwrap().collect();
    assert_eq!(written.len(), 1, "{}", h.status());
    assert!(
        tiles
            .join(format!("{}.Group", heightprobe::tile_name(10, 10)))
            .is_file()
    );
}

#[test]
fn map_dock_tabs_all_render() {
    let mut h = Harness::new("dock");
    h.tab("Map");
    for (tab, marker) in [
        ("Layers", "LAYERS"),
        ("References 0", "Add reference groups…"),
        ("Terrain", "HEIGHT STORE"),
        ("Period", "DRAWN MARKS"),
    ] {
        h.click(tab);
        assert!(h.has(marker), "{tab}: {:?}", h.labels());
    }
}

// ── Sizes (README §6.6) ───────────────────────────────────────────────────

#[test]
fn interactive_widgets_are_at_least_28_px_tall() {
    let mut h = Harness::new("sizes");
    let mut small = Vec::new();
    let mut checked = 0;
    for label in EVERY_PAGE {
        h.tab(label);
        for n in &h.nodes {
            let interactive = matches!(
                n.role,
                Role::Button | Role::CheckBox | Role::ComboBox | Role::Slider | Role::SpinButton
            );
            checked += usize::from(interactive);
            if interactive && !n.disabled && n.rect.height() < 27.5 && n.rect.width() > 0.0 {
                small.push(format!(
                    "{label}: {:?} {:?} {}px",
                    n.label,
                    n.role,
                    n.rect.height()
                ));
            }
        }
    }
    assert!(
        checked > 150,
        "only {checked} interactive widgets seen: the role filter is wrong"
    );
    small.sort();
    small.dedup();
    assert!(
        small.is_empty(),
        "targets under 28 px:\n{}",
        small.join("\n")
    );
}

impl Harness {
    fn has_prefix(&self, prefix: &str) -> bool {
        self.nodes.iter().any(|n| n.label.starts_with(prefix))
    }
}

#[test]
fn template_tree_chip_selects_and_moves() {
    let mut h = Harness::new("tree");
    h.tab("Template");
    add_model(&mut h, "F-51D");
    battle(&mut h);
    h.click("+ Order ▾");
    h.click("Goto WP");
    h.click("+ Order ▾");
    h.click("AttackArea");
    let kinds = |h: &Harness| {
        h.app.tpl_seats[0]
            .orders
            .iter()
            .map(|o| o.kind)
            .collect::<Vec<_>>()
    };
    let before = kinds(&h);
    // Select the Goto WP chip ("<n> Goto WP N"), then move it right with its arrow.
    let gi = before
        .iter()
        .position(|k| *k == OrderKind::GotoWaypoint)
        .expect("a Goto WP order");
    assert!(gi + 1 < before.len(), "Goto WP has an order after it");
    let wp = h.app.tpl_seats[0].orders[gi].waypoint.max(1);
    let chip = h.find(&format!("{} Goto WP {wp}", gi + 1));
    h.click_at(chip.rect.center());
    assert!(
        matches!(h.app.tpl_select, Some(TplSelect::Order { seat: 0, order }) if order == gi),
        "{:?}",
        h.app.tpl_select.is_some()
    );
    assert!(h.has(&format!("SELECTED · UNIT 1 · ORDER {}", gi + 1)));
    h.click("Move right");
    let after = kinds(&h);
    assert_eq!(after[gi], before[gi + 1]);
    assert_eq!(after[gi + 1], before[gi]);
}

#[test]
fn template_report_arrow_leaves_its_command() {
    let mut h = Harness::new("reportmove");
    h.tab("Template");
    add_model(&mut h, "F-51D");
    battle(&mut h);
    h.click("+ Order ▾");
    h.click("Take Off");
    h.click("+ Order ▾");
    h.click("Formation");
    h.click("+ Order ▾");
    h.click("OnTookOff");
    let kinds = |h: &Harness| {
        h.app.tpl_seats[0]
            .orders
            .iter()
            .map(|o| o.kind)
            .collect::<Vec<_>>()
    };
    let before = kinds(&h);
    let ri = before
        .iter()
        .position(|k| *k == OrderKind::OnTookOff)
        .expect("OnTookOff");
    let chip = h.find(&format!("{} OnTookOff", ri + 1));
    h.click_at(chip.rect.center());
    h.click("Move right");
    let after = kinds(&h);
    assert_ne!(after, before, "the report should leave the Take Off column");
    assert_eq!(after.last().copied(), Some(OrderKind::OnTookOff));
    let ri = after
        .iter()
        .position(|k| *k == OrderKind::OnTookOff)
        .unwrap();
    let chip = h.find(&format!("{} OnTookOff", ri + 1));
    let takeoff = after.iter().position(|k| *k == OrderKind::TakeOff).unwrap();
    let takeoff_chip = h.find(&format!("{} Take Off", takeoff + 1));
    h.press_and_move(chip.rect.center(), takeoff_chip.rect.center());
    h.release_at(takeoff_chip.rect.center());
    let dragged = kinds(&h);
    assert_eq!(dragged[0], OrderKind::OnTookOff);
    assert_eq!(dragged[1], OrderKind::TakeOff);
}

#[test]
fn map_places_fighters_from_the_forces_dock() {
    let mut h = Harness::new("placefighters");
    h.tab("Map");
    h.wait_for_map();
    h.tab("Fighter Pack");
    assert!(!h.has_prefix("PLACE ON THE MAP"), "placing is Add to Forces now");
    let pack = h.find("PACK").rect;
    let waves = h.find("Groups at once").rect;
    let types = h.find_prefix("AIRCRAFT TYPES").rect;
    assert!(
        pack.top() < waves.top() && waves.top() < types.top(),
        "Groups at once sits in Pack, and the settings follow under it"
    );
    assert!((pack.left() - types.left()).abs() < 1.0, "one column");
    let label = if crate::aircraft::country_is_nato(h.app.country) == Some(false) {
        "Add DPRK fighters"
    } else {
        "Add NATO fighters"
    };
    h.click(label);
    let n = h.app.map_fighters.as_ref().map_or(0, |l| l.spots.len());
    assert!(n > 0, "no fighters placed: {}", h.status());
    h.tab("Forces");
    assert!(h.has_prefix("DPRK · "), "card meta: {:?}", h.labels());
    assert!(h.has("Reposition"));
    let card_title = h
        .all("Automatic Fighters")
        .into_iter()
        .find(|n| n.rect.left() > shell::RAIL_W + 1.0)
        .expect("fighter card title");
    let remove = h
        .all("Remove")
        .into_iter()
        .min_by(|a, b| {
            (a.rect.center().y - card_title.rect.center().y)
                .abs()
                .total_cmp(&(b.rect.center().y - card_title.rect.center().y).abs())
        })
        .expect("Remove on the card");
    h.click_at(remove.rect.center());
    assert!(h.app.map_fighters.is_none());
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.map_fighters.as_ref().map_or(0, |l| l.spots.len()), n);
    h.click("Reposition");
    assert!(h.app.map_fighters.is_some(), "{}", h.status());
}

#[test]
fn fighter_flights_can_be_edited_in_the_preview() {
    let mut h = Harness::new("fighteredit");
    h.tab("Fighter Pack");
    let sizes = |h: &Harness| crate::flights::preview_flights(&h.app.fighter_flight_config())
        .iter()
        .map(|f| f.seats.len())
        .collect::<Vec<_>>();
    let before = sizes(&h);
    assert!(!h.has("Reset all flights"));
    h.app.fighter_overrides = vec![crate::flights::FlightOverride {
        size: Some(2),
        low_m: Some(2500.0),
        ..Default::default()
    }];
    h.settle();
    let after = sizes(&h);
    assert_eq!(after[0], 2);
    assert_eq!(&after[1..], &before[1..]);
    let flights = crate::flights::preview_flights(&h.app.fighter_flight_config());
    assert_eq!(flights[0].seats[0].0, 2500.0);
    assert!(h.has("Reset all flights"));
    assert!(h.has("Reset"), "the edited flight has its own Reset");
    h.click("Reset all flights");
    assert!(h.app.fighter_overrides.is_empty());
}

#[test]
fn tasking_library_opens_in_the_center() {
    let mut h = Harness::new("stagepackage");
    h.tab("Forces");
    for title in ["GROUND UNITS", "AIRCRAFT", "AUTOMATIC FIGHTERS", "AIR SUPPORT"] {
        assert!(h.has(title), "{title}: {:?}", h.labels());
    }
    let ground = h.find("GROUND UNITS").rect;
    let aircraft = h.find("AIRCRAFT").rect;
    let build = h.find("BUILD FORCES").rect;
    assert!(ground.left() < aircraft.left() && aircraft.left() < build.left(), "ground, aircraft, build");
    // The library lists the packages in its folder; the built-in packages
    // are gone.
    let folder = h.out("library_folder");
    std::fs::create_dir_all(&folder).unwrap();
    let package = crate::airtask::build_sortie(
        &crate::airtask::builtin_library()[0],
        (150_000.0, 150_000.0),
    )
    .expect("strike package");
    std::fs::write(folder.join("Folder Alert.Group"), serialize_group(&package)).unwrap();
    h.app.library_folder = folder.display().to_string();
    h.tab("Air Support Library");
    assert!(h.has("MISSIONS"), "the library lists the missions it set up");
    assert!(h.has("FROM THE FOLDER"));
    assert!(h.has("Open package…"));
    for def in crate::airtask::builtin_library() {
        assert!(!h.has(def.name), "{} is not listed", def.name);
    }
    assert!(!h.has("F-80C HVAR strike"), "no built-in package in the middle");
    h.click("Folder Alert");
    assert!(
        h.app.map_missions.is_empty(),
        "a package is not placed until the mission is set"
    );
    assert!(h.app.air_draft.is_some());
    assert!(h.has("Fighter Sweep"));
    assert!(h.has("Strike"));
    h.click("Strike");
    assert!(h.has("Set mission area ›"), "no area drawn yet");
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(100_000.0, 100_000.0, 200_000.0, 200_000.0);
    h.settle();
    assert!(h.has("Pick on the map"));
    assert!(h.has("Imported units"));
    assert!(h.has("Home base"));
    assert!(h.has("Add to mission and set timing"));
    assert!(h.has("Make the target a NATO objective"), "strike targets can count on Objectives");
}

#[test]
fn library_folder_strike_package_flies_a_cap_and_can_be_removed() {
    let mut h = Harness::new("foldercap");
    h.app.terrain_apply = false;
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(100_000.0, 100_000.0, 200_000.0, 200_000.0);
    let folder = h.out("library_cap");
    std::fs::create_dir_all(&folder).unwrap();
    let f51 = crate::airtask::builtin_library()
        .iter()
        .find(|def| def.id == "f51_cas")
        .unwrap();
    let package = crate::airtask::build_sortie(f51, (150_000.0, 150_000.0)).expect("strike");
    assert!(!crate::template::is_cap_group(&package), "the file is a strike package");
    std::fs::write(folder.join("Folder F51.Group"), serialize_group(&package)).unwrap();
    h.app.library_folder = folder.display().to_string();
    h.tab("Air Support Library");
    h.click("Folder F51");
    assert!(h.app.air_draft.is_some(), "{}", h.status());
    h.click("Fighter Sweep");
    // Add to mission and Close draft sit on the mission row, right of Strike.
    let strike = h.find("Strike").rect;
    let set = h.find("Add to mission and set timing");
    let remove = h.find("Close draft").rect;
    assert!((set.rect.center().y - strike.center().y).abs() < 4.0, "same row");
    assert!(set.rect.left() > strike.right() && remove.left() > set.rect.right());
    assert!(set.disabled, "waits for a CAP point");
    // A CAP point over friendly ground, as the map pick sets it.
    h.app.air_draft.as_mut().unwrap().targets = vec![map::StrikeObjective {
        label: "Friendly ground".into(),
        class: crate::template::StrikeTargetClass::Tanks,
        x: 120_000.0,
        z: 150_000.0,
        may_not_spawn: false,
    }];
    h.settle();
    assert!(h.has("CAP point"), "the picked point is listed");
    assert!(h.has("Friendly ground · 120.0, 150.0 km"), "{:?}", h.labels());
    h.click("Add to mission and set timing");
    assert_eq!(h.app.map_missions.len(), 1, "{}", h.status());
    let mission = &h.app.map_missions[0];
    assert!(crate::template::is_cap_group(&mission.root), "built as a CAP");
    assert!(mission.air_path.is_none(), "the strike file's text is not used");
    let mut planes = 0;
    mission.root.for_each(&mut |e| {
        if e.block_type == "Plane" {
            planes += 1;
        }
    });
    assert_eq!(planes, 4, "the file's four F-51Ds fly the CAP");
    // Open it again in the library; Remove takes it off the map, Ctrl Z brings it back.
    h.tab("Air Support Library");
    let title = format!("1 · {}", h.app.map_missions[0].name);
    let card = h.find(&title).rect;
    h.click_at(card.center());
    assert_eq!(h.app.air_draft.as_ref().and_then(|d| d.editing), Some(0));
    h.click("Remove from mission");
    assert!(h.app.map_missions.is_empty(), "{}", h.status());
    assert!(h.app.air_draft.is_none());
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.map_missions.len(), 1, "Ctrl Z brings the mission back");
}

/// Two NATO CAPs from a folder strike package, set up through the library.
fn two_folder_caps(h: &mut Harness) {
    h.app.terrain_apply = false;
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(100_000.0, 100_000.0, 200_000.0, 200_000.0);
    let folder = h.out("library_caps");
    std::fs::create_dir_all(&folder).unwrap();
    let f51 = crate::airtask::builtin_library()
        .iter()
        .find(|def| def.id == "f51_cas")
        .unwrap();
    let package = crate::airtask::build_sortie(f51, (150_000.0, 150_000.0)).expect("strike");
    std::fs::write(folder.join("Folder F51.Group"), serialize_group(&package)).unwrap();
    h.app.library_folder = folder.display().to_string();
    for z in [140_000.0, 160_000.0] {
        h.tab("Air Support Library");
        h.click("Folder F51");
        h.click("Fighter Sweep");
        h.app.air_draft.as_mut().unwrap().targets = vec![map::StrikeObjective {
            label: "Friendly ground".into(),
            class: crate::template::StrikeTargetClass::Tanks,
            x: 120_000.0,
            z,
            may_not_spawn: false,
        }];
        h.settle();
        h.click("Add to mission and set timing");
    }
    assert_eq!(h.app.map_missions.len(), 2, "{}", h.status());
}

#[test]
fn a_cap_home_change_sticks_when_you_click_off_the_mission() {
    let mut h = Harness::new("caphome");
    two_folder_caps(&mut h);
    // Rear of the area: NATO's south-east corner.
    let wp5 = crate::template::waypoint_xz(&h.app.map_missions[0].root, 5).unwrap();
    assert_eq!(wp5, (100_000.0, 200_000.0), "NATO RTB starts at the south-east corner");
    h.tab("Air Support Library");
    let title = format!("1 · {}", h.app.map_missions[0].name);
    let card = h.find(&title).rect;
    h.click_at(card.center());
    assert_eq!(h.app.air_draft.as_ref().and_then(|d| d.editing), Some(0));
    assert_eq!(h.app.air_draft.as_ref().unwrap().home, map::PackageHome::Rear);
    h.app
        .set_package_home(map::PackageHome::Point { x: 130_000.0, z: 120_000.0 });
    // Click off: the other mission, then another page. No Set Activation Logic.
    let other = format!("2 · {}", h.app.map_missions[1].name);
    let card = h.find(&other).rect;
    h.click_at(card.center());
    h.tab("Forces");
    let wp5 = crate::template::waypoint_xz(&h.app.map_missions[0].root, 5).unwrap();
    assert_eq!(wp5, (130_000.0, 120_000.0), "the RTB point kept the change");
    // Reopened, the home is the picked point again.
    h.tab("Air Support Library");
    let card = h.find(&title).rect;
    h.click_at(card.center());
    assert_eq!(
        h.app.air_draft.as_ref().unwrap().home,
        map::PackageHome::Point { x: 130_000.0, z: 120_000.0 }
    );
    h.key_with(Key::Z, CTRL);
    let wp5 = crate::template::waypoint_xz(&h.app.map_missions[0].root, 5).unwrap();
    assert_eq!(wp5, (100_000.0, 200_000.0), "Ctrl Z puts the RTB point back");
}

#[test]
fn clicking_a_timeline_bar_selects_its_mission() {
    let mut h = Harness::new("timelinepick");
    two_folder_caps(&mut h);
    h.tab("Activation");
    h.app.air_selected = Some(0);
    h.settle();
    let title = h.find("TIMELINE").rect;
    // Rows are 28 px apart (the minimum click target), 4 px under the top.
    let mut picked = None;
    for dy in 0..60 {
        let y = title.bottom() + dy as f32;
        h.click_at(Pos2::new(title.left() + 60.0, y + 28.0));
        if h.app.air_selected == Some(1) {
            picked = Some(y);
            break;
        }
    }
    assert!(picked.is_some(), "a click on the second bar selects mission 2");
    // The whole 28 px row selects it, not only the bar.
    let y = picked.unwrap();
    let mut hits = 0;
    for dy in 0..28 {
        h.app.air_selected = Some(0);
        h.click_at(Pos2::new(title.left() + 60.0, y + 28.0 + dy as f32));
        if h.app.air_selected == Some(1) {
            hits += 1;
        }
    }
    assert!(hits >= 20, "the row is a tall target ({hits} of 28 px)");
}

#[test]
fn activation_shows_one_launch_chance_and_real_preference_odds() {
    let mut h = Harness::new("prefodds");
    two_folder_caps(&mut h);
    // An older file: 20% skip and 80% launch is 64% overall.
    h.app.air_options.quiet_pct = 20;
    h.app.air_options.zone_chance_pct = 80;
    h.tab("Activation");
    h.app.air_selected = Some(0);
    h.settle();
    assert!(h.has("Overall launch chance, percent"));
    assert!(!h.has("Skip a turn, percent") && !h.has("Launch chance, percent"));
    assert_eq!(overall_launch_pct(&h.app.air_options), 64);
    // On the slot timeline: slots instead of a first wait; Preference picks
    // between sorties that share a slot.
    assert!(h.has("Preference") && !h.has("Draw chance"));
    assert!(h.has("Launches per slot (0 = all)"));
    assert!(h.has("Active at Once"));
    h.app.air_options.one_at_a_time = true;
    h.settle();
    assert!(!h.has("Active at Once"));
    assert!(h.has("One package in the air at a time, NATO and DPRK together."));
    h.app.air_options.one_at_a_time = false;
    h.settle();
    assert!(h.has("Time slot, minutes") && !h.has("First wait, minutes"));
    assert!(h.has("Drop on the timeline") && h.has("Rear"));
    // With a check zone every mark is one draw among all of them.
    h.app.air_options.trigger = crate::airtask::AirTrigger::Zone;
    h.settle();
    assert!(h.has("Preference") && h.has("First wait, minutes"));
    assert!(
        h.has("Its mark shares a minute with other missions. Only one flies at a shared mark: this one 50% of the time.")
            || h.labels().iter().any(|l| l.contains("this one 50% of the time")),
        "{:?}",
        h.labels()
    );
    h.app.map_missions[0].air_weight = 10;
    h.settle();
    assert!(
        h.labels()
            .iter()
            .any(|l| l.contains("this one 67% of the time")),
        "{:?}",
        h.labels()
    );
    assert!(!h.has("1 in 5"));
}

#[test]
fn update_swaps_a_missions_package_and_keeps_its_plan() {
    let mut h = Harness::new("updatepkg");
    two_folder_caps(&mut h);
    let folder = std::path::PathBuf::from(&h.app.library_folder);
    let def = |id: &str| {
        crate::airtask::builtin_library()
            .iter()
            .find(|d| d.id == id)
            .unwrap()
            .clone()
    };
    let f80 = crate::airtask::build_sortie(&def("f80_strike"), (150_000.0, 150_000.0)).unwrap();
    let f80_path = folder.join("Folder F80.Group");
    std::fs::write(&f80_path, serialize_group(&f80)).unwrap();
    let il10 = crate::airtask::build_sortie(&def("il10_strike"), (150_000.0, 150_000.0)).unwrap();
    let il10_path = folder.join("Folder IL10.Group");
    std::fs::write(&il10_path, serialize_group(&il10)).unwrap();
    h.app.map_missions[0].air_slots = vec![3];
    h.app.map_missions[0].air_weight = 7;
    let before = h.app.map_missions[0].clone();
    h.tab("Air Support Library");
    h.app.air_selected = Some(0);
    h.settle();
    assert!(h.has("Update"));
    // The other side's package is refused.
    let root = load_group(&il10_path).unwrap();
    assert!(!h.app.update_mission_from_package(0, &il10_path, root));
    assert!(h.status().contains("other side"), "{}", h.status());
    // The F-80 package takes over the CAP and keeps its place and plan.
    let root = load_group(&f80_path).unwrap();
    assert!(h.app.update_mission_from_package(0, &f80_path, root), "{}", h.status());
    h.settle();
    assert_eq!(h.app.map_missions.len(), 2);
    let after = &h.app.map_missions[0];
    assert_eq!(after.name, before.name);
    assert_eq!(after.air_path.as_deref(), None, "a CAP built from a strike file keeps no file text");
    assert!((after.target_x - before.target_x).abs() < 1.0 && (after.target_z - before.target_z).abs() < 1.0);
    assert_eq!(after.air_slots, vec![3]);
    assert_eq!(after.air_weight, 7);
    assert_eq!(after.target_label, "Patrol");
    let mut models = Vec::new();
    after.root.for_each(&mut |e| {
        if e.block_type == "Plane" {
            models.push(e.property("Model").unwrap_or("").to_string());
        }
    });
    assert!(models.iter().all(|m| m.contains("f80")), "{models:?}");
}

#[test]
fn laid_out_launches_finish_before_the_match_ends_but_hand_placed_ones_may_not() {
    let mut h = Harness::new("lateslots");
    two_folder_caps(&mut h);
    h.tab("Activation");
    // A 60 minute CAP in a 3 h match: 85 % of it (51 min) must fit, so its
    // last slot starts at 2 h (slot 12), not 2 h 50.
    h.app.map_missions[0].cap_minutes = 60;
    assert_eq!(map::last_slot(&h.app.air_options, &h.app.map_missions[0]), 12);
    // Placed by hand it may still go to the very end.
    h.app.map_missions[0].air_slots = vec![17];
    assert_eq!(map::sortie_slots(&h.app.air_options, &h.app.map_missions[0]), vec![17]);
    h.app.map_missions[0].air_runs = 3;
    h.app.map_missions[0].air_slots.clear();
    h.app.air_selected = Some(0);
    h.settle();
    h.click("Rear");
    assert_eq!(h.app.map_missions[0].air_slots, vec![10, 11, 12]);
    // Dragging a slot's column moves every launch in it, and its count.
    h.app.map_missions[0].air_runs = 1;
    h.app.map_missions[0].air_slots = vec![0];
    h.app.map_missions[1].air_slots = vec![0];
    h.app.air_options.set_launches_in_slot(0, 1);
    h.app.move_slot_column(0, 4);
    assert_eq!(h.app.map_missions[0].air_slots, vec![4]);
    // A column can go to the last slot too.
    h.app.move_slot_column(4, 17);
    assert_eq!(h.app.map_missions[1].air_slots, vec![17]);
    h.app.move_slot_column(17, 4);
    assert_eq!(h.app.map_missions[1].air_slots, vec![4]);
    assert_eq!(h.app.air_options.launches_in_slot(4), 1);
    assert_eq!(h.app.air_options.launches_in_slot(0), 0);
}

#[test]
fn a_slot_that_draws_one_takes_one_place() {
    let mut h = Harness::new("slotplaces");
    two_folder_caps(&mut h);
    for m in h.app.map_missions.iter_mut() {
        m.eastern = false;
        m.air_slots = vec![0];
    }
    h.app.air_options.nato_active = 1;
    let occupancy = |h: &Harness| {
        let options = &h.app.air_options;
        let flights = flight_estimates(&h.app.map_missions);
        let schedules = timer_schedules(options, &h.app.map_missions, &flights);
        let draws = slot_draws(options, &h.app.map_missions);
        slot_occupancy(
            options,
            &h.app.map_missions,
            &flights,
            &schedules,
            &draws,
            airtask::slot_len_secs(options),
        )
    };
    // Both launch from slot 0 with room for one: the second misses.
    let (misses, flown) = occupancy(&h);
    assert_eq!(misses.len(), 1);
    assert_eq!(flown.len(), 1);
    // The slot draws one of them: one place taken, nobody misses.
    h.app.air_options.set_launches_in_slot(0, 1);
    let (misses, flown) = occupancy(&h);
    assert!(misses.is_empty(), "{misses:?}");
    assert_eq!(flown.len(), 1);
    // A package left out of the mission takes no place at all.
    h.app.air_options.set_launches_in_slot(0, 0);
    h.app.map_missions[0].air_enabled = false;
    let (misses, _) = occupancy(&h);
    assert!(misses.is_empty(), "{misses:?}");
}

#[test]
fn a_shared_slot_picks_by_preference() {
    assert!((drawn_chance(&[2.0, 8.0], 0, 1) - 0.2).abs() < 1e-9);
    assert!((drawn_chance(&[2.0, 8.0], 1, 1) - 0.8).abs() < 1e-9);
    assert!((drawn_chance(&[2.0, 8.0], 0, 2) - 1.0).abs() < 1e-9);
    assert!((drawn_chance(&[1.0, 1.0, 1.0], 2, 2) - 2.0 / 3.0).abs() < 1e-9);
    let mut h = Harness::new("slotdraw");
    two_folder_caps(&mut h);
    h.tab("Activation");
    for m in h.app.map_missions.iter_mut() {
        m.eastern = false;
    }
    h.app.map_missions[0].air_weight = 2;
    h.app.map_missions[1].air_weight = 8;
    h.app.air_selected = Some(0);
    h.settle();
    // Both launch until the slot is told to launch one.
    assert!(h.labels().iter().any(|l| l.contains("every launch there flies")), "{:?}", h.labels());
    h.app.air_options.set_launches_in_slot(0, 1);
    h.settle();
    let draws = slot_draws(&h.app.air_options, &h.app.map_missions);
    assert_eq!(draws.len(), 1);
    let chances: Vec<f64> = draws[0].members.iter().map(|m| m.2).collect();
    assert!((chances[0] - 0.2).abs() < 1e-9 && (chances[1] - 0.8).abs() < 1e-9);
    assert!(
        h.labels().iter().any(|l| l.starts_with("Chance to be picked in its shared slots: 1 min 20%")),
        "{:?}",
        h.labels()
    );
}

#[test]
fn sorties_drop_onto_time_slots_and_share_a_slot_thirty_seconds_apart() {
    let mut h = Harness::new("timeslots");
    two_folder_caps(&mut h);
    h.tab("Activation");
    // 3 hours in 10 minute slots.
    assert_eq!(crate::airtask::slot_count(&h.app.air_options), 18);
    assert!(h.has("18 time slots. A sortie in a slot launches at its start."));
    // Both new sorties sit in the first slot: one at 1:00, the next 30 s on.
    h.app.air_selected = Some(0);
    h.settle();
    assert!(
        h.has("Launches at 1 min. Generate builds 1 flight on this path."),
        "{:?}",
        h.labels()
    );
    let flights = flight_estimates(&h.app.map_missions);
    let marks = timer_schedules(&h.app.air_options, &h.app.map_missions, &flights);
    assert_eq!(marks, vec![vec![60.0], vec![90.0]]);
    // Three launches dropped at the rear, then evenly. The CAP's shift
    // (85 % of it) must fit before the match ends, so the last slot is 16.
    h.app.map_missions[0].air_runs = 3;
    h.app.map_missions[0].air_slots.clear();
    h.settle();
    assert_eq!(map::last_slot(&h.app.air_options, &h.app.map_missions[0]), 16);
    h.click("Rear");
    assert_eq!(h.app.map_missions[0].air_slots, vec![14, 15, 16]);
    h.click("Even");
    h.settle();
    assert_eq!(h.app.map_missions[0].air_slots, vec![0, 8, 16]);
    assert!(
        h.has("Launches at 1 min, 1 h 20, 2 h 40. Generate builds 3 flights on this path."),
        "{:?}",
        h.labels()
    );
    // A block moved by hand keeps its slot.
    h.app.map_missions[0].air_slots = vec![0, 4, 16];
    h.settle();
    let flights = flight_estimates(&h.app.map_missions);
    let marks = timer_schedules(&h.app.air_options, &h.app.map_missions, &flights);
    assert_eq!(marks[0], vec![60.0, 2_400.0, 9_600.0]);
}

#[test]
fn remove_closes_a_package_that_is_not_placed() {
    let mut h = Harness::new("closepackage");
    let folder = h.out("library_close");
    std::fs::create_dir_all(&folder).unwrap();
    let package = crate::airtask::build_sortie(
        &crate::airtask::builtin_library()[1],
        (150_000.0, 150_000.0),
    )
    .expect("strike");
    std::fs::write(folder.join("Folder Strike.Group"), serialize_group(&package)).unwrap();
    h.app.library_folder = folder.display().to_string();
    h.tab("Air Support Library");
    h.click("Folder Strike");
    assert!(h.app.air_draft.is_some());
    h.click("Close draft");
    assert!(h.app.air_draft.is_none());
    assert!(h.status().contains("not placed"), "{}", h.status());
}

#[test]
fn tasking_objectives_list_placed_units() {
    let mut h = Harness::new("objectives");
    h.tab("Mission Tasking");
    h.tab("Objectives");
    // Left: each side's objective lists the other side's forces, then the sliders.
    assert!(h.has("NATO objective") && h.has("DPRK objective"), "{:?}", h.labels());
    assert!(h.has("NATO must destroy these DPRK forces"));
    assert!(h.has("DPRK must destroy these NATO forces"));
    assert!(h.has("No DPRK units placed.") && h.has("No NATO units placed."));
    assert!(h.has("No DPRK missions.") && h.has("No NATO automatic fighters placed."));
    for label in [
        "DPRK placed units to destroy",
        "DPRK mission aircraft to destroy",
        "DPRK automatic fighters to destroy",
        "NATO placed units to destroy",
    ] {
        assert!(h.has(label), "{label}");
    }
    let nato_obj = h.find("NATO must destroy these DPRK forces").rect;
    let slider = h.find("DPRK placed units to destroy").rect;
    assert!(slider.top() > nato_obj.top(), "the sliders sit under the listings");
    // Right: only the map-target share, per side.
    assert!(h.has("MAP OBJECTIVES"));
    assert!(h.all("Map targets to destroy").len() >= 2, "one per side");
    assert!(!h.has("Automatic Fighters destroyed to achieve primary objective"));
    assert!(!h.has("Mission Aircraft destroyed to achieve primary objective"));
    assert!(h.has("Pick NATO targets"));
    assert!(h.has("Pick DPRK targets"));
    assert!(h.has("Clear all"));
    assert!(h.has("How the mission ends"));
    assert!(h.app.objective_defender_wins, "on by default");
    h.click("Defender wins if every raid fails");
    assert!(!h.app.objective_defender_wins);
    h.click("Defender wins if every raid fails");
    h.app.objective_nato_picks.push(crate::objectives::ObjectivePick {
        label: "Bridge".into(),
        x: 1.0,
        z: 2.0,
        positions: vec![(1.0, 2.0)],
    });
    h.app.objective_dprk_picks.push(crate::objectives::ObjectivePick {
        label: "Mine".into(),
        x: 3.0,
        z: 4.0,
        positions: vec![(3.0, 4.0)],
    });
    h.settle();
    h.click("Clear all");
    assert!(h.app.objective_nato_picks.is_empty());
    assert!(h.app.objective_dprk_picks.is_empty());
}

#[test]
fn reset_all_asks_before_it_clears() {
    let mut h = Harness::new("resetall");
    h.tab("Mission Tasking");
    h.app.objective_nato_pct = 50;
    h.app.custom_front_xz = vec![(1.0, 2.0), (3.0, 4.0)];
    h.app.tpl_folder = r"D:\Groups\Templates".into();
    h.app.army_folder = r"D:\Groups\Army".into();
    h.app.library_folder = r"D:\Groups\Library".into();
    h.app.harvest_db_dir = r"D:\Groups\Airfields".into();
    h.app.harvest_missions_dir = r"D:\Missions".into();
    h.app.harvest_cfg.radius_m = 4500.0;
    h.app.harvest_cfg.keep_ai_planes = true;
    h.app.settings_saved = h.app.settings_text();
    let settings = h.app.settings_text();
    h.settle();
    h.click("Reset all");
    assert!(h.app.confirm == Some(Confirm::ResetAll));
    h.key(Key::Escape);
    assert!(h.app.confirm.is_none());
    assert_eq!(h.app.objective_nato_pct, 50);
    assert_eq!(h.app.custom_front_xz.len(), 2);
    h.click("Reset all");
    let clear = h
        .all("Clear")
        .into_iter()
        .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .expect("confirm Clear");
    h.click_at(clear.rect.center());
    assert!(h.app.confirm.is_none());
    assert!(h.app.map_missions.is_empty());
    assert!(h.app.custom_front_xz.is_empty());
    assert_eq!(h.app.objective_nato_pct, 33);
    assert_eq!(h.app.objective_nato_mission, 0);
    assert!(h.has("Reset all"));
    // Settings are not part of the mission: they survive, and the Settings
    // page does not see the reset as an edit to save.
    assert_eq!(h.app.settings_text(), settings);
    assert_eq!(h.app.settings_saved, settings);
    h.tab("Settings");
    assert_eq!(h.app.settings_text(), settings);
    assert_eq!(h.app.settings_saved, settings);
}

#[test]
fn map_load_fighter_pack_uses_fighter_icons() {
    let mut h = Harness::new("loadfighters");
    h.tab("Map");
    h.wait_for_map();
    h.tab("Forces");
    h.app.fighter_waves = 2;
    h.app.fighter_fill = false;
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("TemplateExamples/Eastern_Fighters_Random_5pack_V6.Group");
    dialog::answer(vec![path]);
    h.click("Load DPRK…");
    let layout = h.app.map_fighters.as_ref().expect(&h.status());
    assert!(layout.eastern);
    let w1 = layout.spots.iter().filter(|s| s.wave == 1).count();
    let w2 = layout.spots.iter().filter(|s| s.wave == 2).count();
    assert_eq!((w1, w2), (5, 5), "{}", h.status());
    assert_eq!(h.app.map_imported_fighters.len(), 2);
    // A loaded pack written with AI RTB on is stamped with it off, so its
    // fighters go through the cleanup's delete instead of landing anywhere.
    let packs = h.app.build_map_fighter_packs().unwrap();
    let mut rtb = Vec::new();
    for pack in &packs {
        pack.root.for_each(&mut |e| {
            if e.block_type == "Plane" {
                rtb.push(e.property("AiRTBDecision").unwrap_or("").to_string());
            }
        });
    }
    assert!(!rtb.is_empty());
    assert!(rtb.iter().all(|v| v == "0"), "{rtb:?}");
    h.tab("Forces");
    assert!(
        h.has_prefix("DPRK · "),
        "placed list shows: {:?}",
        h.labels()
    );
}

#[test]
fn map_load_over_unsaved_changes_asks_first() {
    let mut h = Harness::new("mapdirty");
    h.tab("Map");
    h.wait_for_map();
    let map = h.find("Korea map").rect;
    h.key(Key::Num5);
    h.click_at(map.center());
    assert!(h.app.is_dirty(AppMode::Map));
    h.click("Load base map…");
    assert!(h.app.confirm == Some(Confirm::LoadBaseMap));
    h.key(Key::Escape);
    assert!(h.app.confirm.is_none());
    assert_eq!(h.app.east_objectives.len(), 1, "cancel keeps the map");
}

#[test]
fn map_terrain_readout_under_the_pointer() {
    let mut h = Harness::new("readout");
    h.tab("Map");
    h.wait_for_map();
    h.click("Terrain");
    h.click("Coverage");
    let map = h.find("Korea map").rect;
    h.move_to(map.center());
    h.settle();
    assert_eq!(
        h.app.terrain_readout().as_deref(),
        Some("Ground not measured")
    );
    // Measure the ground under the pointer, then the readout shows it.
    let (x, z) = h.app.map_hover_xz.expect("pointer over the map");
    let store = h.app.terrain_store.as_mut().expect("store loaded");
    let (i, j) = ((x / 100.0).floor() as usize, (z / 100.0).floor() as usize);
    for (a, b) in [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)] {
        store.set_node(a, b, 321.0);
    }
    h.settle();
    assert_eq!(
        h.app.terrain_readout().as_deref(),
        Some("Ground 321 m · 100 m grid")
    );
}

impl Harness {
    /// Press the primary button at `from`, move to `to` in steps, but keep it held.
    fn press_and_move(&mut self, from: Pos2, to: Pos2) {
        self.move_to(from);
        let mods = self.mods;
        self.step(vec![Event::PointerButton {
            pos: from,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: mods,
        }]);
        for k in 1..=6 {
            self.move_to(from + (to - from) * (k as f32 / 6.0));
        }
    }

    fn release_at(&mut self, pos: Pos2) {
        let mods = self.mods;
        self.step(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: mods,
        }]);
        self.settle();
    }
}

// ── Side markers (README §8) ──────────────────────────────────────────────

/// Opaque pixels in row `y`.
fn row_fill(img: &egui::ColorImage, y: usize) -> usize {
    let w = img.size[0];
    (0..w).filter(|&x| img.pixels[y * w + x].a() > 128).count()
}

/// The row holding the most of the icon; for a level fighter that is the wing.
fn widest_row(img: &egui::ColorImage) -> usize {
    (0..img.size[1])
        .max_by_key(|&y| row_fill(img, y))
        .unwrap_or(0)
}

/// Share of the icon's opaque pixels in the left half.
fn left_share(img: &egui::ColorImage) -> f32 {
    let [w, h] = img.size;
    let (mut left, mut all) = (0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            if img.pixels[y * w + x].a() > 128 {
                all += 1;
                left += usize::from(x < w / 2);
            }
        }
    }
    left as f32 / all.max(1) as f32
}

#[test]
fn side_marker_fighters_point_north_before_facing() {
    // `Side::facing_rad` turns DPRK by 180° and leaves NATO as drawn, which
    // is only right if both textures point north. The SVGs are drawn
    // diagonally (DPRK north-west, NATO north-east), so the rasterizer turns
    // them: afterwards the wing is forward of the middle and the plane is
    // left-right symmetric.
    for (eastern, name, bytes) in [
        (
            true,
            "EasternFighter",
            &include_bytes!("../assets/EasternFighter.svg")[..],
        ),
        (
            false,
            "NatoFighter",
            &include_bytes!("../assets/NatoFighter.svg")[..],
        ),
    ] {
        // Turned level, the wing spans a row far wider than anything in the
        // diagonal original.
        let raw = rasterize_svg(bytes, 64);
        let img = fighter_svg_north(eastern, 64);
        let (raw_w, img_w) = (
            row_fill(&raw, widest_row(&raw)),
            row_fill(&img, widest_row(&img)),
        );
        eprintln!("{name}: widest row raw {raw_w}, turned {img_w}");
        assert!(
            img_w as f32 >= raw_w as f32 * 1.15,
            "{name}: turning did not level the wing ({raw_w} → {img_w} px)"
        );
        let row = widest_row(&img);
        assert!(
            row < img.size[1] / 2,
            "{name}: widest row {row} of {} is not in the top half",
            img.size[1]
        );
        let share = left_share(&img);
        assert!(
            (share - 0.5).abs() < 0.03,
            "{name}: {share} of the icon is left of centre"
        );
    }
    assert_eq!(shell::Side::Nato.facing_rad(), 0.0);
    assert!((shell::Side::Dprk.facing_rad() - std::f32::consts::PI).abs() < 1e-6);
}

#[test]
fn map_tool_icons_are_painted_inside_their_box() {
    // Painted line icons (mockup 2f), not font glyphs: each has strokes that
    // stay inside the 24-unit viewBox the painter scales to 18 px.
    use shell::ToolIcon::*;
    for icon in [
        Select, Front, Salient, Arrow, Objective, AirStart, Undo, Redo,
    ] {
        let paths = shell::tool_icon_paths(icon);
        assert!(!paths.is_empty(), "{icon:?} has no strokes");
        for (pts, _) in paths {
            assert!(
                pts.len() >= 2,
                "{icon:?} has a stroke with {} points",
                pts.len()
            );
            for p in pts {
                assert!(
                    (1.0..=23.0).contains(&p.x) && (1.0..=23.0).contains(&p.y),
                    "{icon:?} point {p:?} outside the box"
                );
            }
        }
    }
    let icons: Vec<_> = MAP_TOOLS.iter().map(|t| t.1).collect();
    assert_eq!(
        icons[4], icons[5],
        "both objective tools use the flag, tinted by side"
    );
}

#[test]
fn side_marker_textures_are_registered_at_startup() {
    let h = Harness::new("sidetex");
    let tex = shell::side_textures(&h.ctx).expect("side textures registered on the first frame");
    // Cropped to the plane (no ring), square, and large enough to stay crisp.
    for t in &tex {
        let [w, h] = t.size();
        assert_eq!(w, h, "side marker texture is square");
        assert!(w >= 48, "side marker texture is {w} px");
    }
}

// ── Map: front strokes, tool switching, line clears (README §6.2, §6.3) ──

#[test]
fn map_front_strokes_undo_redo_and_escape_mid_drag() {
    let mut h = Harness::new("frontstrokes");
    h.tab("Map");
    h.wait_for_map();
    let map = h.find("Korea map").rect;
    let at = |dx: f32| map.center() + Vec2::new(dx, 0.0);
    h.key(Key::Num2);
    // Two clicks: two strokes of one point each.
    h.click_at(at(-200.0));
    h.click_at(at(-170.0));
    assert_eq!(h.app.custom_front_xz.len(), 2);
    assert_eq!(h.app.undo_label().as_deref(), Some("Drew front line"));
    h.key_with(Key::Z, CTRL);
    assert_eq!(
        h.app.custom_front_xz.len(),
        1,
        "Ctrl Z takes back the last click"
    );
    h.key_with(Key::Y, CTRL);
    assert_eq!(h.app.custom_front_xz.len(), 2, "Ctrl Y puts it back");

    // A drag is one stroke, however many points it adds.
    h.drag(at(-140.0), at(-20.0));
    let after_drag = h.app.custom_front_xz.len();
    assert!(after_drag > 3, "the drag added points: {after_drag}");
    h.key_with(Key::Z, CTRL);
    assert_eq!(
        h.app.custom_front_xz.len(),
        2,
        "one Ctrl Z drops the whole drag"
    );
    h.key_with(Key::Y, CTRL);
    assert_eq!(h.app.custom_front_xz.len(), after_drag);

    // Esc during a drag drops that drag's points and returns to Select; the
    // rest of the drag moves nothing (not the AO either).
    let ao = h.app.front_aabb;
    h.press_and_move(at(0.0), at(60.0));
    assert!(
        h.app.custom_front_xz.len() > after_drag,
        "points are being added"
    );
    h.key(Key::Escape);
    assert_eq!(
        h.app.custom_front_xz.len(),
        after_drag,
        "Esc dropped the drag in progress"
    );
    assert!(h.app.map_drawing_mode == MapDrawingMode::None);
    h.move_to(at(120.0));
    h.release_at(at(120.0));
    assert_eq!(h.app.custom_front_xz.len(), after_drag);
    assert!(
        h.app.front_aabb == ao,
        "the cancelled drag did not draw an AO"
    );

    // Esc with no drag keeps the finished front.
    h.key(Key::Num2);
    h.key(Key::Escape);
    assert_eq!(h.app.custom_front_xz.len(), after_drag);

    // The palette's Undo does what Ctrl Z does, and says what it undoes.
    let undo = h.find("Undo: Drew front line");
    h.click_at(undo.rect.center());
    assert_eq!(h.app.custom_front_xz.len(), 2);
}

#[test]
fn map_switching_tools_drops_a_half_drawn_mark() {
    let mut h = Harness::new("toolswitch");
    h.tab("Map");
    h.wait_for_map();
    let map = h.find("Korea map").rect;
    // Salient in progress, then key 4: dropped, like Esc.
    h.key(Key::Num3);
    h.click_at(map.center());
    h.click_at(map.center() + Vec2::new(30.0, 10.0));
    assert!(!h.app.current_salient.is_empty());
    h.key(Key::Num4);
    assert!(
        h.app.current_salient.is_empty(),
        "key 4 dropped the salient"
    );
    assert!(h.app.map_drawing_mode == MapDrawingMode::AttackArrow);
    // Arrow drag in progress, then key 3: the arrow is dropped and the rest
    // of that drag draws nothing with the new tool.
    h.press_and_move(map.center(), map.center() + Vec2::new(80.0, -40.0));
    assert!(h.app.attack_drag.is_some(), "arrow being dragged");
    h.key(Key::Num3);
    assert!(h.app.attack_drag.is_none(), "key 3 dropped the arrow");
    h.move_to(map.center() + Vec2::new(120.0, -40.0));
    h.release_at(map.center() + Vec2::new(120.0, -40.0));
    assert!(h.app.attack_arrows.is_empty());
    assert!(
        h.app.current_salient.is_empty(),
        "the old drag did not start a salient"
    );
    // Salient in progress, then the palette's Attack arrow tool: dropped too.
    h.click_at(map.center());
    h.click_at(map.center() + Vec2::new(30.0, 10.0));
    assert!(!h.app.current_salient.is_empty());
    h.click("Attack arrow");
    assert!(
        h.app.current_salient.is_empty(),
        "the palette dropped the salient"
    );
    assert!(h.app.map_drawing_mode == MapDrawingMode::AttackArrow);
}

#[test]
fn map_clear_lines_salients_and_arrows_undo() {
    let mut h = Harness::new("clearlines");
    h.tab("Map");
    h.wait_for_map();
    let map = h.find("Korea map").rect;
    h.key(Key::Num4);
    h.drag(map.center(), map.center() + Vec2::new(120.0, -60.0));
    h.drag(
        map.center() + Vec2::new(0.0, 40.0),
        map.center() + Vec2::new(120.0, -20.0),
    );
    assert_eq!(h.app.attack_arrows.len(), 2);
    h.key(Key::Num2);
    h.click_at(map.center() + Vec2::new(-200.0, 0.0));
    h.click_at(map.center() + Vec2::new(-150.0, 0.0));
    h.key(Key::Escape);
    h.click("Period");

    h.click("Clear arrows");
    assert!(h.app.attack_arrows.is_empty());
    assert_eq!(h.app.undo_label().as_deref(), Some("Cleared 2 arrows"));
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.attack_arrows.len(), 2, "Ctrl Z restores the arrows");
    assert_eq!(h.app.custom_front_xz.len(), 2, "and leaves the front alone");

    h.click("Clear lines");
    assert!(h.app.attack_arrows.is_empty() && h.app.custom_front_xz.is_empty());
    assert_eq!(
        h.app.undo_label().as_deref(),
        Some("Cleared the drawn front and 2 arrows")
    );
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.attack_arrows.len(), 2);
    assert_eq!(h.app.custom_front_xz.len(), 2);
    // The marks came back with them: Ctrl Z now undoes the last drawing.
    assert_eq!(h.app.undo_label().as_deref(), Some("Drew front line"));
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.custom_front_xz.len(), 1);
}

#[test]
fn map_undo_label_matches_what_ctrl_z_undoes() {
    let mut h = Harness::new("undolabel");
    h.tab("Map");
    h.wait_for_map();
    let map = h.find("Korea map").rect;
    h.key(Key::Num4);
    h.drag(map.center(), map.center() + Vec2::new(120.0, -60.0));
    h.key(Key::Num5);
    h.click_at(map.center() + Vec2::new(-80.0, 0.0));
    assert_eq!(
        h.app.map_tool_status(),
        None,
        "one-shot objective tool is back to Select"
    );
    // Clear the objective, then draw: the drawing is undone first, then the Clear.
    h.click("Layers");
    let top = h.find("UNIT AIMING MARKERS").rect.top();
    let clear = h
        .all("Clear DPRK")
        .into_iter()
        .find(|n| !n.disabled && n.rect.top() > top)
        .expect("objectives Clear DPRK");
    h.click_at(clear.rect.center());
    assert_eq!(
        h.app.undo_label().as_deref(),
        Some("Cleared 1 DPRK objectives")
    );
    h.key(Key::Num4);
    h.drag(
        map.center() + Vec2::new(0.0, 40.0),
        map.center() + Vec2::new(120.0, -20.0),
    );
    assert_eq!(h.app.attack_arrows.len(), 2);
    assert_eq!(h.app.undo_label().as_deref(), Some("Drew an attack arrow"));
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.attack_arrows.len(), 1);
    assert_eq!(
        h.app.undo_label().as_deref(),
        Some("Cleared 1 DPRK objectives")
    );
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.east_objectives.len(), 1, "then the Clear");
    assert_eq!(
        h.app.attack_arrows.len(),
        1,
        "without touching the older arrow"
    );
    // One history: the objective was placed after the first arrow.
    assert_eq!(h.app.undo_label().as_deref(), Some("Placed a DPRK objective"));
    h.key_with(Key::Z, CTRL);
    assert!(h.app.east_objectives.is_empty());
    assert_eq!(h.app.undo_label().as_deref(), Some("Drew an attack arrow"));
    // Ctrl Y walks forward again in the same order.
    h.key_with(Key::Y, CTRL);
    h.key_with(Key::Y, CTRL);
    assert_eq!(h.app.east_objectives.len(), 0, "the objective, then its Clear");
    h.key_with(Key::Y, CTRL);
    assert_eq!(h.app.attack_arrows.len(), 2, "then the second arrow");
}

#[test]
fn map_objective_tool_hint_is_short() {
    let mut h = Harness::new("objhint");
    h.tab("Map");
    h.key(Key::Num5);
    assert_eq!(
        h.app.map_tool_status().as_deref(),
        Some("Tool: DPRK aiming point · Click to place · Shift for more")
    );
    h.key(Key::Num6);
    assert_eq!(
        h.app.map_tool_status().as_deref(),
        Some("Tool: NATO aiming point · Click to place · Shift for more")
    );
}

#[test]
fn map_dock_tabs_fit_a_three_digit_reference_count() {
    let mut h = Harness::new("docktabs");
    h.tab("Map");
    h.app.map_refs = (0..123)
        .map(|i| crate::frontlines::MapRefGroup {
            path: PathBuf::from(format!("ref_{i}.Group")),
            entity: crate::ast::Il2Entity::new("Group"),
        })
        .collect();
    h.settle();
    let tabs: Vec<Node> = ["Period", "Layers", "References 123", "Terrain"]
        .iter()
        .map(|l| h.find(l))
        .collect();
    // One row of cells, left to right, filling the 288 px dock content.
    for pair in tabs.windows(2) {
        assert!(
            (pair[1].rect.top() - pair[0].rect.top()).abs() < 0.5,
            "{:?} is on another row",
            pair[1].label
        );
        assert!(
            (pair[1].rect.left() - pair[0].rect.right()).abs() < 0.5,
            "{:?} does not follow {:?}",
            pair[1].label,
            pair[0].label
        );
    }
    let span = tabs[3].rect.right() - tabs[0].rect.left();
    assert!(
        (287.0..=288.5).contains(&span),
        "tabs span {span} px, not the 288 px dock"
    );
    // Each label (bold, as when selected) with its count fits its cell with padding.
    for ((_, label, count), node) in MapDock::tabs(123).into_iter().zip(&tabs) {
        let need = shell::dock_tab_needed_width(&h.ctx, label, count);
        let cell = node.rect.width();
        assert!(
            need + 2.0 * shell::DOCK_TAB_PAD <= cell + 0.5,
            "{label} {count:?} needs {need} px of a {cell} px cell"
        );
    }
    h.click("References 123");
    assert!(h.app.map_dock == MapDock::References);
}

// ── Help (README §6.4) ────────────────────────────────────────────────────

#[test]
fn help_closes_on_escape_and_shortcuts_still_work() {
    let mut h = Harness::new("helpesc");
    h.key(Key::F1);
    assert!(h.app.help_open);
    h.key(Key::Escape);
    assert!(!h.app.help_open, "Esc closes Help");
    h.key_with(Key::Num1, CTRL);
    assert!(h.app.mode == AppMode::Map, "Ctrl 1 still switches to Map");
    h.key(Key::F1);
    assert!(h.app.help_open && h.app.help_topic == HelpTopic::Front);
}

/// Every non-ASCII character in the UI code and the manual (shown as Help)
/// must exist in a loaded font; a missing one draws as an empty box (✓ did).
#[test]
fn every_ui_glyph_is_in_a_loaded_font() {
    let h = Harness::new("glyphs");
    // The check itself works: U+2713 (check mark) is in none of the fonts.
    assert!(
        !h.ctx
            .fonts(|f| f.has_glyph(&egui::FontId::proportional(13.0), '\u{2713}'))
    );
    let mut missing = std::collections::BTreeSet::new();
    let sources = [
        include_str!("ui.rs"),
        include_str!("shell.rs"),
        include_str!("help.rs"),
        include_str!("../USER_MANUAL.md"),
    ];
    for text in sources {
        for line in text.lines().filter(|l| !l.trim_start().starts_with("//")) {
            for ch in line.chars().filter(|c| !c.is_ascii()) {
                let ok = h
                    .ctx
                    .fonts(|f| f.has_glyph(&egui::FontId::proportional(13.0), ch));
                if !ok {
                    missing.insert(ch);
                }
            }
        }
    }
    assert!(missing.is_empty(), "glyphs no loaded font has: {missing:?}");
}

/// No control spills out of a side panel (README §4 widths). An overflowing
/// row (the Airfield folder rows did) pushes egui into an unpainted gap.
#[test]
fn side_panel_controls_stay_inside_their_panel() {
    // (tab, left panel width, right panel width), after the 172 px rail.
    const PANELS: [(&str, f32, f32); 13] = [
        ("Template", 270.0, 304.0),
        ("Order of battle", 0.0, 360.0),
        ("Army Generator", 330.0, 300.0),
        ("Fighter Pack", 320.0, 0.0),
        ("Exclusive Activation", 290.0, 290.0),
        ("Airfields", 330.0, 0.0),
        ("Harvester", 300.0, 320.0),
        ("Map", 56.0, 304.0),
        ("Mission", 300.0, 304.0),
        ("Air Support Library", 290.0, 0.0),
        ("Activation", 290.0, 290.0),
        ("Objectives", 380.0, 0.0),
        ("Forces", 330.0, 0.0),
    ];
    let mut h = Harness::new("panelfit");
    let mut out = Vec::new();
    for (tab, left_w, right_w) in PANELS {
        h.tab(tab);
        let left = (shell::RAIL_W, shell::RAIL_W + left_w);
        let right = (SCREEN.x - right_w, SCREEN.x);
        for n in &h.nodes {
            let control = matches!(
                n.role,
                Role::Button
                    | Role::CheckBox
                    | Role::ComboBox
                    | Role::Slider
                    | Role::SpinButton
                    | Role::TextInput
            );
            if !control || n.rect.width() <= 0.0 || n.rect.top() < shell::HEADER_H {
                continue;
            }
            let x = n.rect.left();
            let inside = |(a, b): (f32, f32)| x >= a - 0.5 && x < b;
            if inside(left) && n.rect.right() > left.1 + 0.5 {
                out.push(format!(
                    "{tab} left: {:?} {:?} ends at {}",
                    n.label,
                    n.role,
                    n.rect.right()
                ));
            }
            if inside(right) && n.rect.right() > right.1 + 0.5 {
                out.push(format!(
                    "{tab} right: {:?} {:?} ends at {}",
                    n.label,
                    n.role,
                    n.rect.right()
                ));
            }
        }
    }
    assert!(
        out.is_empty(),
        "controls overflow their panel:\n{}",
        out.join("\n")
    );
}

/// A button label never wraps onto a second line ("Clear arrows" did in a
/// narrow add_enabled_ui child). Wrapped text makes the button ~44 px tall.
#[test]
fn button_labels_stay_on_one_line() {
    let mut h = Harness::new("onelinebuttons");
    let mut tall = Vec::new();
    for label in EVERY_PAGE {
        h.tab(label);
        if label == "Map" {
            for dock in ["Period", "Layers", "Terrain"] {
                h.click_prefix_if_present(dock);
                collect_tall_buttons(&h, &format!("Map › {dock}"), &mut tall);
            }
        }
        collect_tall_buttons(&h, label, &mut tall);
    }
    tall.sort();
    tall.dedup();
    assert!(
        tall.is_empty(),
        "buttons with wrapped labels:\n{}",
        tall.join("\n")
    );
}

/// Every page the rail and the Mission Tasking sections reach.
const EVERY_PAGE: [&str; 18] = [
    "Map",
    "Airfields",
    "Airfield Scramble",
    "Harvester",
    "Forces",
    "Template",
    "Order of battle",
    "Army Generator",
    "Air Support Library",
    "Activation",
    "Fighter Pack",
    "Exclusive Activation",
    "Activation Scramble",
    "Mission",
    "Objectives",
    "Weather",
    "Briefing",
    "Settings",
];

fn collect_tall_buttons(h: &Harness, tab: &str, out: &mut Vec<String>) {
    for n in &h.nodes {
        // Tree chips are 36 px by design; the Map dock tabs (40 px, top row
        // of the dock) are skipped. A wrapped label makes a button 40 px.
        let dock_tab = n.rect.top() < 100.0
            && ["Period", "Layers", "References", "Terrain"]
                .iter()
                .any(|t| n.label.starts_with(t));
        if n.role == Role::Button
            && !dock_tab
            && n.rect.height() > 36.5
            && !n.label.is_empty()
            && n.rect.width() < 200.0
        {
            out.push(format!(
                "{tab}: {:?} {}x{}",
                n.label,
                n.rect.width(),
                n.rect.height()
            ));
        }
    }
}

impl Harness {
    fn click_prefix_if_present(&mut self, prefix: &str) {
        if let Some(n) = self
            .nodes
            .iter()
            .find(|n| n.role == Role::Button && n.label.starts_with(prefix))
            .cloned()
        {
            self.click_at(n.rect.center());
            self.settle();
        }
    }
}

/// Terrain heights apply on export unless this session turns the switch off.
#[test]
fn terrain_heights_on_export_start_on() {
    let mut h = Harness::new("terrainon");
    assert!(h.app.terrain_apply, "Apply terrain heights starts on");
    h.tab("Map");
    h.wait_for_map();
    h.click_prefix_if_present("Terrain");
    let n = h.find("Apply terrain heights on export");
    assert_eq!(n.toggled, Some(true));
}

#[test]
fn map_lock_ao_blocks_empty_drag_and_reset() {
    let mut h = Harness::new("lockao");
    h.tab("Map");
    h.wait_for_map();
    let map = h.find("Korea map").rect;
    let full = h.app.front_aabb;
    h.drag(
        map.center() + Vec2::new(-80.0, -40.0),
        map.center() + Vec2::new(80.0, 40.0),
    );
    assert_ne!(h.app.front_aabb, full, "unlocked drag sets the AO");
    let locked_box = h.app.front_aabb;
    h.click("Lock AO");
    assert!(h.app.ao_locked);
    assert!(h.find("Reset AO").disabled, "Reset AO is off while locked");
    h.drag(
        map.center() + Vec2::new(-40.0, -20.0),
        map.center() + Vec2::new(40.0, 20.0),
    );
    assert_eq!(h.app.front_aabb, locked_box, "locked drag leaves the AO");
    h.click("Unlock AO");
    assert!(!h.app.ao_locked);
    h.click("Reset AO");
    assert_eq!(h.app.front_aabb, full);
}

#[test]
fn map_ao_resize_and_reset_are_undoable() {
    let mut h = Harness::new("aoresize");
    h.tab("Map");
    h.wait_for_map();
    let map = h.find("Korea map").rect;
    let full = h.app.front_aabb;
    h.drag(
        map.center() + Vec2::new(-80.0, -40.0),
        map.center() + Vec2::new(80.0, 40.0),
    );
    let resized = h.app.front_aabb;
    assert_ne!(resized, full, "unlocked drag sets the AO");
    assert_eq!(h.app.undo_label().as_deref(), Some("Resized AO"));
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.front_aabb, full, "Ctrl Z restores the AO");
    assert!(h.app.undo_label().is_none());

    h.drag(
        map.center() + Vec2::new(-80.0, -40.0),
        map.center() + Vec2::new(80.0, 40.0),
    );
    let resized = h.app.front_aabb;
    h.click("Reset AO");
    assert_eq!(h.app.front_aabb, full);
    assert_eq!(h.app.undo_label().as_deref(), Some("Reset AO"));
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.front_aabb, resized, "Ctrl Z restores the resized AO");
}

fn timeline_mission(
    name: &str,
    eastern: bool,
    weight: i32,
    runs: u32,
) -> super::map::PlacedMission {
    super::map::PlacedMission {
        name: name.to_string(),
        eastern,
        root: crate::ast::Il2Entity::new("Group"),
        target_x: 0.0,
        target_z: 0.0,
        start_x: 0.0,
        start_z: 0.0,
        ip_x: 0.0,
        ip_z: 0.0,
        target_label: "Patrol".into(),
        target_class: None,
        attacks: Vec::new(),
        keep_template_attack: false,
        sequence: 1,
        air_task: true,
        air_weight: weight,
        air_runs: runs,
        air_spread: crate::airtask::AirSpread::Even,
        air_start_min: crate::airtask::DEFAULT_START_MIN,
        air_slots: Vec::new(),
        air_enabled: true,
        air_path: None,
        hidden: false,
        cap_minutes: 0,
        strike_cover: Vec::new(),
        objective_mission: false,
    }
}

#[test]
fn timeline_route_uses_the_map_distance() {
    let mut strike = timeline_mission("Strike", true, 2, 1);
    strike.start_x = 0.0;
    strike.start_z = 0.0;
    strike.ip_x = 10_000.0;
    strike.ip_z = 0.0;
    strike.target_x = 10_000.0;
    strike.target_z = 10_000.0;
    let secs = super::mission_flight_secs(&strike);
    let meters = 10_000.0 + 10_000.0 + (10_000.0_f64.hypot(10_000.0));
    let expect = crate::airtask::flight_secs(meters, 100.0);
    assert!((secs - expect).abs() < 1.0, "{secs} vs {expect}");
}

/// Airfields › Airfields lists the fields in the area in its left column.
fn in_airbase_list(node: &Node) -> bool {
    node.rect.left() >= shell::RAIL_W - 0.5 && node.rect.left() < shell::RAIL_W + 330.0
}

// ── Mission Tasking sections and Send to ──────────────────────────────────

/// The app reopens on the page that was up when it closed: each page
/// change is written as `page=` with the settings, and reading that value
/// back opens the same page (Activation keeps its sub-mode). Reset all
/// stays on the page.
#[test]
fn the_app_reopens_on_the_last_page() {
    let mut h = Harness::new("lastpage");
    assert_eq!(h.app.view_key(), "template", "first launch");
    assert_eq!(h.app.view_saved, Some("template"), "written after the first frame");
    let mut keys = Vec::new();
    for (page, label, _) in NAV {
        h.tab(label);
        let key = h.app.view_key();
        assert_eq!(h.app.view_saved, Some(key), "{label} saved on the change");
        assert!(h.app.settings_file_text().ends_with(&format!("page={key}\n")));
        keys.push((key, page));
    }
    h.tab("Activation");
    h.click("Scramble");
    keys.push((h.app.view_key(), Page::Activation));
    h.tab("Exclusive");
    keys.push((h.app.view_key(), Page::Activation));
    assert_eq!(h.app.view_key(), "activation-exclusive");
    for (key, page) in keys {
        let mut fresh = Harness::new("lastpage_reopen");
        fresh.app.go_view_key(key);
        fresh.settle();
        assert!(fresh.app.page() == page, "{key}");
        assert_eq!(fresh.app.view_key(), key);
    }
    let mut fresh = Harness::new("lastpage_unknown");
    fresh.app.go_view_key("no such page");
    assert_eq!(fresh.app.view_key(), "template", "unknown value keeps Template");

    h.tab("Weather");
    h.click("Reset all");
    let clear = h
        .all("Clear")
        .into_iter()
        .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .expect("confirm Clear");
    h.click_at(clear.rect.center());
    assert!(h.app.page() == Page::Weather, "Reset all stays on the page");
    assert_eq!(h.app.view_saved, Some("weather"));
}

#[test]
fn rail_tree_opens_every_page() {
    let mut h = Harness::new("navtree");
    let top: Vec<&str> = MODES.iter().map(|(_, l)| *l).collect();
    assert_eq!(top, ["Map", "Forces", "Mission", "Settings"]);
    assert!(h.app.mode == AppMode::Template, "the app opens on Template");
    for (page, label, _) in NAV {
        h.tab(label);
        assert!(h.app.page() == page, "{label}");
        assert!(h.app.mode == page.mode(), "{label}");
    }
    // Children sit under their parent and are indented.
    let x = |h: &Harness, l: &str| {
        h.nodes
            .iter()
            .find(|n| n.label == l && n.role == Role::Button && n.rect.right() <= shell::RAIL_W + 1.0)
            .unwrap_or_else(|| panic!("rail item {l}"))
            .rect
            .top()
    };
    assert!(x(&h, "Map") < x(&h, "Airfields") && x(&h, "Airfields") < x(&h, "Forces"));
    assert!(x(&h, "Template") < x(&h, "Army Generator"));
    assert!(x(&h, "Army Generator") < x(&h, "Air Support Library"));
    assert!(x(&h, "Air Support Library") < x(&h, "Automatic Fighters"));
    assert!(x(&h, "Mission") < x(&h, "Objectives") && x(&h, "Objectives") < x(&h, "Weather"));
    // Sub-modes sit in the header.
    h.tab("Airfields");
    h.click("Harvester");
    assert!(h.app.airfield_view == AirfieldView::Harvester);
    h.click("Airbases");
    assert!(h.app.airfield_view == AirfieldView::Fields);
    h.tab("Template");
    h.click("2 · Order of battle");
    assert!(h.app.tpl_view == TplView::Battle);
    assert!(!h.has("MODELS"), "the model list stays on Formation");
    h.click("1 · Formation");
    assert!(h.has("MODELS"));
    // Mission children show one part each.
    h.tab("Briefing");
    assert!(h.app.mission_view == MissionView::Briefing);
    h.tab("Mission");
    assert!(h.app.mission_view == MissionView::All);
}

#[test]
fn template_add_count_adds_several_seats() {
    let mut h = Harness::new("addcount");
    h.tab("Template");
    h.app.tpl_add_count = 3;
    h.settle();
    h.click("Add to Template");
    assert_eq!(h.app.tpl_seats.len(), 3);
}

#[test]
fn add_as_flight_makes_one_lead_and_its_wingmen() {
    use crate::template::FlightRole;
    let mut h = Harness::new("addflight");
    h.tab("Template");
    h.app.tpl_add_count = 4;
    h.settle();
    let plane = crate::template::bundled_catalog()
        .into_iter()
        .find(|u| u.is_air())
        .expect("a catalog plane");
    // One stray aircraft first: the flight must not join it.
    h.app.template_add_model(plane.clone());
    h.app.template_add_flight(plane, 4);
    assert_eq!(h.app.tpl_seats.len(), 5);
    assert_eq!(h.app.tpl_seats[0].role, FlightRole::Independent);
    assert_eq!(h.app.tpl_seats[1].role, FlightRole::Lead);
    for seat in &h.app.tpl_seats[2..] {
        assert_eq!(seat.role, FlightRole::Follows(1));
    }
    assert!(matches!(h.app.tpl_select, Some(TplSelect::Seat(1))), "the lead stays selected");
    assert!(h.status().contains("1 lead + 3 wingmen"), "{}", h.status());
    // The button is offered for planes when the count is 2 or more.
    h.settle();
    assert!(h.has("Add to Template"));
}

/// A ground template built on the Template page, sent without a file.
fn build_ground_template(h: &mut Harness) {
    let unit = crate::template::bundled_catalog()
        .into_iter()
        .find(|u| u.kind == CatalogKind::Vehicle)
        .expect("a catalog vehicle");
    h.tab("Template");
    for _ in 0..3 {
        h.app.template_add_model(unit.clone());
    }
    h.settle();
}

fn send_template(h: &mut Harness, name: &str, target: &str) {
    h.app.tpl_send_name = name.into();
    h.click("Send to ▾");
    h.click(target);
}

#[test]
fn template_sends_to_army_generator_and_units_without_a_file() {
    let mut h = Harness::new("tplsend");
    h.app.terrain_apply = false;
    build_ground_template(&mut h);
    h.click("Send to ▾");
    assert!(h.find("→ Air Support Library").disabled, "ground units are not a mission");
    h.key(Key::Escape);
    send_template(&mut h, "Send Armor", "→ Army Generator");
    assert_eq!(dialog::pending(), 0, "no dialog opened");
    assert_eq!(h.app.recon_slots.len(), 1, "{}", h.status());
    assert_eq!(h.app.recon_slots[0].path.file_stem().unwrap(), "Send Armor");
    assert!(h.app.recon_slots[0].path.is_file());
    assert!(h.app.mode == AppMode::Template, "Send stays on Template");

    // Sending again updates the card and keeps its influence.
    h.app.recon_slots[0].influence = 42;
    send_template(&mut h, "Send Armor", "→ Army Generator");
    assert_eq!(h.app.recon_slots.len(), 1);
    assert_eq!(h.app.recon_slots[0].influence, 42);

    h.tab("Army Generator");
    assert!(h.has("1 · Send Armor"), "{:?}", h.labels());

    h.tab("Template");
    send_template(&mut h, "Send Armor", "→ Forces › Units");
    assert_eq!(h.app.map_armies.len(), 1, "{}", h.status());
    send_template(&mut h, "Send Armor", "→ Forces › Units");
    assert_eq!(h.app.map_armies.len(), 1, "the same name replaces the group");
    assert!(h.status().contains("Units"), "{}", h.status());
}

#[test]
fn template_strike_package_sends_to_missions() {
    let mut h = Harness::new("tplmissions");
    h.app.terrain_apply = false;
    h.tab("Template");
    add_model(&mut h, "F-51D");
    battle(&mut h);
    h.click("Unit card 1");
    h.click("+ Mission ▾");
    h.click("Strike");
    send_template(&mut h, "Strike 1", "→ Air Support Library");
    assert!(h.app.air_draft.is_some(), "{}", h.status());
    assert!(h.app.page() == Page::Library, "the package opens in the library");
    assert_eq!(dialog::pending(), 0);
}

#[test]
fn army_generator_sends_to_units_and_mix_rows_show_type_icons() {
    let mut h = Harness::new("armysend");
    h.app.terrain_apply = false;
    h.tab("Army Generator");
    assert!(h.find("Send to Forces › Units").disabled, "waits for templates");
    let a = h.out("armor_a.Group");
    write_ground_template(&a, "Armor A");
    dialog::answer(vec![a]);
    h.click("Add templates…");
    h.click("Send to Forces › Units");
    assert_eq!(dialog::pending(), 0);
    assert_eq!(h.app.map_armies.len(), 1, "{}", h.status());
    assert!(h.status().contains("Units"), "{}", h.status());
    assert!(h.has("Influence") && h.has("Total copies"));
}

#[test]
fn harvester_lists_every_airfield_in_the_database() {
    let mut h = Harness::new("harvestlist");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(
        db.join("Suwon_502.Group"),
        tiny_named_group_at("Suwon", "150000.000", "150000.000"),
    )
    .unwrap();
    std::fs::write(
        db.join("Far_601.Group"),
        tiny_named_group_at("Faraway", "400000.000", "400000.000"),
    )
    .unwrap();
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(140_000.0, 140_000.0, 160_000.0, 160_000.0);
    h.tab("Airfields");
    assert!(!h.has("Faraway"), "the Airbases list keeps to the area");
    h.click("Harvester");
    let listed = |h: &Harness, file: &str, name: &str| h.has(file) || h.has(name);
    assert!(listed(&h, "Far_601", "Faraway"), "{:?}", h.labels());
    assert!(listed(&h, "Suwon_502", "Suwon"), "{:?}", h.labels());
    assert!(h.has("AIRFIELDS READY TO USE"));
}


#[test]
fn automatic_fighters_add_to_forces() {
    let mut h = Harness::new("fighters_forces");
    h.tab("Fighter Pack");
    let side = if crate::aircraft::country_is_nato(h.app.country) == Some(false) {
        "DPRK · "
    } else {
        "NATO · "
    };
    h.click(&format!("Add {} fighters", side.trim_end_matches(" · ")));
    assert!(h.app.map_fighters.is_some(), "{}", h.status());
    h.settle();
    assert!(h.has("Replace placed fighters"), "a second placement says it replaces the first");
    assert!(h.status().starts_with("Added to Forces"), "{}", h.status());
    assert_eq!(dialog::pending(), 0, "no dialog opened");
    h.tab("Forces");
    assert!(h.has_prefix(side), "{:?}", h.labels());
}

#[test]
fn mission_summary_weather_briefing_and_map_title() {
    let mut h = Harness::new("missionsplit");
    h.app.mission.package.title = "Dawn strike".into();
    h.tab("Map");
    assert!(h.has("MAP - DAWN STRIKE"), "{:?}", h.labels());
    h.tab("Mission");
    assert!(h.has("Single-player"), "package type is on the summary");
    assert!(h.has("Date:"), "the summary shows the briefing as written");
    assert!(!h.has("Season typical"), "season air is on Weather");
    h.tab("Weather");
    assert!(h.has("Season typical"));
    assert!(h.has("Hour"));
    assert!(!h.has("Date:"));
    h.tab("Briefing");
    assert!(h.has("Bold"));
    assert!(!h.has("Date:"), "Briefing is only the text to edit");
    h.app.mission.package.title = String::new();
    h.tab("Map");
    assert!(h.has("MAP"));
}

#[test]
fn settings_folders_feed_the_page_lists() {
    let mut h = Harness::new("folders");
    h.tab("Settings");
    for label in ["Templates", "Army Generator", "Air Support Library", "Airfields", "Game Missions folder"] {
        assert!(h.has(label), "{label}");
    }
    assert!(h.has("Keep AI planes"));
    // Army Generator lists the templates in its folder and adds one.
    let army = h.out("army_folder");
    std::fs::create_dir_all(&army).unwrap();
    write_ground_template(&army.join("Folder Armor.Group"), "Folder Armor");
    h.app.army_folder = army.display().to_string();
    h.tab("Army Generator");
    assert!(h.has("Folder Armor"), "{:?}", h.labels());
    h.click("+ Add");
    assert_eq!(h.app.recon_slots.len(), 1, "{}", h.status());
    assert!(h.has("Added"));
    // Template lists its folder; a click loads the file.
    let tpl = h.out("tpl_folder");
    std::fs::create_dir_all(&tpl).unwrap();
    write_ground_template(&tpl.join("Folder Template.Group"), "Folder Template");
    h.app.tpl_folder = tpl.display().to_string();
    h.app.tpl_seats.clear();
    h.app.mark_saved(AppMode::Template);
    h.tab("Template");
    h.click("Templates folder");
    h.click("Folder Template");
    assert!(!h.app.tpl_seats.is_empty(), "{}", h.status());
    assert_eq!(dialog::pending(), 0, "no dialog opened");
    // The library lists its folder.
    h.app.library_folder = army.display().to_string();
    h.tab("Air Support Library");
    assert!(h.has("Folder Armor"));
}

#[test]
fn objective_sliders_sit_under_their_own_lists() {
    let mut h = Harness::new("objsliders");
    h.tab("Objectives");
    assert!(h.app.mode == AppMode::Mission, "Objectives is part of Mission");
    let top = |h: &Harness, l: &str| h.find(l).rect.top();
    let units = top(&h, "DPRK placed units to destroy");
    let missions_label = h
        .all("Mission aircraft")
        .into_iter()
        .map(|n| n.rect.top())
        .fold(f32::MAX, f32::min);
    let missions = top(&h, "DPRK mission aircraft to destroy");
    let fighters = top(&h, "DPRK automatic fighters to destroy");
    assert!(units < missions_label, "the units slider comes before the mission list");
    assert!(missions_label < missions && missions < fighters);
}

/// A point that is on the DPRK side of the 38th parallel but on the NATO
/// side of the dated front at `mark`, if that mark's front runs north of it.
fn north_of_38_south_of_front(h: &mut Harness) -> Option<(usize, f64, f64)> {
    let p38 = crate::frontlines::densify(&crate::geo::parallel_38_xz(), 4_000.0);
    for mark in 0..crate::frontlines::TIMELINE.len() {
        h.app.front_t = mark as f32;
        let front = crate::frontlines::densify(&h.app.front_line_xz(), 4_000.0);
        if front.len() < 2 {
            continue;
        }
        for step in 0..60 {
            let z = 100_000.0 + step as f64 * 5_000.0;
            for k in 0..80 {
                let x = 100_000.0 + k as f64 * 5_000.0;
                let by_38 = crate::mapclip::on_dprk_side(&p38, &[], x, z);
                let by_front = crate::mapclip::on_dprk_side(&front, &[], x, z);
                if by_38 && !by_front {
                    return Some((mark, x, z));
                }
            }
        }
    }
    None
}

#[test]
fn airfield_sides_follow_the_map_front_and_the_chosen_coalition() {
    let mut h = Harness::new("airfield_front");
    let (mark, x, z) = north_of_38_south_of_front(&mut h).expect("a dated front north of the 38th");
    h.app.front_t = mark as f32;
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(
        db.join("Northfield_601.Group"),
        tiny_airfield_at("Northfield", &format!("{x:.3}"), &format!("{z:.3}"), "601"),
    )
    .unwrap();
    h.app.front_aabb = crate::mapclip::WorldAabb::from_corners(x - 20_000.0, z - 20_000.0, x + 20_000.0, z + 20_000.0);
    h.tab("Airfields");
    let row_under = |h: &Harness, heading: &str, name: &str| {
        let head = h
            .all(heading)
            .into_iter()
            .filter(|n| in_airbase_list(n))
            .map(|n| n.rect.top())
            .fold(f32::MAX, f32::min);
        h.all(name)
            .into_iter()
            .filter(|n| in_airbase_list(n))
            .any(|n| n.rect.top() > head)
    };
    // By the dated front this NATO field is on the NATO side (the 38th would say DPRK).
    let slot = h.app.airbases.iter().find(|s| s.info.name == "Northfield").cloned();
    let slot = slot.expect("the NATO copy is kept on the NATO side of the dated front");
    assert!(h.app.airbase_in_play(&slot));
    assert!(row_under(&h, "NATO", "Northfield"), "{:?}", h.labels());
    // Choosing DPRK for its field spawn lists it under DPRK.
    let i = h.app.airbases.iter().position(|s| s.info.name == "Northfield").unwrap();
    h.app.airfield_path = Some(h.app.airbases[i].path.clone());
    h.app.field_spawn_nato = h.app.airbases[i].nato;
    h.app.airfield_western = h.app.airbases[i].western;
    h.settle();
    h.app.field_spawn_nato = false;
    h.settle();
    let slot = h.app.airbases.iter().find(|s| s.info.name == "Northfield").unwrap();
    assert_eq!(slot.side_override, Some(false));
    let dprk_top = h
        .all("DPRK")
        .into_iter()
        .filter(|n| in_airbase_list(n))
        .map(|n| n.rect.top())
        .fold(f32::MAX, f32::min);
    let nato_top = h
        .all("NATO")
        .into_iter()
        .filter(|n| in_airbase_list(n))
        .map(|n| n.rect.top())
        .fold(f32::MAX, f32::min);
    let row = h
        .all("Northfield")
        .into_iter()
        .find(|n| in_airbase_list(n))
        .expect("still listed");
    assert!(row.rect.top() > dprk_top && (nato_top == f32::MAX || row.rect.top() < nato_top), "now under DPRK");
}

#[test]
fn forces_ground_units_rename_and_load_without_listing_the_folder() {
    let mut h = Harness::new("forcesrename");
    h.app.terrain_apply = false;
    let army = h.out("army");
    std::fs::create_dir_all(&army).unwrap();
    write_ground_template(&army.join("Folder Armor.Group"), "Folder Armor");
    h.app.army_folder = army.display().to_string();
    h.tab("Forces");
    assert!(h.has("GROUND UNITS"));
    assert!(!h.has("from Army Generator"));
    assert!(!h.has("Folder Armor"), "Forces does not list the Army Generator folder");
    let file = h.out("Tanks East.Group");
    write_ground_template(&file, "Tanks East");
    dialog::answer(vec![file]);
    h.click("Load units…");
    assert_eq!(h.app.map_armies.len(), 1, "{}", h.status());
    for eastern in [true, false] {
        h.app.objective_checked.push(crate::objectives::ObjectiveSource::Army {
            eastern,
            stem: "Tanks East".into(),
        });
    }
    h.app.rename_map_army(0, "Tanks East", "First Armored");
    h.settle();
    assert!(h.has("First Armored"), "{:?}", h.labels());
    assert!(
        h.app.objective_checked.iter().any(|source| matches!(source,
            crate::objectives::ObjectiveSource::Army { stem, .. } if stem == "First Armored")),
        "the objective follows the new name"
    );
    h.tab("Objectives");
    assert!(h.labels().iter().any(|l| l.contains("First Armored")), "{:?}", h.labels());
    let built = h.app.build_base_map().expect("base map");
    assert!(
        built.text.contains("Eastern First Armored\";") || built.text.contains("NATO First Armored\";"),
        "the generated group carries the new name"
    );
}

#[test]
fn airfield_selection_follows_the_map_area() {
    let mut h = Harness::new("airfield_ao");
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(
        db.join("Aantung_503.Group"),
        tiny_airfield_at("Aantung", "380000.000", "52000.000", "503"),
    )
    .unwrap();
    std::fs::write(
        db.join("Suwon_601.Group"),
        tiny_airfield_at("Suwon", "140000.000", "150000.000", "601"),
    )
    .unwrap();
    h.app.custom_front_xz = vec![(148_000.0, 0.0), (148_000.0, 499_200.0)];
    // No box yet: the whole map is the area, so the first field is selected.
    h.tab("Airfields");
    let selected = |h: &Harness| {
        h.app
            .airfield_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .map(str::to_string)
    };
    assert_eq!(selected(&h).as_deref(), Some("Aantung_503"));
    // A box around Suwon: the selection moves to a field inside it.
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(130_000.0, 140_000.0, 150_000.0, 160_000.0);
    h.settle();
    assert_eq!(selected(&h).as_deref(), Some("Suwon_601"));
    assert!(!h.has("Aantung"), "outside the box, off the list");
    let built = h.app.build_base_map().expect("base map");
    assert!(!built.text.contains("Aantung"), "and not exported");
}

#[test]
fn activation_opens_on_timer_and_exclusive_sends_to_forces() {
    let mut h = Harness::new("activation");
    // The library page sets up packages only; launch timing is on Activation.
    h.tab("Air Support Library");
    assert!(!h.has("WHEN A SORTIE MAY LAUNCH"));
    h.tab("Activation");
    assert!(h.app.mode == AppMode::AirTasking && h.app.page() == Page::Activation);
    assert!(h.has("WHEN A SORTIE MAY LAUNCH"), "Timer is the default");
    assert!(h.has("Timer") && h.has("Exclusive"));
    h.click("Exclusive");
    assert!(h.app.mode == AppMode::Exclusive);
    assert!(h.find("Send to Forces").disabled, "waits for plans");
    dialog::answer(vec![repo("TemplateExamples/Exclusive_Activation_6plan.Group")]);
    h.click("Add templates…");
    assert_eq!(h.app.bomber_slots.len(), 6, "{}", h.status());
    let before = h.app.build_base_map().expect("base map");
    assert!(
        !before.text.contains("Name = \"Exclusive Activation\";"),
        "plans stay out of the base map until they are sent"
    );
    h.click("Send to Forces");
    assert!(h.app.bomber_in_forces, "{}", h.status());
    let after = h.app.build_base_map().expect("base map");
    assert!(after.text.contains("Name = \"Exclusive Activation\";"));
    h.tab("Forces");
    assert!(h.labels().iter().any(|l| l.contains("in Forces")), "{:?}", h.labels());
    // Activation reopens on the sub-mode shown last.
    h.nav("Activation");
    assert!(h.app.mode == AppMode::Exclusive);
    h.click("Timer");
    assert!(h.app.mode == AppMode::AirTasking && h.app.page() == Page::Activation);
}

#[test]
fn template_b29_strike_tree_shows_bombs_away_and_abort() {
    let mut h = Harness::new("b29tree");
    // The heavy route is seven orders wide; keep the attack column on screen.
    h.screen = Vec2::new(2400.0, 1280.0);
    h.tab("Template");
    add_model(&mut h, "B-29 (simple)");
    battle(&mut h);
    h.click("Unit card 1");
    h.click("+ Mission ▾");
    h.click("Strike");
    let tot = h.app.tpl_seats[0]
        .orders
        .iter()
        .position(|o| o.kind == OrderKind::TimeOnTarget)
        .expect("Time on Target");
    assert!(h.app.tpl_seats[0].orders[tot].bombs_start);
    assert!(h.has("Bombs Away"), "the trigger is drawn in the tree");
    assert!(h.has("Abort on losses"), "abort is drawn in the tree");
    let chip = h.find("Bombs Away");
    h.click_at(chip.rect.center());
    assert!(
        matches!(
            h.app.tpl_select,
            Some(TplSelect::Special { seat: 0, special: TplSpecial::BombsAway(o) }) if o == tot
        ),
        "the trigger chip opens Bombs Away"
    );
    assert!(h.has("Radius") && h.has("Failsafe") && h.has("Turn home"));
    // Its settings change what is written.
    h.app.tpl_seats[0].orders[tot].bombs_radius_m = 3_000.0;
    let pack = h.app.build_unit_template(None).unwrap().0;
    assert_eq!(
        pack.find_by_name("Bombs Away").unwrap().property("Radius"),
        Some("3000")
    );

    // Off on the unit, then back on from + Event.
    h.app.tpl_seats[0].abort_losses = 0;
    h.click("Unit card 1");
    assert!(!h.has("Abort on losses"));
    h.click("+ Event ▾");
    h.click("Abort on losses");
    assert_eq!(h.app.tpl_seats[0].abort_losses, 1);
    assert!(h.has("Abort on losses"));

    // Back to a waypoint start: no trigger chip, and no abort (not a strike start).
    crate::template::TotStart::Waypoint.apply(&mut h.app.tpl_seats[0].orders[tot]);
    h.click("Unit card 1");
    assert!(!h.has("Bombs Away"));
}

#[test]
fn activation_stays_reachable_after_opening_a_mission_in_the_library() {
    let mut h = Harness::new("activation_edit");
    h.app.terrain_apply = false;
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(100_000.0, 100_000.0, 200_000.0, 200_000.0);
    h.tab("Air Support Library");
    h.app.stage_library_package(1);
    assert!(h.app.air_draft.is_some(), "{}", h.status());
    {
        let draft = h.app.air_draft.as_mut().unwrap();
        draft.kind = Some(map::PackageKind::Strike);
        draft.target = Some(map::StrikeObjective {
            label: "Tanks".into(),
            class: crate::template::StrikeTargetClass::Tanks,
            x: 150_000.0,
            z: 150_000.0,
            may_not_spawn: false,
        });
    }
    h.app.commit_air_package();
    assert_eq!(h.app.map_missions.len(), 1, "{}", h.status());
    // Open the placed mission in the library, then go to Activation.
    h.tab("Air Support Library");
    let name = h.app.map_missions[0].name.clone();
    h.click(&format!("1 · {name}"));
    assert!(h.app.air_draft.as_ref().is_some_and(|d| d.editing == Some(0)));
    h.nav("Activation");
    assert!(h.app.page() == Page::Activation, "Activation opens without Set Activation Logic");
    assert!(h.has("WHEN A SORTIE MAY LAUNCH"));
    assert!(h.app.air_draft.is_none(), "the unfinished edit is dropped");
    assert_eq!(h.app.map_missions.len(), 1, "the mission stays as it was");
    assert_eq!(h.app.map_missions[0].name, name);
    h.settle();
    assert!(h.app.page() == Page::Activation, "and it stays there");
}

/// A NATO strike from the built-in library placed at 150, 150 km.
fn placed_library_strike(h: &mut Harness) {
    h.app.terrain_apply = false;
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(100_000.0, 100_000.0, 200_000.0, 200_000.0);
    h.tab("Air Support Library");
    h.app.stage_library_package(1);
    {
        let draft = h.app.air_draft.as_mut().expect("draft");
        draft.kind = Some(map::PackageKind::Strike);
        draft.as_objective = false;
        draft.target = Some(map::StrikeObjective {
            label: "Tanks".into(),
            class: crate::template::StrikeTargetClass::Tanks,
            x: 150_000.0,
            z: 150_000.0,
            may_not_spawn: false,
        });
    }
    assert!(h.app.commit_air_package(), "{}", h.status());
}

#[test]
fn editing_a_sortie_keeps_its_launch_settings_and_opens_the_library() {
    let mut h = Harness::new("edit_keeps");
    placed_library_strike(&mut h);
    {
        let m = &mut h.app.map_missions[0];
        m.air_start_min = 7;
        m.air_runs = 3;
        m.air_weight = 9;
        m.air_enabled = false;
        m.air_spread = crate::airtask::AirSpread::ALL[2];
        m.objective_mission = true;
    }
    let sequence = h.app.map_missions[0].sequence;
    let name = h.app.map_missions[0].name.clone();
    h.nav("Activation");
    h.click("Timer");
    h.app.air_selected = Some(0);
    h.settle();
    h.click("Edit route and target");
    assert!(h.app.air_view == AirView::Library, "Edit opens the Library");
    assert!(h.app.air_draft.as_ref().is_some_and(|d| d.editing == Some(0)));
    h.settle();
    assert!(h.has("Apply changes"), "an existing sortie is applied, not added");
    assert!(h.has("Remove from mission"));
    // A new target, applied.
    h.app.air_draft.as_mut().unwrap().targets = vec![map::StrikeObjective {
        label: "Bridge".into(),
        class: crate::template::StrikeTargetClass::Bridges,
        x: 160_000.0,
        z: 140_000.0,
        may_not_spawn: false,
    }];
    assert!(h.app.commit_air_package(), "{}", h.status());
    assert_eq!(h.app.map_missions.len(), 1);
    let m = &h.app.map_missions[0];
    assert_eq!(m.name, name);
    assert_eq!((m.target_x.round(), m.target_z.round()), (160_000.0, 140_000.0));
    assert_eq!(m.air_start_min, 7, "start time kept");
    assert_eq!(m.air_runs, 3, "repeats kept");
    assert_eq!(m.air_weight, 9, "preference kept");
    assert!(!m.air_enabled, "left out stays left out");
    assert_eq!(m.air_spread, crate::airtask::AirSpread::ALL[2], "distribution kept");
    assert!(m.objective_mission, "still counts on Objectives");
    assert_eq!(m.sequence, sequence, "place in the order kept");
}

#[test]
fn picking_a_cap_point_places_the_sortie_without_a_second_click() {
    let mut h = Harness::new("pick_places");
    h.app.terrain_apply = false;
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(100_000.0, 100_000.0, 200_000.0, 200_000.0);
    h.tab("Air Support Library");
    h.app.stage_library_package(1);
    h.app.air_draft.as_mut().unwrap().kind = Some(map::PackageKind::Sweep);
    h.app.begin_target_pick(true);
    assert!(h.app.mode == AppMode::Map);
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(100.0));
    h.app.take_map_target(rect, Pos2::ZERO, 150_000.0, 150_000.0, false);
    assert_eq!(h.app.map_missions.len(), 1, "{}", h.status());
    assert!(h.app.air_draft.is_none(), "the package is placed");
    assert!(
        h.app.mode == AppMode::AirTasking && h.app.air_view == AirView::Timer,
        "Activation › Timer opens"
    );
    assert_eq!(h.app.air_selected, Some(0), "with the new sortie selected");
    assert!(h.status().contains("Set when it launches"), "{}", h.status());

    // Editing it and picking again moves it and returns to the Library.
    h.app.map_missions[0].air_start_min = 5;
    h.app.edit_placed_mission(0);
    h.app.begin_target_pick(true);
    h.app.take_map_target(rect, Pos2::ZERO, 170_000.0, 130_000.0, false);
    assert_eq!(h.app.map_missions.len(), 1);
    assert_eq!(h.app.map_missions[0].air_start_min, 5, "start time kept");
    assert!(h.app.air_view == AirView::Library);
    assert!(h.app.air_draft.as_ref().is_some_and(|d| d.editing == Some(0)));
}

#[test]
fn a_strike_target_goes_on_and_off_its_sides_objective() {
    use crate::objectives::ObjectivePick;
    let mut h = Harness::new("strike_objective");
    placed_library_strike(&mut h);
    let pick = |x: f64, z: f64| ObjectivePick {
        label: format!("Block · {x:.0}, {z:.0}"),
        x,
        z,
        positions: vec![(x, z)],
    };
    // A block near the target, one far away.
    h.app.objective_nato_picks = vec![pick(150_200.0, 150_100.0), pick(180_000.0, 120_000.0)];
    assert!(h.app.strike_is_objective(0), "a listed block within 500 m counts");
    assert!(h.app.objective_dprk_picks.is_empty());
    // A diversion: only the block round its target comes off.
    let note = h.app.set_strike_objective(0, false);
    assert!(note.contains("diversion"), "{note}");
    assert!(!h.app.strike_is_objective(0));
    assert_eq!(h.app.objective_nato_picks.len(), 1);
    assert_eq!(h.app.objective_nato_picks[0].x, 180_000.0, "other targets stay");
    // Nothing loaded to list: it says so and adds nothing.
    let note = h.app.set_strike_objective(0, true);
    assert!(note.contains("not on the NATO objective"), "{note}");
    assert_eq!(h.app.objective_nato_picks.len(), 1);

    // The Timer card shows the box, ticked or not.
    h.nav("Activation");
    h.click("Timer");
    h.app.air_selected = Some(0);
    h.settle();
    assert!(h.has("Target counts toward the NATO objective"));
}

#[test]
fn a_strike_package_opens_on_strike_and_needs_an_area_first() {
    let mut h = Harness::new("preselect");
    let folder = h.out("library_pre");
    std::fs::create_dir_all(&folder).unwrap();
    let f51 = crate::airtask::builtin_library()
        .iter()
        .find(|def| def.id == "f51_cas")
        .unwrap();
    let package = crate::airtask::build_sortie(f51, (150_000.0, 150_000.0)).expect("strike");
    std::fs::write(folder.join("Pre F51.Group"), serialize_group(&package)).unwrap();
    h.app.library_folder = folder.display().to_string();
    h.tab("Air Support Library");
    h.click("Pre F51");
    assert_eq!(
        h.app.air_draft.as_ref().and_then(|d| d.kind),
        Some(map::PackageKind::Strike),
        "a strike file opens on Strike"
    );
    assert!(h.has("Fighter Sweep"), "a fighter package can still fly a sweep");
    // No area drawn: the page says so before any target is picked.
    assert!(h.has("Set mission area ›"), "{:?}", h.labels());
    // Only the home base's pick is offered; the target pick waits for the area.
    assert_eq!(h.all("Pick on the map").len(), 1);
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(100_000.0, 100_000.0, 200_000.0, 200_000.0);
    h.settle();
    assert_eq!(h.all("Pick on the map").len(), 2);
    assert!(!h.has("Set mission area ›"));
}

#[test]
fn duplicate_and_retarget_picks_the_copys_target_and_esc_drops_it() {
    use eframe::egui::{Pos2, Rect};
    let mut h = Harness::new("dup_retarget");
    placed_library_strike(&mut h);
    h.app.map_missions[0].air_start_min = 4;
    h.nav("Activation");
    h.click("Timer");
    h.app.air_selected = Some(0);
    h.settle();
    h.click("Duplicate and retarget…");
    assert!(h.app.mode == AppMode::Map, "the map opens for the pick");
    assert_eq!(h.app.map_missions.len(), 2);
    assert!(!h.app.map_missions[0].hidden, "the original is drawn as a reference");
    // Esc: the copy goes.
    h.key(Key::Escape);
    assert_eq!(h.app.map_missions.len(), 1, "{}", h.status());
    assert!(h.app.air_view == AirView::Timer);
    // Again, and pick enemy ground: the copy flies there and keeps the timing.
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(60_000.0, 60_000.0, 400_000.0, 400_000.0);
    let enemy_x = (0..=34)
        .map(|k| 60_000.0 + 10_000.0 * f64::from(k))
        .find(|&x| !h.app.point_is_friendly(false, x, 150_000.0))
        .expect("enemy ground inside the area");
    h.app.duplicate_and_retarget(0);
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(100.0));
    h.app.take_map_target(rect, Pos2::ZERO, enemy_x, 150_000.0, false);
    assert_eq!(h.app.map_missions.len(), 2, "{}", h.status());
    assert!(h.app.retarget_copy.is_none());
    assert!(h.app.air_view == AirView::Timer, "back on the Timer");
    assert_eq!(h.app.air_selected, Some(1), "with the copy selected");
    let copy = &h.app.map_missions[1];
    assert_eq!(copy.air_start_min, 4, "timing copied");
    assert_eq!((copy.target_x, copy.target_z), (enemy_x, 150_000.0), "aimed at the click");
    assert_ne!(copy.name, h.app.map_missions[0].name);
    assert_eq!(h.app.map_missions[0].target_x, 150_000.0, "the original is unchanged");
}

#[test]
fn objectives_say_what_wins_in_numbers() {
    use crate::objectives::ObjectivePick;
    let mut h = Harness::new("obj_summary");
    let pick = |x: f64| ObjectivePick {
        label: format!("Block {x}"),
        x,
        z: 150_000.0,
        positions: vec![(x, 150_000.0)],
    };
    h.app.objective_nato_picks = (0..12).map(|k| pick(150_000.0 + f64::from(k))).collect();
    h.app.objective_nato_pct = 33;
    let lines = h.app.objective_summary(crate::objectives::ObjectiveSide::Nato);
    assert_eq!(lines, vec!["Destroy 4 of 12 map targets (33%)".to_string()]);
    assert!(h.app.objective_summary(crate::objectives::ObjectiveSide::Dprk).is_empty());
    h.tab("Objectives");
    assert!(h.has("NATO wins when any goal is met"));
    assert!(h.has("Destroy 4 of 12 map targets (33%)"));
    assert!(h.has("No goal set: this side cannot win on objectives."));
}

#[test]
fn template_il10_raid_controls_show_in_the_tree() {
    use crate::template::{EventHook, EventThen, EntityEvent, FlightRole, OrderSpec};
    let mut h = Harness::new("il10tree");
    h.screen = Vec2::new(2600.0, 1280.0);
    h.tab("Template");
    for _ in 0..4 {
        add_model(&mut h, "Il-10");
    }
    battle(&mut h);
    let seats = &mut h.app.tpl_seats;
    seats[0].role = FlightRole::Lead;
    for seat in seats.iter_mut().skip(1) {
        seat.role = FlightRole::Follows(0);
    }
    let goto = |wp: u32, pri: i32, area: f32| {
        let mut o = OrderSpec::default();
        o.kind = OrderKind::GotoWaypoint;
        o.waypoint = wp;
        o.priority = pri;
        o.wp_area_m = Some(area);
        o
    };
    let mut attack = OrderSpec::default();
    attack.kind = OrderKind::AttackArea;
    let mut tot = OrderSpec::default();
    tot.kind = OrderKind::TimeOnTarget;
    tot.time_s = 720.0;
    tot.bingo_exit = true;
    let mut fc = OrderSpec::default();
    fc.kind = OrderKind::ForceComplete;
    fc.emergency_drop = true;
    let mut done = OrderSpec::default();
    done.kind = OrderKind::MissionComplete;
    seats[0].orders = vec![goto(1, 1, 1000.0), goto(3, 1, 10_000.0), attack, tot, fc, goto(2, 2, 5000.0), done];
    for s in seats.iter_mut() {
        s.events = vec![EventHook { kind: EntityEvent::OnKilled, then: EventThen::AllDestroyed }];
    }
    seats[0].abort_losses = 2;
    seats[0].abort_on_damage = false;
    seats[0].abort_enemy_m = 2_500.0;
    h.click("Unit card 1");
    assert!(h.has("Out of bombs"), "leave-early chip under the TOT");
    assert!(h.has("Abort on losses"));
    assert!(h.has("Abort…") && h.has("Engage…"), "specials open from the unit");

    // The abort chip opens its own settings.
    let chip = h.find("Abort on losses");
    h.click_at(chip.rect.center());
    assert_eq!(
        h.app.tpl_select,
        Some(TplSelect::Special {
            seat: 0,
            special: TplSpecial::Abort
        })
    );
    assert!(h.has("enemy within") && h.has("damaged too") && h.has("emergency drop"));

    let chip = h.find("Out of bombs");
    h.click_at(chip.rect.center());
    assert_eq!(
        h.app.tpl_select,
        Some(TplSelect::Special {
            seat: 0,
            special: TplSpecial::Exit(3)
        })
    );
    assert!(h.has("Aircraft") && h.has("Longest stay"));

    let fc_chip = h.find_prefix("5 Force Complete");
    h.click_at(fc_chip.rect.center());
    assert!(h.has("Emergency drop"));

    let wp_chip = h.find_prefix("2 Goto WP 3");
    h.click_at(wp_chip.rect.center());
    assert!(h.has("Area"));

    // The abort item leaves + Event once abort is off, and turns it back on.
    h.app.tpl_seats[0].abort_losses = 0;
    h.click("Unit card 1");
    h.click("+ Event ▾");
    h.click("Abort on losses");
    assert_eq!(h.app.tpl_seats[0].abort_losses, 2);
}

#[test]
fn template_yak_light_strike_engage_shows_in_the_tree() {
    use crate::template::{EntityEvent, EventHook, EventThen, FlightRole, OrderSpec};
    let mut h = Harness::new("yaktree");
    h.screen = Vec2::new(2600.0, 1280.0);
    h.tab("Template");
    for _ in 0..4 {
        add_model(&mut h, "Yak-9P");
    }
    battle(&mut h);
    let seats = &mut h.app.tpl_seats;
    seats[0].role = FlightRole::Lead;
    for seat in seats.iter_mut().skip(1) {
        seat.role = FlightRole::Follows(0);
    }
    let goto = |wp: u32, pri: i32| {
        let mut o = OrderSpec::default();
        o.kind = OrderKind::GotoWaypoint;
        o.waypoint = wp;
        o.priority = pri;
        o
    };
    let mut strafe = OrderSpec::default();
    strafe.kind = OrderKind::AttackArea;
    let mut tot = OrderSpec::default();
    tot.kind = OrderKind::TimeOnTarget;
    tot.bingo_exit = true;
    let mut done = OrderSpec::default();
    done.kind = OrderKind::MissionComplete;
    seats[0].orders = vec![goto(1, 1), strafe, tot, goto(2, 2), done];
    for s in seats.iter_mut() {
        s.events = vec![EventHook {
            kind: EntityEvent::OnKilled,
            then: EventThen::AllDestroyed,
        }];
    }
    h.click("Unit card 1");
    assert!(!h.has("Engage aircraft"));
    h.click("+ Event ▾");
    h.click("Engage enemy aircraft");
    assert!(h.app.tpl_seats[0].engage_enemy_m > 0.0);
    assert!(h.has("Engage aircraft"), "engage chip in the tree");
    assert!(h.has("Fight for") && h.has("Fight area"), "engage rows on the lead");
    assert!(h.has("on the way in only") && h.has("dump bombs and rockets"));
    h.click("on the way in only");
    h.click("dump bombs and rockets");
    assert!(h.app.tpl_seats[0].engage_route_only && h.app.tpl_seats[0].engage_dump);

    // Leave early on gun ammo: the exit chip follows the choice.
    let tot_chip = h.find_prefix("3 Time on Target");
    h.click_at(tot_chip.rect.center());
    assert!(h.has("Out of bombs"));
    h.click("Gun ammo");
    assert!(h.app.tpl_seats[0].orders[2].bingo_guns);
    assert!(h.has("Out of ammo"));
}

#[test]
fn a_unit_dragged_in_the_formation_view_keeps_its_place() {
    let mut h = Harness::new("tpldrag");
    h.tab("Template");
    add_model(&mut h, "Il-10");
    assert_eq!(h.app.tpl_seats.len(), 1);
    assert!(h.app.tpl_seats[0].custom_place.is_none());
    // One unit sits in the middle of the open part of the view.
    let canvas = h.find("Formation view").rect;
    let open = super::builder::formation_open_rect(canvas, true);
    let from = open.center();
    h.drag(from, from + Vec2::new(60.0, 0.0));
    let (north, east) = h.app.tpl_seats[0]
        .custom_place
        .expect("the dragged unit keeps a point of its own");
    assert!(east > 1.0 && north.abs() < east * 0.2, "moved east: ({north}, {east})");
    assert!(h.has("Reset to layout"), "the Place section offers a reset");
    h.click("Reset to layout");
    assert!(h.app.tpl_seats[0].custom_place.is_none());

    // The formation view has its own reset while anything is hand-placed,
    // and the selected unit can go back on its own. Both undo.
    assert!(!h.has("Reset formation (1)"));
    h.drag(from, from + Vec2::new(60.0, 0.0));
    assert!(h.app.tpl_seats[0].custom_place.is_some());
    h.click("Reset formation (1)");
    assert!(h.app.tpl_seats[0].custom_place.is_none());
    assert!(!h.has("Reset formation (1)"), "gone once nothing is moved");
    h.key_with(Key::Z, CTRL);
    assert!(h.app.tpl_seats[0].custom_place.is_some(), "Ctrl Z puts it back");
    h.app.tpl_select = Some(super::builder::TplSelect::Seat(0));
    h.settle();
    h.click("Back to layout");
    assert!(h.app.tpl_seats[0].custom_place.is_none());

    // Picking another Layout lays out hand-placed units in it too.
    h.drag(from, from + Vec2::new(60.0, 0.0));
    assert!(h.app.tpl_seats[0].custom_place.is_some());
    let before = h.app.tpl_place_layout;
    let other = crate::template::PlaceLayout::ALL
        .into_iter()
        .find(|l| *l != before)
        .unwrap();
    // The Layout combo sits on the Layout row of Placement & Checkzones.
    let rows: Vec<f32> = h.all("Layout").iter().map(|n| n.rect.center().y).collect();
    let combo = h
        .nodes
        .iter()
        .filter(|n| n.role == Role::ComboBox)
        .find(|n| rows.iter().any(|y| (n.rect.center().y - y).abs() < 8.0))
        .cloned()
        .expect("Layout combo");
    h.click_at(combo.rect.center());
    let item = h
        .all(other.label())
        .into_iter()
        .last()
        .unwrap_or_else(|| panic!("{} not in {:?}", other.label(), h.labels()));
    h.click_at(item.rect.center());
    assert!(h.app.tpl_place_layout == other, "{:?}", h.labels());
    assert!(h.app.tpl_seats[0].custom_place.is_none());
    h.key_with(Key::Z, CTRL);
    assert!(h.app.tpl_place_layout == before, "Ctrl Z brings the old layout back");
    assert!(h.app.tpl_seats[0].custom_place.is_some(), "and the hand place");
}

#[test]
fn forces_cards_set_recce_and_choke_points() {
    let mut h = Harness::new("recce_choke");
    h.app.terrain_apply = false;
    // DPRK holds everything north of x = 130 km; the box is around the
    // choke point Erik built south of Sariwon.
    h.app.custom_front_xz = vec![(130_000.0, 0.0), (130_000.0, 499_200.0)];
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(125_000.0, 200_000.0, 185_000.0, 265_000.0);
    h.tab("Forces");
    dialog::answer(vec![
        repo("TemplateExamples/Recce/RecceCP.Group"),
        repo("TemplateExamples/Recce/RecceTrucks.Group"),
    ]);
    h.click("Load units…");
    assert_eq!(h.app.map_armies.len(), 2, "{}", h.status());
    let cp = &h.app.map_armies[0];
    assert!(cp.recce && cp.choke, "the hand-built choke point comes in ticked");
    assert!(h.app.map_armies[1].recce && !h.app.map_armies[1].choke);

    // The choke point sits on a bridge approach on the DPRK side.
    let spot = &cp.ground.as_ref().expect("placed").spots[0];
    let site = crate::chokepoint::nearest_site(spot.x, spot.z).unwrap();
    let anchor = site.anchor();
    assert!((anchor.0 - spot.x).hypot(anchor.1 - spot.z) < 1.0);
    assert!(spot.x > 130_000.0, "north of the front");

    // Recce, Choke point and Reload position share one row inside the card.
    let by_row = |mut v: Vec<Node>| {
        v.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        v
    };
    let recce = by_row(h.all("Recce"));
    let choke = by_row(h.all("Choke point"));
    let reload = by_row(h.all("Reposition"));
    assert_eq!((recce.len(), choke.len(), reload.len()), (2, 2, 2), "{:?}", h.labels());
    for ((r, c), b) in recce.iter().zip(&choke).zip(&reload) {
        assert!((r.rect.center().y - b.rect.center().y).abs() < 4.0, "{:?} {:?} {:?}", r.rect, c.rect, b.rect);
        assert!((c.rect.center().y - b.rect.center().y).abs() < 4.0);
        assert!(r.rect.right() <= c.rect.left() && c.rect.right() <= b.rect.left());
        assert!(b.rect.height() >= 28.0 && b.rect.width() >= 100.0, "{:?}", b.rect);
    }

    // Untick Recce on the trucks: their old Recc logic goes, no new one.
    h.click_at(recce[1].rect.center());
    assert!(!h.app.map_armies[1].recce);
    let built = h.app.build_base_map().expect("base map");
    assert_eq!(built.text.matches("Name = \"Recce\";").count(), 1);
    assert_eq!(built.text.matches("Name = \"Choke Point\";").count(), 1);
    assert!(!built.text.contains("Trigger Recce Check Zone"), "old Recc stripped");
    assert!(built.text.contains("PlaneCoalitions = [2];"), "NATO spots the DPRK group");
    assert!(!built.text.contains("19000000"), "no placeholder text ids left");
    let eng = built.tables.get("eng").expect("english");
    assert!(eng.contains_text("Recon: Traffic Jam spotted. It is marked on your map."));
    assert!(eng.contains_text("Traffic Jam"), "the map tag is the short category");
    assert!(!eng.contains_text("RecceCP (DPRK)"), "no long card name on the map");

    // Load the base map back: the flags and the layout stay.
    let file = h.out("Recce_BaseMap.Group");
    std::fs::write(&file, &built.text).unwrap();
    let entity = crate::parser::parse_group_file(&built.text).unwrap();
    h.app.install_base_map(entity, &file).expect("load");
    let back: Vec<(bool, bool)> = h.app.map_armies.iter().map(|a| (a.recce, a.choke)).collect();
    assert!(back.contains(&(true, true)), "{back:?}");
    let again = h.app.build_base_map().expect("base map");
    let craters = |text: &str| {
        text.lines()
            .filter(|l| l.contains("crater_tnt"))
            .count()
    };
    assert_eq!(craters(&again.text), craters(&built.text));
    assert_eq!(again.text.matches("Name = \"Recce\";").count(), 1);
}

/// Grabbing a road column moves the trucks, not a waypoint that sits on
/// top of them, and the move is one undo step in the map's history.
#[test]
fn map_road_column_drag_moves_the_trucks_and_undoes() {
    let mut h = Harness::new("truck_drag");
    h.app.terrain_apply = false;
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(125_000.0, 200_000.0, 185_000.0, 265_000.0);
    h.tab("Forces");
    dialog::answer(vec![repo("TemplateExamples/GroundUnits/DropIns/DPRK Truck Run.Group")]);
    h.click("Load units…");
    assert_eq!(h.app.map_armies.len(), 1, "{}", h.status());
    h.tab("Map");
    h.wait_for_map();
    let map = h.find("Korea map").rect;
    let spot = |h: &Harness| h.app.map_armies[0].ground.as_ref().unwrap().spots[0].clone();
    // Put the second hop right beside the lead truck, as the Zone IN
    // straddle often does at this zoom.
    let lead = spot(&h);
    assert!(lead.network.is_some(), "a road column");
    {
        let s = &mut h.app.map_armies[0].ground.as_mut().unwrap().spots[0];
        let net = s.network.as_mut().unwrap();
        net.waypoints[1] = (lead.x + 150.0, lead.z);
    }
    h.settle();
    let before = spot(&h);
    let unit = h.app.map_screen_pos(map, before.x, before.z);
    assert!(
        h.app
            .map_screen_pos(map, before.path_waypoints()[1].0, before.path_waypoints()[1].1)
            .distance(unit)
            < 2.0,
        "the hop is under the truck"
    );
    h.drag(unit, unit + Vec2::new(24.0, 10.0));
    let moved = spot(&h);
    assert!(
        (moved.x - before.x).hypot(moved.z - before.z) > 1_000.0,
        "the trucks moved: ({:.0}, {:.0}) -> ({:.0}, {:.0})",
        before.x,
        before.z,
        moved.x,
        moved.z
    );
    assert_eq!(moved.path_waypoints(), before.path_waypoints(), "the hops stayed");
    assert_eq!(h.app.undo_label().as_deref(), Some("Moved units"));

    // An arrow after the move undoes first, then the move.
    h.key(Key::Num4);
    h.drag(map.center(), map.center() + Vec2::new(120.0, -60.0));
    assert_eq!(h.app.attack_arrows.len(), 1);
    h.key_with(Key::Z, CTRL);
    assert!(h.app.attack_arrows.is_empty());
    assert_eq!(spot(&h).x, moved.x, "the arrow undo leaves the trucks");
    h.key_with(Key::Z, CTRL);
    let back = spot(&h);
    assert_eq!((back.x, back.z), (before.x, before.z), "Ctrl Z moved them back");
    h.key_with(Key::Y, CTRL);
    assert_eq!(spot(&h).x, moved.x, "Ctrl Y moves them again");
}

/// The eraser (key 7) removes what it touches; the palette clears arrows
/// and the front. Each is one undo step.
#[test]
fn map_eraser_and_palette_clears_undo() {
    let mut h = Harness::new("eraser");
    h.tab("Map");
    h.wait_for_map();
    let map = h.find("Korea map").rect;
    let c = map.center();
    h.key(Key::Num4);
    h.drag(c, c + Vec2::new(120.0, -60.0));
    h.drag(c + Vec2::new(0.0, 40.0), c + Vec2::new(120.0, -20.0));
    assert_eq!(h.app.attack_arrows.len(), 2);

    h.key(Key::Num7);
    assert!(h.app.map_drawing_mode == MapDrawingMode::Erase);
    assert!(h.has("Eraser"), "the eraser is on the palette");
    h.click_at(c + Vec2::new(60.0, -30.0));
    assert_eq!(h.app.attack_arrows.len(), 1, "a click erases the arrow under it");
    assert_eq!(h.app.undo_label().as_deref(), Some("Erased an arrow"));
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.attack_arrows.len(), 2);

    // One drag across both arrows: one step.
    h.drag(c + Vec2::new(60.0, -70.0), c + Vec2::new(60.0, 40.0));
    assert!(h.app.attack_arrows.is_empty(), "the drag erased both");
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.attack_arrows.len(), 2, "one Ctrl Z brings both back");

    // Objectives go too.
    h.key(Key::Num5);
    h.click_at(c + Vec2::new(-150.0, 80.0));
    assert_eq!(h.app.east_objectives.len(), 1);
    h.key(Key::Num7);
    h.click_at(c + Vec2::new(-150.0, 80.0));
    assert!(h.app.east_objectives.is_empty());

    // Palette clears, beside the tools.
    h.key(Key::Escape);
    h.click("Clear all arrows");
    assert!(h.app.attack_arrows.is_empty());
    h.key_with(Key::Z, CTRL);
    assert_eq!(h.app.attack_arrows.len(), 2);
    assert!(!h.app.front_cleared);
    h.click("Clear the front line");
    assert!(h.app.front_cleared, "the front is cleared");
    h.key_with(Key::Z, CTRL);
    assert!(!h.app.front_cleared, "Ctrl Z brings it back");

    // At the smallest window the palette still fits above Undo / Redo.
    h.screen = Vec2::new(1280.0, 800.0);
    h.settle();
    let clear = h.find("Clear the front line").rect;
    let redo = h.find("Redo: Cleared the front").rect;
    let undo = h.find("Undo: Erased an objective").rect;
    assert!(clear.bottom() <= redo.top().min(undo.top()), "{clear:?} runs into {redo:?}");
}

/// Layers › Show Bullseye off hides both Bullseyes on the map (they cannot be
/// grabbed), keeps the Home Plates, and still exports every mark.
#[test]
fn map_layers_can_hide_the_bullseye() {
    use crate::warden::Kind;
    let mut h = Harness::new("hidebull");
    h.app.terrain_apply = false;
    let template = PathBuf::from(&h.app.map_template_dir);
    std::fs::create_dir_all(&template).unwrap();
    std::fs::create_dir_all(&h.app.harvest_db_dir).unwrap();
    std::fs::write(
        template.join("landscape_Korea_Cities.Group"),
        tiny_named_group("CitiesProvision"),
    )
    .unwrap();
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(40_000.0, 250_000.0, 120_000.0, 330_000.0);
    h.app.custom_front_xz = vec![(100_000.0, 0.0), (100_000.0, 499_200.0)];
    h.tab("Map");
    h.wait_for_map();
    h.settle();
    let map = h.find("Korea map").rect;
    let centre = h.app.map_screen_pos(map, 80_000.0, 290_000.0);
    assert_eq!(
        h.app.hit_warden(map, centre + Vec2::new(4.0, 0.0)).map(|m| m.kind),
        Some(Kind::Bullseye)
    );

    h.click("Layers");
    h.settle();
    h.click("Show Bullseye");
    h.settle();
    assert!(!h.app.bullseye_shown);
    assert_eq!(h.app.hit_warden(map, centre + Vec2::new(4.0, 0.0)), None);
    // A Home Plate is still on the map and can still be grabbed.
    let spots = h.app.warden_spots();
    let (home, (hx, hz)) = spots[3];
    assert_eq!(home.kind, Kind::HomePlate);
    let at = h.app.map_screen_pos(map, hx, hz);
    assert_eq!(h.app.hit_warden(map, at), Some(home));

    let out = h.out("hidebull.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Base Map");
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("NATO Bullseye") && text.contains("DPRK Bullseye"));
}

/// Settings › Map › Warden marks off: the map neither draws nor grabs them,
/// Export Base Map leaves the Warden group out, and the choice is kept.
#[test]
fn settings_can_leave_the_warden_marks_out() {
    let mut h = Harness::new("wardenoff");
    h.app.terrain_apply = false;
    let template = PathBuf::from(&h.app.map_template_dir);
    std::fs::create_dir_all(&template).unwrap();
    std::fs::create_dir_all(&h.app.harvest_db_dir).unwrap();
    std::fs::write(
        template.join("landscape_Korea_Cities.Group"),
        tiny_named_group("CitiesProvision"),
    )
    .unwrap();
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(40_000.0, 250_000.0, 120_000.0, 330_000.0);
    h.app.custom_front_xz = vec![(100_000.0, 0.0), (100_000.0, 499_200.0)];
    assert!(h.app.warden_marks, "on by default");
    assert!(h.app.settings_text().contains("warden=true"));

    h.tab("Settings");
    h.click("Warden marks (Bullseye and Home Plate)");
    h.settle();
    assert!(!h.app.warden_marks);
    assert!(h.app.settings_text().contains("warden=false"));
    assert_eq!(h.app.settings_saved, h.app.settings_text(), "saved at once");

    h.tab("Map");
    h.wait_for_map();
    h.settle();
    let map = h.find("Korea map").rect;
    let centre = h.app.map_screen_pos(map, 80_000.0, 290_000.0);
    assert_eq!(h.app.hit_warden(map, centre), None, "nothing to grab");

    let out = h.out("wardenoff.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Base Map");
    let text = std::fs::read_to_string(&out).unwrap();
    let root = crate::parser::parse_group_file(&text).unwrap();
    assert!(root.find_by_name("Warden").is_none(), "no Warden group");
    assert!(!text.contains("NATO Bullseye"));

    // Back on: the marks are grabbable again, and the file keeps the choice.
    h.app.apply_settings_text("warden=true\n");
    assert!(h.app.warden_marks);
    h.settle();
    assert!(h.app.hit_warden(map, centre + Vec2::new(4.0, 0.0)).is_some());
    h.app.apply_settings_text("warden=false\n");
    assert!(!h.app.warden_marks);
}

/// Warden icons: Bullseye at the AO centre and Home Plate on each side's
/// longest runway when the AO is set; any icon drags (one undo step), a new
/// AO lays them out again, and the base map writes the drawn marks (Bullseye
/// range rings, Home Plate outline), each for its own coalition, that load
/// back where they were.
#[test]
fn map_warden_icons_follow_the_ao_drag_and_export() {
    use crate::warden::{HomeSource, Kind, MARKS};
    let mut h = Harness::new("warden");
    h.app.terrain_apply = false;
    let template = PathBuf::from(&h.app.map_template_dir);
    let db = PathBuf::from(&h.app.harvest_db_dir);
    std::fs::create_dir_all(&template).unwrap();
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(
        template.join("landscape_Korea_Cities.Group"),
        tiny_named_group("CitiesProvision"),
    )
    .unwrap();
    // Suwon (K-13, 601) sits at about X 70.9 km, Z 288.6 km: NATO side of a
    // front at X 100 km.
    std::fs::copy(
        repo("assets/airfields/K-13_Suwon_AF_601.Group"),
        db.join("K-13_Suwon_AF_601.Group"),
    )
    .unwrap();
    let ao = crate::mapclip::WorldAabb::from_corners(40_000.0, 250_000.0, 120_000.0, 330_000.0);
    h.app.front_aabb = ao;
    h.app.custom_front_xz = vec![(100_000.0, 0.0), (100_000.0, 499_200.0)];
    h.tab("Map");
    h.wait_for_map();
    h.settle();

    let spots = h.app.warden_spots();
    let at = |mark: crate::warden::Mark| spots.iter().find(|(m, _)| *m == mark).unwrap().1;
    let (dprk_bull, dprk_home, nato_bull, nato_home) = (MARKS[0], MARKS[1], MARKS[2], MARKS[3]);
    assert_eq!(at(dprk_bull), (80_000.0, 290_000.0), "AO centre");
    assert_eq!(at(nato_bull), (80_000.0, 290_000.0), "AO centre");
    let home = at(nato_home);
    assert!(
        (home.0 - 70_869.0).hypot(home.1 - 288_613.0) < 2_000.0,
        "NATO Home Plate on Suwon's runway: {home:?}"
    );
    assert!(matches!(
        h.app.warden_auto.as_ref().unwrap().1.home_source(true),
        HomeSource::Field(_, len) if *len > 2_000.0
    ));
    assert_eq!(
        at(dprk_home),
        (120_000.0, 290_000.0),
        "no DPRK field: north edge"
    );

    // The two Bullseyes share the centre: the right half grabs NATO's.
    let map = h.find("Korea map").rect;
    let centre = h.app.map_screen_pos(map, 80_000.0, 290_000.0);
    h.drag(centre + Vec2::new(4.0, 0.0), centre + Vec2::new(40.0, 30.0));
    let spots = h.app.warden_spots();
    let moved = spots[2].1;
    assert_eq!(spots[2].0.kind, Kind::Bullseye);
    assert!(moved != (80_000.0, 290_000.0), "NATO Bullseye moved");
    assert_eq!(spots[0].1, (80_000.0, 290_000.0), "DPRK Bullseye stayed");
    assert_eq!(
        h.app.front_aabb, ao,
        "dragging an icon does not redraw the AO"
    );
    assert_eq!(h.app.undo_label().as_deref(), Some("Moved a Warden icon"));
    h.key_with(Key::Z, CTRL);
    assert_eq!(
        h.app.warden_spots()[2].1,
        (80_000.0, 290_000.0),
        "Ctrl Z puts it back"
    );
    h.key_with(Key::Y, CTRL);
    assert_eq!(h.app.warden_spots()[2].1, moved, "Ctrl Y moves it again");

    // Export, then load back: the moved icon stays where it was put.
    let out = h.out("warden.Group");
    dialog::answer(vec![out.clone()]);
    h.click("Export Base Map");
    let text = std::fs::read_to_string(&out).unwrap();
    let root = crate::parser::parse_group_file(&text).unwrap();
    let group = root.find_by_name("Warden").expect("Warden group");
    for mark in MARKS {
        let sub = group.find_by_name(&mark.group_name()).expect("subgroup");
        let icons: Vec<_> = sub
            .children
            .iter()
            .filter(|c| c.block_type == "MCU_Icon")
            .collect();
        // Bullseye: centre cross (3 + 2 corners) and the range rings;
        // Home Plate: one five-corner outline.
        let expect = match mark.kind {
            Kind::Bullseye => 5 + mark.rings().len() * crate::warden::RING_SIDES,
            Kind::HomePlate => 5,
        };
        assert_eq!(icons.len(), expect, "{}", mark.group_name());
        assert!(
            icons
                .iter()
                .all(|i| i.property("Coalitions") == Some(mark.coalitions())
                    && i.property("IconId") == Some("0")),
            "{}",
            mark.group_name()
        );
        let line = match mark.kind {
            Kind::Bullseye => crate::warden::BULLSEYE_LINE,
            Kind::HomePlate => crate::warden::HOME_PLATE_LINE,
        };
        assert!(icons.iter().any(|i| i.property("LineType") == Some(line)));
    }
    let eng =
        crate::locale::decode_locale_bytes(&std::fs::read(out.with_extension("eng")).unwrap())
            .unwrap();
    for text in ["Bullseye", "Home Plate", "10 nm", "40 nm", "15 km", "75 km"] {
        assert!(eng.contains(text), "{text} missing from {eng}");
    }

    dialog::answer(vec![out]);
    h.click("Load base map…");
    h.settle();
    let back = h.app.warden_spots()[2].1;
    assert!(
        (back.0 - moved.0).abs() < 0.01 && (back.1 - moved.1).abs() < 0.01,
        "{back:?} vs {moved:?}"
    );

    // A new AO lays all four out again.
    h.click("Reset AO");
    h.settle();
    let full = crate::mapclip::WorldAabb::full_map();
    let centre = (
        (full.x_min + full.x_max) * 0.5,
        (full.z_min + full.z_max) * 0.5,
    );
    assert_eq!(h.app.warden_spots()[2].1, centre);
}


/// Loading a mission replaces the airfield setup of the one before it: the
/// old air starts leave the bank and airbases lose the aircraft, scramble
/// and side they had.
#[test]
fn loading_a_mission_clears_the_previous_airfield_setup() {
    let mut h = Harness::new("load_clears_airfields");
    h.app.harvest_db_dir = repo("assets/airfields").display().to_string();
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(100_000.0, 250_000.0, 160_000.0, 300_000.0);
    let place = |name: &str, nato: bool, x: f64| crate::airstart::PlacedAirStart {
        field: crate::airstart::default_field(name, nato),
        x,
        z: 270_000.0,
    };
    h.app.placed_air_starts = vec![place("Old CAP", false, 120_000.0)];
    h.app.air_starts = vec![h.app.placed_air_starts[0].field.clone()];
    let old = h.app.build_base_map().expect("old base map");
    h.app.placed_air_starts = vec![place("New CAP", true, 130_000.0)];
    h.app.air_starts = vec![h.app.placed_air_starts[0].field.clone()];
    let new = h.app.build_base_map().expect("new base map");

    let file = h.out("Old.Group");
    h.app
        .install_base_map(crate::parser::parse_group_file(&old.text).unwrap(), &file)
        .expect("load old");
    assert!(!h.app.airbases.is_empty(), "the database was scanned");
    h.app.airbases[0].planes = vec![crate::airstart::default_plane("f51d")];
    h.app.airbases[0].side_override = Some(!h.app.airbases[0].nato);
    h.app.airbases[0].scramble.enabled = true;
    let mut by_hand = h.app.airbases[0].clone();
    by_hand.from_folder = false;
    by_hand.path = h.out("By hand.Group");
    h.app.airbases.push(by_hand);

    h.app
        .install_base_map(crate::parser::parse_group_file(&new.text).unwrap(), &h.out("New.Group"))
        .expect("load new");
    let names = |list: &[crate::airstart::AirStartField]| {
        list.iter().map(|f| f.name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(names(&h.app.air_starts), ["New CAP"]);
    let placed: Vec<_> = h.app.placed_air_starts.iter().map(|p| p.field.clone()).collect();
    assert_eq!(names(&placed), ["New CAP"]);
    let slot = &h.app.airbases[0];
    assert!(slot.planes.is_empty() && slot.side_override.is_none() && !slot.scramble.enabled);
    assert!(h.app.airbases.iter().all(|slot| slot.from_folder), "hand-loaded airbase gone");
    let again = h.app.build_base_map().expect("again");
    assert!(again.text.contains("\"New CAP\""));
    assert!(!again.text.contains("Old CAP"));
}

#[test]
fn the_rail_shows_the_version_and_a_newer_release_opens_settings() {
    use crate::release::{PublishedRelease, ReleaseLook, VERSION, VersionOrder};
    let mut h = Harness::new("release");
    let version = format!("Version {VERSION}");
    let line = h.find(&version);
    assert!(line.rect.right() <= shell::RAIL_W + 1.0, "version line sits in the rail");
    assert!(
        !h.labels().iter().any(|l| l.starts_with("Newer release")),
        "no newer-release link before GitHub answers"
    );
    h.nav("Settings");
    assert!(h.has(&format!(
        "This copy is {VERSION}. GitHub has not been checked yet."
    )));
    assert!(h.has("Check again"), "Settings › Version can ask again");

    h.nav("Map");
    h.app.release.set_for_test(ReleaseLook::Ready {
        published: PublishedRelease {
            tag: "v9.9-Beta".into(),
            page: "https://github.com/eszyman/il2missionutility/releases/tag/v9.9-Beta".into(),
        },
        order: VersionOrder::Behind,
    });
    h.settle();
    h.click("Newer release: v9.9-Beta ›");
    assert!(h.app.page() == Page::Settings, "the link opens Settings");
    assert!(h.has(&format!(
        "This copy is {VERSION}. A newer release, v9.9-Beta, is on GitHub."
    )));
    assert!(h.has("Open the release on GitHub"));

    h.nav("Template");
    h.click(&version);
    assert!(h.app.page() == Page::Settings, "the version line opens Settings too");

    // Reset all keeps what GitHub said.
    h.click("Reset all");
    let clear = h
        .all("Clear")
        .into_iter()
        .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .expect("confirm Clear");
    h.click_at(clear.rect.center());
    assert!(h.has("Newer release: v9.9-Beta ›"), "kept through Reset all");
}

#[test]
fn settings_point_the_map_at_its_photos() {
    // A close-up set only: a lod0 set would be shared by every test's map.
    let root = std::env::temp_dir().join(format!("il2mu_ui_photos_{}", std::process::id()));
    let capture = root.join("References").join("MapCapture");
    std::fs::create_dir_all(capture.join("tiles")).unwrap();
    std::fs::write(
        capture.join("calibration.json"),
        r#"{"mpp_z": 10.0, "mpp_x": 10.0, "viewport": [0, 0, 100, 100]}"#,
    )
    .unwrap();
    std::fs::write(
        capture.join("tiles").join("index.jsonl"),
        r#"{"file": "r0000_c0000.png", "row": 0, "col": 0, "z_left": 1000.0, "x_top": 2000.0}"#,
    )
    .unwrap();

    let mut h = Harness::new("mapphotos");
    assert!(h.app.settings_text().contains("map_photos=\n"), "empty by default");
    h.app.apply_settings_text(&format!("map_photos={}\n", root.display()));
    assert_eq!(h.app.map_photos_folder, root.display().to_string());
    assert!(
        h.app
            .settings_text()
            .contains(&format!("map_photos={}\n", root.display())),
        "kept in settings.ini"
    );
    h.nav("Settings");
    h.settle();
    assert!(h.has("MAP PHOTOS (HIGH DETAIL)"), "{:?}", h.labels());
    assert!(
        h.has(&format!(
            "Close-up photos (zoom 8× to 48×): {}",
            capture.display()
        )),
        "{:?}",
        h.labels()
    );
    assert_eq!(h.app.map_zoom_max(), 48.0, "the Map page found the close-up set");
    assert!(h.app.editor_map_on);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn zoom_stops_at_12x_without_the_photos_and_says_why() {
    if crate::editormap::PhotoCheck::find(None).close_up.is_some() {
        return; // References\\MapCapture is here (a dev checkout): no cap.
    }
    let mut h = Harness::new("zoomcap");
    h.app.map_zoom = 12.0;
    h.app.bump_map_zoom(1.25, None);
    assert_eq!(h.app.map_zoom, 12.0);
    assert!(
        matches!(&h.app.status, Status::Info(text) if text == super::map::MAP_ZOOM_CAP_NOTE),
        "the cap note is shown"
    );
    h.app.status = Status::Idle;
    h.app.bump_map_zoom(1.25, None);
    assert!(matches!(h.app.status, Status::Idle), "said once");
}

#[test]
fn settings_keep_random_flight_names() {
    let mut h = Harness::new("randmarks");
    assert!(h.app.random_marks, "on by default");
    assert!(h.app.settings_text().contains("random_marks=true"));
    h.app.apply_settings_text("random_marks=false\n");
    assert!(!h.app.random_marks);
    assert!(h.app.settings_text().contains("random_marks=false"));
    h.app.apply_settings_text("random_marks=true\n");
    assert!(h.app.random_marks);
    h.nav("Settings");
    h.settle();
    assert!(
        h.has("Random flight names and tail numbers"),
        "{:?}",
        h.labels()
    );
}

#[test]
fn a_strike_flies_the_altitude_set_on_the_library_page() {
    let heights = |root: &crate::ast::Il2Entity, kind: &str| {
        let mut out = Vec::new();
        root.for_each(&mut |e| {
            if e.block_type == kind {
                out.push(e.property("YPos").unwrap().parse::<f64>().unwrap());
            }
        });
        out
    };
    let mut h = Harness::new("strikealt");
    h.app.terrain_apply = false;
    h.app.front_aabb =
        crate::mapclip::WorldAabb::from_corners(100_000.0, 100_000.0, 200_000.0, 200_000.0);
    h.tab("Air Support Library");
    h.app.stage_library_package(1);
    {
        let draft = h.app.air_draft.as_mut().expect("draft");
        draft.kind = Some(map::PackageKind::Strike);
        draft.as_objective = false;
    }
    h.settle();
    // The strike page has its own altitude, on the package's own height.
    assert!(h.has("Altitude"), "{:?}", h.labels());
    {
        let draft = h.app.air_draft.as_mut().unwrap();
        assert_eq!(draft.strike_altitude_m, 0, "untouched keeps the package height");
        draft.strike_altitude_m = 2500;
        draft.target = Some(map::StrikeObjective {
            label: "Tanks".into(),
            class: crate::template::StrikeTargetClass::Tanks,
            x: 150_000.0,
            z: 150_000.0,
            may_not_spawn: false,
        });
    }
    assert!(h.app.commit_air_package(), "{}", h.status());
    let root = &h.app.map_missions[0].root;
    assert!(heights(root, "Plane").iter().all(|y| (y - 2500.0).abs() < 1.0), "{:?}", heights(root, "Plane"));
    assert!(heights(root, "MCU_Waypoint").iter().all(|y| (y - 2500.0).abs() < 1.0));
    assert_eq!(map::strike_altitude(root), 2500);
    // The home proximity reaches the flight at its new height.
    let check_prox = |root: &crate::ast::Il2Entity, height: f64| {
        let mut seen = 0;
        root.for_each(&mut |e| {
            if e.block_type == "MCU_Proximity" && e.name().is_some_and(|n| n.starts_with("WP 2 Prox")) {
                seen += 1;
                let y: f64 = e.property("YPos").unwrap().parse().unwrap();
                let d: f64 = e.property("Distance").unwrap().parse().unwrap();
                assert!((y - height).abs() < 1.0, "{y}");
                assert!(d >= height && d < height + 2_000.0, "{d} for {height}");
            }
        });
        assert!(seen > 0);
    };
    check_prox(root, 2500.0);
    // Lowered on the sortie afterwards, the reach comes down with it.
    let root = &mut h.app.map_missions[0].root;
    assert!(crate::template::set_strike_altitude(root, 800.0));
    assert_eq!(map::strike_altitude(root), 800);
    check_prox(root, 800.0);
    // Nothing goes below the floor.
    crate::template::set_strike_altitude(root, 10.0);
    assert_eq!(
        map::strike_altitude(root) as f64,
        crate::template::STRIKE_MIN_ALTITUDE_M
    );
    // Edit opens on the sortie's height and keeps it.
    h.app.edit_placed_mission(0);
    h.settle();
    assert!(h.app.commit_air_package(), "{}", h.status());
    assert_eq!(
        map::strike_altitude(&h.app.map_missions[0].root) as f64,
        crate::template::STRIKE_MIN_ALTITUDE_M
    );
}

#[test]
fn a_raised_strike_keeps_its_escort_spacing_and_stays_under_the_ceiling() {
    let def = crate::airtask::builtin_library()
        .iter()
        .find(|d| d.id == "il10_strike")
        .unwrap()
        .clone();
    let mut root = crate::airtask::build_sortie(&def, (150_000.0, 150_000.0)).unwrap();
    // A second flight 1000 m above the first (an escort).
    let mut first = true;
    let mut lead = 0.0;
    root.for_each_mut(&mut |e| {
        if e.block_type == "Plane" {
            let y: f64 = e.property("YPos").unwrap().parse().unwrap();
            if first {
                lead = y;
                first = false;
            } else {
                e.set_property("YPos", format!("{:.3}", y + 1000.0));
            }
        }
    });
    assert!(crate::template::set_strike_altitude(&mut root, lead + 500.0));
    let mut ys = Vec::new();
    root.for_each(&mut |e| {
        if e.block_type == "Plane" {
            ys.push(e.property("YPos").unwrap().parse::<f64>().unwrap());
        }
    });
    assert!((ys[0] - (lead + 500.0)).abs() < 1.0);
    assert!(ys[1..].iter().all(|y| (y - (lead + 1500.0)).abs() < 1.0), "{ys:?}");
    // Far above what an IL-10 reaches: each aircraft stops at its ceiling.
    crate::template::set_strike_altitude(&mut root, 20_000.0);
    root.for_each(&mut |e| {
        if e.block_type == "Plane" {
            let y: f64 = e.property("YPos").unwrap().parse().unwrap();
            let ceiling = crate::model_spec::ceiling_m(e.property("Script").unwrap().trim_matches('"'));
            assert!(y <= f64::from(ceiling) + 0.5, "{y} over {ceiling}");
        }
    });
}
