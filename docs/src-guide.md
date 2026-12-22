# IL-2 Group Generator — `src/` module guide

> **For humans and AI models.** Read this before editing `src/`.
> One entry per file: what it owns, key public API, and which UI mode(s)
> use it. Entries are verified against the source as of the initial release.

## Ground rules

- Binary crate (`src/main.rs` only — there is no `lib.rs`). It generates
  IL-2 Sturmovik: Great Battles `.Group` / `.Mission` text files for the
  Korea map.
- `ui.rs` is the GUI anchor. Mode panels move into `src/ui/<mode>.rs`
  (Template is `ui/builder.rs`, Map is `ui/map.rs`, Airfield is
  `ui/airfield.rs`). The other egui files are `shell.rs`
  (shared page chrome and widgets), `theme.rs` (design tokens, fonts,
  visuals) and `help.rs` (detached Help window). Every other file is
  logic/data with no egui imports.
- Files are parsed by `parser` into an `ast::Il2Entity` tree (named
  blocks). Generation modules build trees; `serialize` writes them back
  to text. Unknown keys are kept; never invent a schema.
- Most Generate/Export paths go through `save_with_sidecars` (in
  `ui.rs`), which writes the group plus merged translation sidecars
  (`.eng`, …). Fighter Pack writes the group only. Map base maps write
  the group, then merge/overlay sidecars separately.
- Coordinates: world = game meters, **X north** (up on the Korea map),
  **Z east**. Full map square is `geo::MAP_MIN`/`MAP_MAX` = 0…499_200.
  Parking grid is `placement::MAP_MIN`/`MAP_MAX` = 40_000…470_000 with a
  10 km step. Map image UV/`Pos2` conversions live in `ui/map.rs`.
- `build.rs` embeds `assets/models/*.png` into `model_spec` (deduped
  identical bytes). Do not parse model images at runtime.
- Assets in `assets/`: unit SVG icons, Korea map JPEGs, `Models.Group`
  (+ language sidecars), `Payloads.txt`, `gamedata/highways.ini` /
  `gamedata/railroads.ini` (road and rail centerlines), `roads.svg` /
  `railroads.svg` (on disk, not the placement network),
  `combined_terrain.bin`, and per-model PNGs under `assets/models/`.

## Files

### `ui.rs` — egui front-end
The GUI anchor. Owns `GroupGeneratorApp` (all state), the mode rail, and
every mode that has not moved out yet. `save_with_sidecars` stays here.
Calls into logic modules only through their public APIs; contains no AST
work and no generation logic. Help content is rendered by `help.rs`.
**All modes.**

Mode panels live in `src/ui/<mode>.rs`, declared from `ui.rs`
(`mod builder`, `mod map`, `mod airfield`). There is no `src/ui/mod.rs`: `ui.rs` is the
module, and the folder holds its children. Each child is an
`impl GroupGeneratorApp` plus that mode's widgets. State fields stay on
the app in `ui.rs`.

Since 2026-12-04 the rail is a navigation tree (`shell::nav_tree`, `NAV`,
`Page` in `ui.rs`): Map › Airfields; Forces › Template › (Army Generator,
Air Support Library), Automatic Fighters, Exclusive Activation; Mission ›
Objectives, Weather, Briefing; Settings. `self.mode` is the page's
`AppMode` (`AirTasking` is the Air Support Library page); `mission_view`
picks the part of Mission. Template and Army Generator can send groups on
without a file through a per-process temp "Session library"
(`write_library_group` in `ui.rs`).

### `ui/settings.rs` — Settings page
The four folders (Templates, Army Generator, Air Support Library,
Airfields), the harvester options and Map › Warden marks (`warden_marks`,
key `warden`; off = `draw_warden` / `hit_warden` / `stamp_warden` skip the
marks), saved to
`%APPDATA%\IL2MissionUtility\settings.ini`. `folder_groups` lists a
folder's top-level `.Group` files (cached a few seconds) for the page lists;
`in_folder` points a file dialog at a folder. The same file keeps the open
page as `page=` (`view_key` / `go_view_key`, `VIEW_KEYS`; Activation keeps
Timer / Scramble / Exclusive): `save_view` (end of every frame) writes the
file when the page changed, `load_settings` reopens it, and a file that
exists but could not be read is never written over by a page change
(`settings_unreadable`). Reset all stays on the page. `version_section`
shows `release::ReleaseCheck` (this copy vs the latest GitHub release),
the release link and Check again. `map_photos_section` is Map photos
(`map_photos_folder`, key `map_photos`): a folder row, a ✔ / ✖ line for each
photo set from `editormap::PhotoCheck::find`, a note when the loaded set is
from another folder (it stays until restart), and `MAP_PHOTO_STEPS` while a
set is missing. A change calls `rearm_map_photos` (map.rs), which looks again
for any set not loaded yet. **Settings.**

### How a mission ends (`ending.rs`, 2026-12-16)
`objectives::apply_objectives` wires kills to one counter per goal, each with
its own 5 s `delay timer`, and hands the rest to `ending::build`. `find_strikes`
lists every group with a bring-up timer, an end timer, planes and a ground
attack (no CAP); a strike is tied to a goal by its planes or by an aim within
`TIE_REACH_M`. Blocks, all in the Objectives group: `Goal n Entry` (the first to
fire switches the other entries and the raid checks off, runs `Stop Advances`
and closes Zone INs), `Goal n Check` → one `Goal n Clear k` per tied strike →
`Air Clear`; `Strike Launched k` / `Strike Finished k` switch strike k's Clear
timers and rerun the checks (the only blocks a sortie may link to);
`NATO Raid …` for a failed raid; `NATO Goal Met`, `… Won`, `… Did Not` for the
result; `Mission End Once` starts the 300 s countdown, `Mission Result` at 300 s,
Translator Mission End at 305 s. **Rule:** never fire `MCU_TR_MissionObjective`
before the end; the dedicated server ends the mission on it. Scenario tests run
the blocks in `airtask::logic_sim`, which now counts `MCU_Counter`.
2026-12-17: `hook_goals` lets a goal counter switch its side's `NATO Raid Failed`
off at once (the goal itself counts 5 s later); a target that falls after the
raid failed still counts, so both sides win. `Strike::zones` also holds what
opens the zones again (`n Open Zones` and its `IN - ENABLE` timer in Exclusive
Activation), so `No More Strikes` keeps exclusive plans closed. An
`MCU_CMD_AttackTarget` aims at the object behind its target entity, not at its
own icon, and never at a Plane.

### Scenery is written once
`generate_front` runs `drop_doubled_scenery` right after `place_ref_groups`,
before objectives and hooks: same block type and model within 0.5 m and the
same heading is one object, whichever groups the copies came from. It keeps
the copy with a working `MCU_TR_Entity`, then the airfield's, and clears a
`LinkTrId` that leads to anything but an entity.

### Repairs on Generate (saved sorties keep their logic)
`build_base_map` (`ui/map.rs`) ends with `template::repair_home_prox` (no
`PlaneCoalitions` on `WP 2 Prox`; Distance is hypot(WP 2 Area + 100, height)),
`template::end_strikes_once` (a single strike flight: `MISSION END` switches
itself off through `End Once Off`, the bring-up timer switches it on through
`End Once On`, so a failsafe that runs out after the flight is lost cannot end
the sortie again; also in `generate_template` and the sortie and exclusive
exports; several flights end once through `FLIGHTS HOME`),
`template::ground_ai_rtb` (`AiRTBDecision` 0 on every Plane, and
`AIRTBDecision` 0 in airfield and air start plane lists, unless the user ticked
it; the sortie, exclusive, fighter, army and airfield exports call it too. A
tick is marked in `Desc`: `AI RTB` on the Plane, `AI RTB 1,3` with the list
positions on the Airfield. Files carry the setting on without the mark, so only
marked aircraft load with it on: with it on, an
aircraft that is hit or out of fuel or ammo drops its orders and lands at the
nearest runway of either side, which for a strike is the field it just hit),
`airtask::drop_stray_kills` (OnKilled links outside their own sortie or
section, also run by `install_base_map` on load),
`objectives::drop_foreign_links` (nothing outside the Objectives group reaches
into it except a kill on a goal counter and the strike hooks; loading strips
all of them with `drop_objective_links`) and
`marks::repair_repeated_slots`. A fix in `generate_template` alone does not
reach a sortie that was loaded from a mission or a package. **Rule for
`MCU_Proximity`:** link two objects, or link one and set `PlaneCoalitions`;
never both. With a coalition the game takes any aircraft of that side near
either object.

### The two strike methods (`template.rs`, 2026-12-16)
`apply_mission_package(Strike)` → `strike_orders` picks by the lead:
`is_heavy_bomber` → `heavy_strike_orders`, anything else →
`light_strike_orders` (the recipe of the saved F-51D / Yak-9P / IL-10
packages: IP → WP 3 on the target, Area 5 km, starts AttackArea and Time on
Target → out of bombs / ammo or time → Force Complete → 6 s → re-form → WP 2).
No light strike uses `Time on Target Prox`; that start is only an option in
the Time on Target panel. `OrderSpec::leg_failsafes` (Time on Target) gives a
waypoint-started strike FAILSAFE IP (off when WP 3 is reached, so it covers
the whole way out), FAILSAFE WP2, `WP 2 Prox` and the FLIGHTS HOME gate. Load
sets it from a FAILSAFE IP timer; the saved packages have none and are written
back unchanged. Engage is never added by the package.

### `richpaste.rs` — formatted paste into the briefing
Turns a paste into a styled `mission::Briefing`, which the editor puts in with
`Briefing::insert`. `from_tags`: tags written in the text (`<ul>` without
`<li>` is underline; an unknown or unclosed tag stays text; None when there is
no tag). `from_clipboard`: the `HTML Format` entry from Word or a browser, its
styles laid onto the plain text so line breaks match a plain paste; falls back
to the HTML's own text when the two differ. `clipboard_html` reads that entry
(Windows only, `clipboard-win`; tests use `ui_tests::clipboard`). Called by
`take_styled_paste` in `ui/mission.rs`, which rewrites the frame's `Paste`
event before the TextEdit reads it. `MissionWork::copied` keeps the styles of
text copied inside the briefing. **Mission.**

### `release.rs` — latest GitHub release (same check as Callsign)
`ReleaseCheck` (`GroupGeneratorApp::release`, kept through Reset all):
`start` GETs `api.github.com/repos/eszyman/il2missionutility/releases/latest`
on a worker (8 s timeout, reqwest blocking + rustls) and repaints when the
answer is in; `run()` starts it once, Settings › Version › Check again
starts it again. `compare_versions` reads `CARGO_PKG_VERSION` and the tag by
their numbers (`v1.0-Beta` = 1.0.0; text after `-`/`+` ignored). `newer()`
feeds the rail's **Newer release: <tag> ›** link (`shell::nav_tree`'s
`newer`), which opens Settings like the **Version x.y.z** line above Reset
all. Nothing is downloaded or replaced. Never reaches the network under
`cfg(test)`; `set_for_test` sets an answer. Bump `version` in `Cargo.toml`
before tagging a release. **Rail, Settings.**

### `ui/builder.rs` — Template Builder tab
The Template page: sub-modes Formation (models, formation view, settings)
and Order of battle (order tree, selection on the right), Load / Export /
Reset, and Send to (`send_template`). `ui.rs` calls `template_page`, `generate_unit_template`,
`load_template_now`, `reset_template_confirmed`, `tpl_fingerprint`,
`tpl_restore`, and `sync_template_waypoint_speed`. Group text is still
built by `template.rs`. **Template.**

### Air Support Library packages (`ui/map.rs`, 2026-12-17 UI review)
- **Pick places the package.** `take_map_target` ends in `place_picked_package`:
  it calls `commit_air_package` at once. A new package goes to Activation ›
  Timer with its sortie selected (or opens the next file in `air_queue`); an
  edited one (`draft.editing`) reopens in the Library; a Duplicate and
  retarget copy (`retarget_copy`) goes back to the Timer. A failed commit
  shows the draft and the reason in the Library.
- **Edit keeps launch settings.** `commit_air_package` rebuilds the sortie;
  `KeptSortieSettings::of` / `apply` carry over `air_task`, weight, runs,
  spread, start, enabled, sequence, hidden and `objective_mission`.
- **Strike target as objective.** Not stored on the mission: `strike_is_objective`
  reads whether the side's objective picks hold a block within
  `OBJECTIVE_REACH_M` of `strike_aim_points`. `set_strike_objective(i, on)`
  adds through `add_objective_blocks` (shared with the Objectives pick) or
  removes those blocks. `AirPackageDraft::as_objective` (default from
  `strike_as_objective`, the last choice) is applied on commit; a retarget moves it.
- `stage_air_group` preselects Strike / Fighter Sweep (`package_is_heavy` →
  strike only). `duplicate_and_retarget` copies, edits the copy and opens the pick.
- `objective_summary(side)` gives the "wins when" lines on Objectives with
  `objectives::destruction_count`.

### `ui/map.rs` — Map tab
The Map page: Korea map drawing, the Period / Forces / References /
Terrain dock, AO lock, fighter textures, and the height-store controls.
`ui.rs` calls `map_page`, `generate_front_file`, `load_base_map`,
`apply_terrain`, `add_terrain_note`, and the undo / tool hooks. Heights
load through `terrain::open_store` (baked `assets/korea_100m.hgt`, with
a newer AppData file merged on top). Placed fighters use
`EasternFighter.svg` and `NatoFighter.svg` as authored (paint angle 0).
Group text is still built by `frontlines.rs` and the other map modules.
**Undo:** `MapHistory` (field `map_history`) is one linear undo/redo
history for Map, Forces, Air Support Library and Automatic Fighters.
`settle_map_history` runs after every frame (not while a mouse button is
down, a text field has the keyboard, or a stroke is half drawn) and turns
any change in `map_parts` (hashed units, fighters, objectives, missions,
bank, air starts, refs, lines, AO) into a step holding the previous
`MapForces` snapshot. Actions name their step with `record_map_undo`
(sets `pending`); otherwise `MapParts::change_label` does ("Moved units").
`undo_map_step` / `redo_map_step` restore whole snapshots
(`restore_map_forces`). Snapshots share the reference list and mission bank
(`Arc`) and `MapArmySlot::entity` is an `Arc`, so a step is cheap.
Tool 7 is the eraser (`MapDrawingMode::Erase`, `erase_at`); the palette also
has Clear all arrows / Clear the front line. `hit_route_waypoint` lets a unit
marker win over a waypoint drawn on top of it.
**Map.**

### `ui/airfield.rs` — Airfield tab
The Airfield page: load and export panels, the harvest section, field
spawn, and the air-start bank. The Airbases list splits fields inside the
map area (the box plus 10 km) from the rest, then splits that area into
DPRK and NATO by the front. Data required shows when a field in that area
has no runway group. `ui.rs` calls `airfield_page`,
`export_airfield`, `load_airfield`, and `poll_harvest`. State stays on
the app. Group text is still built by `crate::airfield`, `harvest.rs`, and
`airstart.rs`. **Airfield.**

Since the 2026 redesign (`docs/ui-redesign/README.md`) every tab is a
`*_page(ctx)` that adds fixed side panels and a center, each scrolling
on its own; `update()` draws the mode rail, header and status bar
around them. Per-tab undo snapshots (`shell::Undo`; the map pages use
`map::MapHistory` instead), confirmation
dialogs (`Confirm`) and unsaved-edit checks (`tpl_fingerprint`,
`map_fingerprint`) live here too.

`ui_tests.rs` (compiled with `cargo test` only) drives the whole app on a
headless `egui::Context`: it finds widgets by their AccessKit labels,
clicks, drags and types, and answers file dialogs from a queue
(`dialog::answer`) so Load / Generate run end to end into a temp folder.
Custom-painted widgets set `widget_info` so the tests (and screen readers)
can find them.

### `theme.rs` — design tokens
Color tokens (`theme::c`: ground, accent and neutral ramps, DPRK / NATO /
FRONT / WARN), the embedded Barlow fonts (Hack as the last fallback for
arrows), text sizes (12 px minimum) and light-only egui visuals.
`theme::apply` runs once at startup. **All modes.**

### `shell.rs` — page chrome and shared widgets
Mode rail, page header with the `Ctrl G` primary button, status bar with
Undo, cards, blueprint panels, section titles, hints with "Help ›",
28 px links, tags, segmented controls, map tool buttons and banner,
settings sections, confirmation dialog, `Undo<T>`, side markers, and
`read_shortcuts` (Ctrl G / O / Z / Y / 1–6, F1, Esc, map keys 1–6).
Presentation only. **All modes.**

### `ast.rs` — `Il2Entity`: the .Group AST
The schema-agnostic in-memory tree every loaded or generated `.Group`
becomes: `block_type`, typed `index`/`targets`/`objects` mirrors, raw
`properties: Vec<(String, String)>` (serialization source of truth —
file order, original quoting and decimal precision), and `children`.
Conventions that trip people up: `property()` returns the raw **quoted**
value while `name()` strips quotes; typed fields must be kept in sync
with their raw properties via `set_targets`/`set_objects`/`append_target`/
`replace_target_id` (direct field mutation leaves the property stale);
`set_existing_property` refuses to introduce keys the prototype lacks
(no plane-only keys on ground units); position writes (`translate_xz`,
`set_ypos`, mapnet's `set_xz`-style helpers) preserve the original
decimal count. Traversal: `for_each`/`for_each_mut` (take `&mut F`),
`find_by_name(_mut)`, `max_index`, `collect_indexes`, `count_block_type`,
`pos_xz`/`first_xz`. `parser` builds it, `serialize` emits it; every
generation module transforms or holds it. **All modules.**

### `aircraft.rs` — aircraft & country tables
Static Fighter Pack / Template identity tables, not catalog models.
`AIRCRAFT_TYPES` (id/label/script/model for the seven Korea fighters),
`COUNTRIES` (501 USSR, 502 DPRK, 503 PRC, 601 USA), `aircraft_by_id`,
`default_skill` / `loose_skill` / `pair_skills` (lead never below
wingman), 1950s `flight_number` / `flight_color` / `plane_display_name`
(Red 12, White 21, …), `encode_tcode` / `encode_tcode_color` (IL-2
glyph strings), `callsign_for` (MiG-15bis on 501 → Honcho 12), and
`plane_coalitions_for_country` (500-series watches `[2]`, 600-series
watches `[1]` — the *other* coalition, for fighter-pack checkzones),
and pack naming (`country_pack_tag`, `linked_fighter_pack_name`,
`fighter_pack_filename` — USSR/DPRK/PRC/USA from the country code).
**Fighter Pack, Template, Map.**

### `airfield.rs` — SP airfield → multiplayer
`inspect_airfield` / `AirfieldInfo` (player planes, checkzones to
unlink, strip count, vehicles/AI planes/blocks) and `clean_airfield`
(delete the player plane + entity and the SP graph hanging off them —
takeoff, music, objectives, tiny `CZ_PLAYER_OUT` bubbles; retarget
object-linked checkzones and set `PlaneCoalitions`).
`EASTERN_PLANE_COALITIONS` = `[1]`, `WESTERN_PLANE_COALITIONS` = `[2]`.
`CleanReport` is the export summary. `strip_ai_planes` drops the
remaining AI `Plane`s the same way (no proximity rules). **Airfield mode,
harvest.rs.**

### `harvest.rs` — `_gen.mission` → airfield database
Cuts the start airfield out of a Task Editor `_gen.mission` (radius around
the `Airfield` block, nearest-field split, link closure for logic up to
20 km out), cleans it with `airfield.rs`, and files it into a database
folder: `raw/` archive, `<name>_<country>.Group` + sidecars, `catalog.Group`
(`AirfieldRecord` rows, upserted), `models.tsv`. `harvest_root` is pure;
`harvest_file` does the I/O. `place_field_spawn` is a field spawn: it moves
that field's fakefield to the hold-short, nose toward the runway, and writes
its own aircraft list (not the air-start bank). Engine running uses
`graphics\airfields\fakefield_rnwspawn.mgm` and
`LuaScripts\WorldObjects\Airfields\fakefield_rnwspawn.txt`, `StartType` 1,
`SnapTo` 0, altitude 0. Engine off, parking keeps that same hold-short and
writes `StartType` 2 and `SnapTo` 2. It does not move the field onto a Type 3
pad. `None` for the takeoff heading uses the base end; a heading picks the
into-wind threshold. Defaults are the Korea Missions folder and
`Template\MP Airfields`. `GenWatcher` polls the Missions folder and reports a
rewrite once it has been stable for 1.5 s. Drops `#` comments and the
`Options` header before parsing (`WindLayers` rows are not `.Group` syntax).
**Airfield mode.**

### `scramble.rs` — airbase scramble flights (multiplayer)
`add_scramble(root, cfg, takeoff_heading, start_delay_s)` strips any old
`Scramble` group (`strip_scramble`, links scrubbed) and writes a new one into
one airfield group; the settings go on the group's Desc (`Scramble v2 …`,
`read_scramble`). Geometry from `harvest::taxi_layout` (field-spawn departure
end and hold-short; nearest taxiway node when there is none). Elements:
**runway** 0–2 (80 m past the threshold, `NoTaxiTakeoff 1`), **ramp** 0–4
(taxiway behind the hold-short by shortest taxi distance, every 35 m along a
segment so a long one holds a queue, one branch, nose to the runway, ≥ 50 m
from the player spawn and never nearer the centerline than it; spill into the
nearest parking), **parked** 0–4 (clear Type 2
nodes, open spots before hangar spots (`hangar_points`), nose along the node's
own taxi link (`neighbours`), own spots per set, engine running — engine-off AI
ignored Take Off). Ramp and parked aircraft are each their own plane (no
formation, `Flight::formation` false): Take Off goes to every aircraft and each
has its own climb-out chain from its own OnPlaneTookOff (wingmen keeping
formation on the ground drove straight at their slot and crashed); the runway
pair stays a formation. **Randomized like Automatic
Fighters:** `cfg.types` (id + skill) × each element's (min, max): one max-size
flight per type per wave/set (all hidden), and a `roll` (the fighter pack's
equal-odds waterfall, 0.25 s steps, "won" deactivates the later picks) picks
type × size; the pick activates the first N entities and fires (alert) or
arms (parked) that type's Take Off. Alert: `Scramble alert zone` polled every
5 s → `Scramble alert request` → `Scramble alert launch` (poll off, open wave
gate); parked: OnDamaged on entity-linked field objects within 3 km and on the
parked aircraft, and OnDamaged/OnKilled on up to 60 static trucks, aircraft,
hangars and stores near the field that get an entity of their own (`Scramble
damage hooks`, `hook_static_blocks`; strip unhooks them), + optional
`Scramble over field` → `Scramble field hit` → every set's `… go` (plain chain,
no shared cap): only the set in parking has its rolled type's go armed; go →
Take Off + `Scramble parked {k} gone` + `Scramble parked cooldown {k}` → roll
the next set. A gate closes itself, starts `… release k` (defend +
5 min) and its cooldown (alert: open next gate + restart poll; parked: roll the
next set + open its gate). After OnPlaneTookOff: climb-out waypoint
(`climb_km` past the far runway end, `climb_alt_m`) → Attack Air over the field
(alert + 3 km) for `patrol_min` → Force Complete → Land. `MAX_SCRAMBLE` 6
(sum of maxima; `clamp`), alert minimum ≥ 1. **Shared cap:**
`request_counts` (alert requests only) → `airtask::link_air_task_with` adds a
proxy plan (`Scramble NATO Gate k` / `Start k`) per request to Air Tasking's per-side
credits (timer + launch while out) or to Hold/Release (one at a time);
`link_activation` (base map, after `stamp_missions`) points each request at
its proxy gate, the proxy start at the launch, and the releases at that proxy
plan's own Return timers (or Release Launches); with no proxies it adds
`airtask::scramble_activation` (a scramble-only pool, `nato_active` /
`dprk_active`). `preview` gives the UI diagram. **Airfields › Scramble,
Activation › Scramble, Map base map, Airfield export, base-map load.**

### `field_convert.rs` — a harvested field turned to the side it is used for
`convert_field(root, nato)`: every object (not flown `Plane`s) whose Country is
on the other side (500s ↔ 600s) moves to the field's country (the Airfield's
own when it is on that side, else 601 / 503), and every object built from the
other side's model is swapped through the hand-made `US_TO_SOVIET` /
`SOVIET_TO_US` tables (GMC ↔ GAZ-63, Willys ↔ GAZ-67B, US bomb racks ↔ FAB-100
stacks, fuel stacks, APUs, jet engines, static F-86A/F-80C/F-84E/F-51D/C-47 ↔
MiG-15bis/Yak-9P/Li-2, radars AN/TPS-1C/CPS ↔ P-20/P-8, AA and field guns,
tanks, trucks, squads); Country 0 objects keep 0 but get the model. Same
entity kind on both sides; a second pass changes nothing. `wrong_side_objects`
counts what would change; `Conversion::note` is the export note. The side is
the one the field is listed under (`airbase_listed_nato` → `slot_listed_dprk`:
side override, salient copy's own side, else the front). Called by the base
map (`airfields_for_export`, before the field spawn and scramble) and Airfield
export; Airbases and Scramble pages show a hint when a field will change.
Why: the game's Yangsu-ri harvest is a DPRK airfield with every object a US
object (Country 601), so DPRK players took friendly-fire penalties.

### `ui/scramble.rs` — Airfields › Scramble and Activation › Scramble
Airfields sub-mode between Airbases and Harvester (`AirfieldView::Scramble`):
left the airbases in the area with a switch each, middle the field diagram
(`field_diagram` from `scramble::preview`: every taxi link (each is written on
one node only), runway, player spawn ring, element spots, later parked sets
faded, climb-out arrow beside the runway, legend row underneath) and the timing, right the aircraft
pool (side's fighters, skill each) and the size ranges (`range_row`,
`keep_within_max`). Activation sub-mode (`AirView::Scramble` /
`ActivationView::Scramble`): scrambles in play, a load table (aircraft in the
file, checks a minute), and the shared Active at once (`air_options`, max =
sorties + `scramble_requests`; Timer's clamp uses the same max).

### `provisions.rs` — landscape and harvested airfields on every base map
`LANDSCAPE_FILES` is the nine Korea scenery groups (no airfields) loaded from
the template folder the Map tab remembers. `load_harvested_airfields` reads
top-level `*.Group` files in the harvest database and skips `catalog.Group`.
`place_matching_coalition` keeps one file per field: the country that belongs
to that field's side of the front (600-series NATO, 500-series DPRK). The
other country's copy is left on disk. `guess_nato` reads an `Airfield`
Country, then a `_601` / `_502` / `_503` file suffix.
A base map places landscape groups from the template folder. It places an
airfield only when that airfield is on the Airfield tab list, inside the
area. Reference groups loaded with a base map do not add a second airfield,
and `without_duplicates` takes out scenery a provision or earlier reference
group already places (same model within 5 m, with its entity), so a
landscape copy carried in a file is not written or hooked twice.
Each placed airfield, whatever its country, is moved to the hold-short on its own
taxi graph (`place_ramp_start`: `fakefield_rnwspawn` model and script, nose
toward the strip). A field with no taxi graph, or without two runway ends,
stays where it is and is listed as missing a ramp start. The Airfield
tab lists those files as separate airbases, each with its own field-spawn list.
**Map, Airfield.**

### `bundled_airfields.rs` — airfields shipped with the utility
`build.rs` embeds the top of `assets/airfields` (a copy of the harvested
`Template\MP Airfields`, without `raw/`). `default_db_dir` keeps the Korea
install's folder when it has airfield groups, otherwise unpacks the shipped
set to `%APPDATA%\IL2MissionUtility\MP Airfields`. `install` writes only
missing files (Harvester › Restore preloaded). Refresh the bundle by copying
the database's top-level files into `assets/airfields` and rebuilding.
**Airfields.**

### `korea_fields.rs` — Korea airfields still to harvest
The 39 AIRFIELDS marks from the game's `landscape_Korea_FullScene.Group`, plus
six K-sites from `docs/historical-reference` that have no position on this map.
`ao_harvest` says which of those fall in the current area and whether the
selected side has a harvest. A file for the other coalition does not count.
**Airfield, Map References.**

### `airstart.rs` — fake-field air starts
A bank of `fakefield` airfields with a `Planes` list, shaped like
`TemplateExamples/Airstart.Group`. Each entry has a coalition (NATO 601 /
DPRK 502) and aircraft options (how many, skill, altitude, fuel, payload, mods, renew).
`Number` `-1` is unlimited, matching the template.
Facing is set on the map: the field icon stays upright and `direction.svg`
points along `YOri` (0 = north). `field_group` writes one field;
`combined_group` writes several. `plane_entry` writes one aircraft at a
chosen `StartType` and `SnapTo`. An air start always passes `StartType` 0,
`SnapTo` 0, and `fakefield.mgm`. `read_mission` pulls those fakefields back
out of a base map (position, facing, aircraft) and, separately, the aircraft
lists on defined airfields (taxi graph or runway-spawn model). Map load
skips an air-start group so it is not treated as a ground unit, places the
fakefields, and adds both lists to the Airfield tab (`adopt_imported_air` replaces the bank and clears every airbase's aircraft, scramble and side first, so nothing from the previous mission stays). On that tab the air
starts are listed with the airbases; selecting one edits it in the center.
A base map writes them into `Airfields` under DPRK or NATO. **Single player start:** `AirStartPlane::single_player` marks one list entry; `player_blocks` writes one extra standalone `Plane` + `MCU_TR_Entity` (`AILevel` 0, entity `Enabled` 1, name `Single player start`), in the air on an air start (`append_field`, only the first field in `combined_group`) and at the field-spawn spot on an airbase (`add_player_on_field`, StartType 1 running / 2 parking, from `airfields_for_export`). `strip_player` removes standalone `AILevel` 0 planes (never airfield list entries); `read_mission` ticks the matching entry and strips the plane from imported field groups. The UI keeps one per mission (`claim_single_player` in `ui/airfield.rs`); `stamp_air_starts` skips an air start's player when an airbase in play has one. **Airfield mode, Map mode, harvest.rs.**

### `bombers.rs` — Exclusive Activation
Detects plans in template groups (`inspect_plan`, `BomberPlanInfo`:
checkzones, timers, suggested trigger/end timer, cleanup and trigger
warnings), detects already-generated packs (`looks_like_exclusive_pack`,
`extract_exclusive_plans` — strips NodeGates links and `[n]`/`*n*`
suffixes), and `link_bomber_plans` / `link_bomber_plans_with` write a
file where only one plan activates at a time (NodeGates mutex; optional
in-place keep-positions). Triggering a plan also starts `{n} WINDOW`
(`MISSION_WINDOW_S`, 3 hours) in NodeGates. The window pulses that plan's
end timer; the end timer deactivates `{n} WINDOW OFF` so a finished plan
cannot fire the window later. Multiple `Zone IN` MCUs in one template count
as a single plan. Map export splits a file that already holds several strike plans, then calls the same linker, positions kept, when more than one plan is on the map. A start zone named like `Zone In 1` and an end timer named like `Mission Complete` are accepted on that path. `SUGGESTED_TRIGGER_NAMES` / `SUGGESTED_END_NAMES`.
**Exclusive mode, Map.**

### `duplicate.rs` — duplication engine & country overrides
Index reallocation and MCU pointer reconnection used by every cloner.
`reallocate_ids` assigns sequential Indexes; `reconnect_pointers`
rewrites `targets`/`objects` plus `LinkTrId`/`MisObjID`/`TarId`/`CmdId`
(IDs not in the map stay so external links survive); `duplicate_template`
is reallocate + reconnect. `generate_groups` builds N copies (first
keeps original Indexes; used by serialize pipeline tests, not ui).
`apply_overrides` rewrites `Country` on Plane/Vehicle/Ship and
Script/Model on Plane — ui.rs uses this after fighter/map generation.
**Fighter, Exclusive, Army, Map, Template; serialize.rs pipeline tests.**

### `flights.rs` — fighter flight configuration
Rebuilds **Group 1** from Template Builder pair logic (Independent
seats, OnSpawned → AttackArea lead / Cover wing, leftover and extra
pair leads each get their own AttackArea, events → that plane’s
Mission Complete → Force Complete / RTB / deactivate for that bird
only, OnKilled → that plane’s Delay Delete → the flight DeathCount,
AI RTB off, Spawn + repeat) then injects the pack randomizer
(`Random i:pct%` → `Out i` → `Spawn i`, 500 ms equal-odds waterfall),
per-flight DeathCount, pack hooks (`Enable Spawner` / `Disable Spawner`
/ `Delete Orders`; the reinforcement timer is omitted), finger-four placement,
GUI altitudes (low-cover 500–1500 m scaled by max, each complete
4-ship 2 down / 2 up +2000 m, leftovers low, 25–50 m wing stacks),
timers, and identity (Script/Model/Country/Callsign/TCode). Zones stay
at the original pack sizes (16 km IN / 35 km OUT); AttackArea is 30 km
air / 600 s. NodeGates and `RTB - 1` are kept from the loaded linked
pack. `FlightConfig` (defaults: 4 flights, max 4, mig15bis + la11
skills 3/2, country 501, 180 s cooldown, 60 s
delete orders, 1000–5500 m altitude; reinforcement is stored but not written), `configure_aircraft`,
`flight_sizes` (cycles max…1, so 4/4 → 4,3,2,1).
**Fighter Pack, Map.**

### `frontlines.rs` — Korea timeline & base map
Assembles the Map-mode pack. Timeline data lives in
`frontlines/timeline.rs` and is re-exported (`TIMELINE`, `TimelineMark`,
`preview_front_xz`, `front_xz`, `timeline_index`, `mark_for_battle`).
This file owns `Season` / `YEARS` / `BATTLES` / `Battle`, suggested
aircraft per period, `snapshot_front_xz` / `timeline_preview` /
`preview_dots`, and `generate_front` — clips the dated front to the
user AABB, paints influence / salients / attack arrows / battle marks,
and stamps fighter/ship/ground packs plus user reference groups
(`FrontOptions`, `FrontPack`, `MapFighterPack` / `MapShipPack` /
`MapGroundPack` / `MapRefGroup`). Landscape stays in `Reference groups`.
Airfields the Airfield tab kept, and placed air starts, go in `Airfields`,
under `DPRK` or `NATO`. The map does not add a harvested airfield on its own.
An airfield whose position is outside the area (plus 10 km) is left out,
including its unpositioned logic. A saved base map does not import a second
copy of a group that is already provisioned, and it does not import airfields
back in as reference groups.
`inspect_base_map` / `ImportedBaseMap`
split a previously generated Korea base map back into AO, front,
attack arrows, fighter packs, and unit packs. Constants: `ARROW_TAIL_WIDTH`,
`PLACE_MARGIN` (10 km), `AOI_GAP` (5 km). **Map mode.**

### `frontlines/timeline.rs` — dated front polylines
Submodule of `frontlines`. `TIMELINE` is a dated sequence of WGS84
front polylines (weekly/tighter in 1950, monthly through mid-1951,
then seasonal once the MLR freezes). `TimelineMark` carries date,
season, title/note, front, and optional UN east-coast pocket ring.
`preview_front_xz` / `preview_pocket_xz` interpolate for the slider;
`front_xz` / `pocket_xz` project a mark; `editor_map` is the IL-2
landscape season name. **Map mode (via frontlines.rs).**

### `geo.rs` — map geography
Full Korea square (`MAP_MIN` / `MAP_MAX` = 0…499_200), two-point
Seoul–Sinuiju projection (`latlon_to_xz`, `on_map`), the 38th-parallel
line (`parallel_38_xz`), Yalu polyline (`yalu_river_xz` / `yalu_x_at_z`
— used to keep the front on the Korean bank), `MAJOR_WATERWAYS`, and
`cities_on_map` / `MAJOR_CITIES` (`RefCity`: name, exact game X/Z, DPRK
flag, label side — hardcoded so labels sit on the JPEG, not the
projection). **Map mode.** Distinct from `placement::MAP_MIN` (parking).

### `help.rs` — help window
Egui code outside `ui.rs`, like `shell.rs` and `theme.rs`. Embeds `USER_MANUAL.md`, splits it
by `##` heading (`section_for`), and opens a decorated native viewport
(`show_window`) with a topic combo. `HelpTopic` covers every mode plus
Language / Import / Troubleshooting. Does not touch the AST.
**All modes.**

### `ao_inside.rs` — logic kept inside the AO (2026-12-18)
The game frames its map from what the mission places, and saved missions had
logic far outside the AO (Army Generator `Recon Randomizer` at 40000, 40000;
Automatic Fighters `NodeGates` up to 200 km north; objective counters on a
strike's home), so the map did not open centred on the AO.
`pull_logic_inside` runs at the end of `build_base_map` (unless the AO is the
whole map) and moves only MCUs whose position does nothing in game
(`POSITION_FREE`: timers, counters, activate / deactivate / delete, mission
begin / end, objectives, subtitles, proximity, force complete, formation,
behaviour, date/time, modifier) to `LOGIC_MARGIN_M` (1 km) inside the AO
(`inset` never takes more than a quarter of the AO). A group's outside logic
moves as one block per side it is off, so its editor layout is kept.
**Never moved (Erik):** units, aircraft, entities, waypoints, check zones,
attack areas, spawners, effects, icons, Warden marks (Bullseye rings are drawn
in full).

### `warden.rs` — Warden Bullseye / Home Plate icons
Four drawn marks that Warden reads: a Bullseye and a Home Plate per side, each
made of linked `MCU_Icon`s (`IconId` 0) with `Coalitions` of its own side only
(`Mark::coalitions`: DPRK `[1]`, NATO `[2]`), text through the sidecars.
Bullseye = range rings (`ring`, `RING_SIDES` corners, `BULLSEYE_LINE` 19 =
Position type 6; `Mark::rings`: `NATO_RINGS` 10–40 nm, `DPRK_RINGS` 15–75 km)
with the range on each ring's north corner, plus a centre cross
(`CROSS_HALF_M`) whose middle point carries "Bullseye". Home Plate = closed
five-corner outline (`home_plate`, point south, `HOME_PLATE_WIDTH_M`,
`HOME_PLATE_LINE` 22 = Position type 9), name on its first corner, corners
averaging to the runway point. Only labelled icons carry an LC id (the game
draws text at the icon). Exported colours: Bullseye `BULLSEYE_RGB` (100, 90,
80) for both sides, Home Plate the side colour; the map page keeps side
colours. Layers › Show Bullseye (`bullseye_shown`, view only) hides and
un-grabs both Bullseyes on the map. `Writer::chain` writes one polyline.
`auto_layout(ao, fields)` puts both Bullseyes at the AO centre and each Home
Plate at the midpoint of the side's longest runway (`RunwayField`), or on the
side's AO edge (DPRK north = `x_max`, NATO south = `x_min`) when it has none.
`longest_runway` reads a harvested field's `MCU_TR_TaxiGraph` (nodes under
`Shape`; thresholds are `Runway = 0` + `RunwayEnd = 0`, paired through linked
runway nodes). `WardenPins` holds the user's drags for the AO they were made on;
a pin on another AO is ignored, so a new AO lays everything out again.
`apply_warden` writes the top-level `Warden` group (one subgroup per icon,
e.g. `DPRK Bullseye`); `recall_warden` reads it back (`mark_centre`: average
of the ring or outline corners; an older one-icon subgroup gives that icon). `Warden` is in
`frontlines::MAP_LAYER_NAMES`. In `ui/map.rs`: `refresh_warden` (cached by AO,
airbase side stamp and airbase list, run from `map_page`), `warden_spots`,
`hit_warden` (stacked Bullseyes: left half DPRK, right half NATO; grabbed at the
press origin), `draw_warden` (+ `draw_warden_rings`: the rings to scale),
`warden_section` (Period tab), `stamp_warden`
(from `build_base_map`, after recce text). Pins are part of `MapForces` /
`MapParts` (`warden`), so drags undo. **Map.**

### `locale.rs` — translation sidecars
MCU_Icon / MCU_TR_Subtitle store numeric LC indexes; the strings live
in UTF-16 LE (BOM) files next to the `.Group`. The editor will not
invent them on resave. `LANG_EXTS` = eng/chs/fra/ger/rus/spa.
`LocaleTable` parse/serialize/merge/overlay; `has_sidecars`,
`merge_template_sidecars`, `write_sidecars`; `decode_locale_bytes` /
`encode_locale_utf16le`. **All generate/export paths that carry
labels.**

### `mapclip.rs` — 2D geometry utilities
The map editor's math in mission X/Z (`geo` `Coord { x: XPos, y: ZPos }`).
`WorldAabb` (area of operations, `full_map` / `from_corners`),
polyline/linestring/ring clipping to the box, influence polygons
(stretched, minus salients, fill quads), `apply_salients` / salient
patches, `snap_to_front`, `point_north_of_front`,
`stroke_self_intersects` / `ring_self_intersects`, and the extension
rules (`can_extend_salient`, `can_extend_west_east`).
`FRONT_PLACE_BAND` (10 km) places units near the front.
`clamp_point_south_of_yalu` keeps strokes on the Korean bank.
**Map mode.**

### `mapfighters.rs` — fighter placement on the map
`place_in_coalition` parks fighter groups in the side's influence
polygon (spread across the whole zone, including narrow parts; waves
split the spots evenly; optional AO fill at Zone In spacing; 8-pack cap).
`full_pack_spots` keeps complete copies of a loaded N-group pack.
`MapFighterLayout` / `FighterSpot` (wave/pack/slot, AttackArea offset and radius), `rtb_ao_point`
(friendly-rear AO corner closer to the group), `country_for_coalition`
(eastern keeps a 500-series setpoint or 501; NATO is always 601),
`MAX_PACKS` = 8. **Map mode.**

### `chokepoint.rs` — choke points at road bridges
Places a ground group as a traffic jam in front of a road bridge (Erik's
`RecceCP` pattern). `ChokeSite` is one approach to one `mapnet::road_bridges()`
span (`center`, `anchor`, `heading`, `zone`); `all_sites` (cached; approaches
with ≥ 620 m of the same polyline and no other bridge on it), `pick_sites`
(inside the AO, own side via `mapground::own_side_test`, ~10 km behind the
front first, 2.5 km apart), `nearest_site` (drag / export snapping).
`lay_out` moves the copy to the site, queues road vehicles toward the bridge
(head 170 m short, 12–24 m apart, second lane when the road runs out), puts
fixed guns / infantry / unlinked Blocks beside it, and adds 8 craters in a
`Choke Point` subgroup (`CHOKE_GROUP`). `is_choke_point`, `strip_choke`,
`road_unit_count`. `stop_before_chokes` moves a road convoy's waypoints 60 m
short of a choke zone its `mapnet::road_path` route enters. **Map mode
(Forces cards), base map load.**

### `mapground.rs` — ground unit placement
`place_ground` / `place_ground_jobs` park armor/supply/artillery on
dry open terrain, infantry on any dry land (not water), trains/columns on roads or rails (`mapnet`), and anti-air in a clearing around `GroundJob.anchor` when that point is set. Truck columns prefer a stretch at least 10 km inside the AO when one fits.
`GroundKind`, `GroundJob` (optional `RouteLayout` + weapon range),
`GroundSpot` (pos, heading, network pose, hashed objective, in-AO,
soft `issue`), `MapGroundLayout`, `START_DELAY_S` / `GROUP_DELAY_S`,
`ARTY_OBJECTIVE_RADIUS` (unknown-artillery fallback),
`numbered_ground_issues` (UI warnings), `attack_across_front` (AttackArea
past the FLOT when no objective is marked), `layout_path_waypoints`
(off-road Goto WP hops toward the objective or front, staying on dry land
when possible). Infantry parks in the front band
and faces the closest objective, or the front when none are marked.
Other front-band groups also face the front when no objective is set. **Map mode, Army Generator.**

### `mapload.rs` — Korea reference-point catalog
Loads airfield and building points from `References/` (and optional
`templates/`): `MCU_Waypoint` entries in
`landscape_Korea_FullScene.Group` MARKS groups, plus standalone `*AFB*`
`.Group` files. `MapCatalog` / `MapPoint` / `PointKind`,
`load_catalog` / `load_catalog_from_dirs` / `template_dirs`. Compiled
and unit-tested; **not yet called from `ui.rs`** — Map labels currently
use `geo::cities_on_map`, and user reference groups go through
`frontlines::MapRefGroup`. **Map (future / tests).**

### `mapnet.rs` — road & railroad network
Korea road/rail polylines parsed from the editor road INIs
(`assets/gamedata/highways.ini`, `assets/gamedata/railroads.ini`; nom,
in `mapnet/ini.rs`) into world X/Z (50 m per image unit, `svg_to_world`).
Bridge tags stay on the centerline. `roads.svg` / `railroads.svg` are
not loaded. Owns the whole network-placement pipeline:
`Network`/`PolyLine` (arc-length indexed lines, `nearest` point
snapping), `RouteLayout` (extracted from authored groups by
`inspect_route` — trains → rail; roads require a detected perfect
column), `NetworkSpot` (live pose: line, lead distance,
forward/reverse, unit + waypoint world positions), seeded `place_route`
parking (2.5 km `NETWORK_SPACING`, AO bias, `prefer` hook), interactive
snapping (`snap_lead_to_pointer`, `snap_waypoint_to_pointer` — a WP may
sit on another branch or behind the column — `align_heading_to_path`),
two-WP Zone IN straddle logic (`column_waypoint_dists`,
`sample_network`; a dead end stops one hop at the spur and runs the
other to the Zone OUT rim along a connected road), `park_route_copy` (writes column positions into
the group, preserving decimal precision), `inspect_path_waypoints` /
`park_path_waypoints` for off-road Goto WP hops, and
`inspect_visual_heading` / `inspect_waypoint_xz` / `inspect_parked_network`
to restore an already-exported column (including a curved road).
`PolyLine::bridges` holds the `B`/`T` bridge spans from the ini
(`ini::parse_polylines_with_bridges`); `road_bridges()` lists them and
`road_path` is a Dijkstra shortest road path over the junction graph
(used by `chokepoint`).
Unit-tested against `TemplateExamples/` fixtures. **Map mode, Army Generator.**

### `marks.rs` — random flight names (2026-12-14)
Runs on the finished base map in `ui/map.rs` `build_base_map`, after the
Warden stamp, just before serialising. `repair_repeated_slots` (always):
any flight with a repeated NumberInFormation is numbered 0, 1, 2 … in file
order, generated names following (lead's colour, its flight digit).
`shuffle_flight_marks(root, seed)` (when `random_marks`, Settings › Map,
saved as `random_marks=` in settings.ini, default on): a flight is a lead
Plane plus the Planes whose entity targets the lead's entity
(`collect_flights`); only flights whose every plane has a generated name
(`<Red|Blue|Yellow|Green|White|Black> <n>`) and CoopStart 0 are touched.
Each draws a colour and flight digit 1–9 (SplitMix64 `Mix`), the biggest
flights first, from those that the fewest aircraft already have: nothing
repeats until all 54 are in use, then they are shared evenly (before
2026-12-17 the flights after the 54th, which were the strikes, kept Red 11).
`is_generated_name` keeps these names out of `sortie_fingerprint` in
`ui/map.rs`, so the copies of one sortie load as one row; number = digit × 10 + slot + 1; Name, TCode and TCodeColor are
rewritten (`aircraft::encode_tcode`, `encode_tcode_color`). Callsign is
left alone. Seed: `marks_seed` or the clock (`placement_seed`); the UI test
harness pins `marks_seed = Some(1)` so two builds match. Only the written
file changes: the app's own sortie roots keep their names (map aim labels
read those). Tests in `marks.rs` (5) and UI `settings_keep_random_flight_names`.

### `mapshipping.rs` — ship placement
`place_ships` parks ship groups on coalition water inside the AO
(leftovers go to the nearest friendly water outside the box).
`MapShipLayout` / `ShipSpot` (pos, heading, in-AO);
`randomize_headings` / `aim_at_hashed_objectives`; `MAX_SHIPS` = 64,
`SHIP_SPACING` = 8 km, `START_DELAY_S` / `GROUP_DELAY_S`.
**Map mode.**

### `recce.rs` — armed reconnaissance markers
Adds a `Recce` subgroup to each army copy: owner-coalition box (enabled by
`Recce Arm`), a spotting check zone for the other coalition (1 km, plane
coalition = recon side) that shows the recon box + subtitle, an OnKilled
counter at `DESTROYED_PCT` (60 %) that clears both boxes (60 s), draws the X
for both sides and deactivates the units and their Activate/Spawner MCUs
(120 s). The arm is pulsed by the copy's starters (`find_starters`: a live
Mission Begin in the copy, else MCUs outside it that pulse into it, i.e. the
randomizer win), else its own Mission Begin. `strip_recce` removes `Recce` and
the legacy `Recc` groups plus orphan counters/timers and OnEvents into them.
`apply_recce` (per `recon::army_copy_paths`), `has_recce`, `short_label` (each copy's map/subtitle tag: Traffic Jam for a choke point, else the most common unit category by `model_spec::class_for`; the X's corners are fixed at 45° so it is upright); icon/subtitle text
uses placeholder ids (`RecceText`, `LC_PLACEHOLDER`) that `assign_text` swaps
for real ids after the objectives in `build_base_map`. **Map mode (Forces
cards), base map load.**

### `model_spec.rs` — aircraft / unit model data
Per-script UI overlay (the AST stays schema-agnostic): `ModelClass` /
`ModelSpec`, `spec_for`, `class_for` / `classes_in`, `ceiling_m`,
`format_cruise`, `suggested_waypoint_speed_kmh` (90 % of the slowest
moving unit, rounded to 10 km/h), `script_id`, and preview lookup
(`png_for_script`, `PLACEHOLDER_PNG` from `build.rs`). Infantry squads
all use `assets/models/infantry.png`.
**Template, Fighter Pack, Map.**

### `payloads.rs` — payloads & modifications
Armament/mod catalog parsed once from `assets/Payloads.txt`.
`catalog()` / `PayloadCatalog::for_script`, `payload_preview` /
`mods_preview`, munition lookup, mod slots (exclusive radio vs toggle)
and mask parse/encode (`parse_mod_mask`, `encode_mod_mask`,
`select_exclusive`, `set_toggle`, `option_selected`). Updating the
text file and rebuilding picks up new aircraft. **Template mode.**

### `placement.rs` — parking grid & shared placement helpers
Two jobs in one file:

1. **Parking grid** for generated copies: `MAP_MIN`/`MAP_MAX` =
   40_000…470_000, `GRID_STEP` = 10 km, `grid_xz` / `move_to_grid` /
   `template_square_origins`, `move_anchor_to`, `apply_group_heading`
   (yaw visuals about the model centroid; logic MCUs stay put).
2. **Map placement helpers** consumed by ship/ground/route code:
   `PlaceOpts` (front band, favored objectives, seed, occupied points),
   `heading_toward` / `heading_toward_nearest` (0 = north / +X, 90 =
   east / +Z), `mix_index` / `hashed_pick`, `subsample_favoring` /
   `subsample_spaced`, `UNIT_PLACE_SPACING` = 4.5 km.

**Fighter, Exclusive, Army, Map.**

### `pack.rs` — fighter pack generation
Clones **Group 1** + `RTB - 1` from a configured fighter-pack template
N times via `duplicate_template` (fresh indices from
`root.max_index() + 1`) and rebuilds `NodeGates` so copies stay linked
as in the shipped 3/5-packs: a 6-timer cell per group
(`nIN/OUT - ENABLE/DISABLE` + two fanouts named `n`); each group's
Zone IN/OUT retargeted at its own cell's OUT timers; each cell's IN
timers point at the group's `Enable Spawner` / `ENABLE / PULSE IN` and
`Delete Orders` / `Disable Spawner`; fanouts pulse the *other* cells'
IN timers (mutual exclusion — fanout self-skip is unit-tested).
Parking is the map grid (`placement::move_to_grid`) or explicit
positions, translating the group tree, its RTB waypoint and its gate
cell by one shared delta. `generate_pack` (grid; root name
`{nation} Fighters Npack - Linked` from the planes' country),
`generate_pack_at`
(explicit positions), `builtin_template` (bundled 3pack V6),
`park_rtbs`, `zone_in_radius` (used by Map UI), `group_attack_orbit` (AttackArea offset from Zone IN plus radius). `inspect_pack` /
`PackInfo` and `group_anchor_xz` are for tests / internal parking
(`inspect_pack` is `#[allow(dead_code)]` from ui.rs's point of view).
**Fighter Pack, Map.**

### `parser.rs` — text → `Il2Entity` parser
Nom-based, schema-agnostic parser for IL-2 `.Group` nested-bracket
files. No regex, no required schema: unknown block types/keys are kept
verbatim and numeric values stay text, so parse + serialize round-trips
are lossless for any editor file. Handles identifier **or integer**
property keys (`Damaged` tables), quoted strings, integer arrays
(`Targets`/`Objects` are also lifted into typed `Il2Entity` fields),
bare text values (clock times, dotted dates), quoted string list items
(`Trailers`), and unquoted `x, y;` coordinate pairs (influence-area
`Boundary` — stored with empty property keys). `parse_group_file`
requires exactly one root and no trailing garbage; `parse_il2_document`
accepts one or many roots and wraps several in a synthetic "Airfield"
`Group` (the airfield flow). Strips a UTF-8 BOM. Unit-tested with
synthetic blocks and real `TemplateExamples/` fixtures.
**All load paths.**

### `recon.rs` — Army Generator
Random ground-unit packs. `generate_recon(_ex)` clones each template
into numbered copies (`{name} [n]`), parks each type on its own 10 km
grid square (`placement::template_square_origins`, parking `MAP_MIN`
grid; `keep_positions` keeps template coords), silences the clone
`Mission Begin`s (IL-2 fires them even with `Enabled = 0`), and builds
the `Recon Randomizer` group: `Recon: Mission Begin` → optional
`Randomizer:DELAY n` (`start_delay_s` hold, then `group_delay_s`,
default 500 ms, per type) → `Randomizer:INPUT [n]` → per-type mutex
waterfall (`Random i:pct%` at 500 ms steps, equal odds as `flights.rs`;
activate % applied **per type** via `allocate_mix` / `wanted_winners` —
50% of 5+5 gives 3+3, not 6 of 10). Copies are found by `army_copy_paths` (child-index paths; `entity_at(_mut)`);
`Recce` / `Recc` / `Choke Point` overlay subgroups (`is_overlay_group_name`)
are never copies and never a wrapper `pack_root` steps into.
`ground_unchanged` is public for the choke-point re-layout check.
A winning `Out i` fires the copy's
original Mission Begin chain (`ENABLE / PULSE IN` → Zone IN) + `Keep i`;
`Close_Remaining_Output(s)` cuts the chain; the delayed `Delete unused i`
→ `Dump unused i` (MCU_Delete over the copy's Vehicle/Ship/Plane/Block/
entities) removes the losers. `spawn_all` skips the randomizer
(`Army N`, Mission Begins left live). Allocation (`allocate_copies`
largest-remainder), inspection (`inspect_unit` / `UnitPlanInfo` —
checkzones + `Zone IN` triggers, vehicle/block counts,
`restore_start_choices` recommending timers that target Closer zones
and `ENABLE / PULSE IN`; weapon-range + `mapnet` route hints;
`inspect_placed_pack` / `looks_like_placed_pack` /
`placed_copy_count` / `copy_type_name` — strips generator `[n]` and
editor `*n*` suffixes; `inspect_army_copies` via
`weapon_range::classify_army_unit`), parking placed copies onto map
spots (`park_recon_copies(_headed/_spots)` — road/rail via
`mapnet::park_route_copy`; off-road Goto WP hops via
`mapnet::park_path_waypoints`; `park_army_group(_spots)`, `park_army_mixed`
ships + ground), AttackArea snapping (`snap_copy_attack_areas` /
`snap_army_attack_areas` / `snap_placed_attack_areas` /
`snap_army_placed_attack_areas` via
`weapon_range::snap_ground_attack_areas`; no-objective groups fire
across the front along heading),
and rework on exported packs (`combine_placed_packs`, `strip_randomizer`,
`restore_always_on` — rewires each copy's Mission Begin to a chosen
start MCU and renames `Ground Units N`; `apply_randomizer` /
`apply_randomizer_typed` rebuild the selector in place without moving
copies; `group_start_delays`). Randomizer MCU icons sit near the first
copy on a 40 m stagger. `SUGGESTED_ZONE_NAMES` = `Zone IN`.
**Army Generator, Map.**

### `serialize.rs` — AST → .Group text
The only writer in the crate: emits an `Il2Entity` tree in the editor's
nested-bracket format — CRLF line endings, 2-space indent, `Key = Value;`
properties, blank line between sibling child blocks. `Index`/`Targets`/
`Objects` are emitted from the typed AST fields (compact array re-render
via `format_int_array`), so index reallocation and link reconnection
done through the AST reach the file; empty-key list items (Trailers
paths, influence-area boundary pairs) emit as bare `value;`; every
other property emits verbatim (original quoting and decimal precision).
That asymmetry is what makes parse → mutate → serialize lossless.
`serialize_group` backs every Generate/Export path in ui.rs
(`save_with_sidecars`, or a direct write for base maps / fighter packs).
Round-trip tested with synthetic blocks and real `TemplateExamples/`
fixtures, including the full parse → duplicate → override → serialize
pipeline. **All generation paths.**

### `template.rs` — Template Builder core
Seat model + generator for one proximity-triggered unit group.
`generate_template(&TemplateOptions)` emits `Logic` (`Translator Mission
Begin` → `ENABLE / PULSE IN` → `Zone IN` / `Zone Out` `MCU_CheckZone`
with per-mix defaults — air 16/35 km, ground 10/19 km, train 19/30 km —
plus `PULSE OUT`, Activate or Spawn bring-up: `Trigger Spawner` +
`SpawnCount`, optional `DeathCount` → `COOLDOWN` repeat via
`Modifier Set Value` + `Reset Counter`), and the `MISSION END` →
`MISSION END ORDERS` (→ `Force Complete - High`, optional `RTB DELAY` →
`RTB East/West n` per coalition/group) + `DELAYED END ORDERS` (60 s
with RTB, 2 s without) → `Deactivate Units`. Spawn mode then runs
`DELETE DELAY` → `Trigger Delete`, object-linked to each unit's
`MCU_TR_Entity` (the unit block index is ignored). Activate mode does
not write those two MCUs. `DeathCount` listens for `OnKilled` (13) on
every unit; Korea does not raise `OnPlaneDestroyed` (4). `Units` = cloned object + `MCU_TR_Entity`
pairs (wingmen target-linked to their lead; `AiRTBDecision` /
`StartType` written only when the prototype has the key — writing them
on a Vehicle breaks mission-editor parsing); `Orders` = command MCUs
(one MCU shared across `shared_with` seats; ground AttackArea sits at
the group origin); `Waypoints` = `WP n` hops along +X at 4 km (300 m
area for planes, 100 m ground, unclamped speed, 0 m altitude for
ground, per-hop altitude/priority override, optional north/east offset and a `loop_to` back to an earlier WP). `apply_mission_package` fills a CAP diamond or a strike (formation by aircraft role, 8 km IP, see *The two strike methods*; before 2026-12-16: 3 km AttackArea for 2 min, Time on Target in parallel for the same 2 min, home waypoint, Mission Complete). A B-29 lead (`is_heavy_bomber`: `b29` / `simpleb29`) gets the heavy raid (`heavy_strike_orders`, 2026-12-04): Combat box `AIR_COMBAT_BOX` = 26 at 8000 m for the whole flight, IP ≥ 10 km (`HEAVY_STRIKE_IP_M`, also enforced in `place_strike_at`, `sync_strike_flights` and the Map's `keep_ip_clear_m` via `strike_ip_min_m`), WP 1 IP (Area 1000) → WP 3 bomb run over the target (Area 10000; numbered after home so WP 1 / WP 2 keep their meaning) → AttackArea 1 km / 600 s / medium → Time on Target 3 s started by `Bombs Away Once` (Counter 1) from the `Bombs Away` Complex Trigger (5 km, DropedBombs, `Country` + `ObjectScript` of the flight, armed by the bomb-run WP), any bomber's OnPlaneBingoBombs, or `FAILSAFE TARGET` (attack time + 60 s) → WP 2 home as before. `TemplateSeat::abort_losses` (default half the flight on a B-29 strike, builder row "Abort" on strike leads) adds `wire_abort`: per-aircraft OnKilled/OnDamaged → `Abort Loss n` (1×) → `Abort Tick n` (50 ms stagger) → `Abort Losses` (N) → `ABORT` → `Emergency Ordnance Drop` (FC, EmergencyOrdnanceDrop 1) + `Scrub Route` + `Abort RTB` (3 s) → Goto WP 2; Time on Target starting turns it off. `generate_template` runs `sync_strike_flights` first (wingmen take the lead's height, start type and ALL DESTROYED hook). Load reads `wp_area_m`, `bombs_start`, `abort_losses` back and consumes those MCUs (`is_heavy_strike_logic`). Formation id 11 (old Combat box index) loads and writes as 26. The order tree shows the start as `OrderTreeNode::Trigger` (`insert_trigger_nodes`), the builder's TOT panel picks it (`TotStart`, readiness `tot_trigger_ready`), and abort is a chip in the strike lead's event column (on from + Event ▾ › Abort on losses). 2026-12-05: any `is_attack_route_lead` (Goto → AttackArea → TOT → Goto home + Mission Complete, any TOT start) also gets `bingo_exit` (tree `OrderTreeNode::Exit`, `wire_bingo_exit`) and abort options `abort_on_damage` / `abort_enemy_m` (`wire_flight_extras`, `wire_abort`); Goto `wp_area_m` and Force Complete `emergency_drop` have builder controls; formation 19 = Pairs (`AIR_PAIRS`). Activate / Deactivate link MCUs through Targets, entities and Complex Triggers through Objects. Leave early can count gun ammo (`bingo_guns`), and strike leads can engage enemy aircraft (`engage_enemy_m`, `engage_s`, `engage_area_m`; `wire_engage`, tree chip in the event column, + Event ▾ › Engage enemy aircraft); `is_engage_area` marks its Attack Air AttackArea so strike-aiming helpers (template and Map) skip it. Engage options `engage_dump` (drop ordnance on the break) and `engage_route_only` (watch only until the attack starts; `Engage Air Route` sized by `route_reach`, stretched by `place_strike_at`). Every special chip opens its own panel in the builder (`TplSelect::Special`, `TplSpecial`, `draw_template_special_fields`) with its settings: `bombs_radius_m`, `bombs_failsafe_s`, `bingo_count` on the Time on Target; `abort_drop`, `abort_rtb_s`, `engage_priority` on the lead (defaults are the former fixed values). A new aircraft with no prototype height starts at 1500 m airstart; strike forces that height. `zone_out_enabled` false keeps Zone Out from running MISSION END. An `All destroyed` event ticks one `ALL DESTROYED` counter (Dropcount 0) that pulses MISSION END once every such attacker is gone. CAP and Strike add `OnKilled` → All destroyed on each aircraft, and they do not abort on bingo fuel. Abort events that Then a Goto pulse `Go Home Once` (Counter 1, Dropcount 0), which pulses that Goto timer once per flight. An event-owned Goto also pulses Force Complete, unless arrival at that waypoint starts Mission Complete — then the Goto timer pulses only the waypoint, and Force Complete runs from MISSION END after the flight is home. A report or Time on Target may still chain into that same Goto. Goto WP
delays pulse only the WP MCU; on arrival the WP pulses Attack /
AttackArea and Time on Target in parallel (list order doesn't matter,
including a report stacked between them), and TOT expiry continues the
chain even when abort events also Then that next order. Seat model + bookkeeping:
`TemplateSeat` / `CatalogUnit` / `FlightRole` / `PlaneStart`,
`append_seat` / `replace_seat_unit` / `copy_seat_attributes` /
`move_seat`, `apply_plane_start` / `AIR_START_ALTITUDE_M` (airstart
defaults to 1500 m for every aircraft; an existing height is kept;
ground starts clear altitude), `normalize_order_chain` + index remapping,
`insert_goto_waypoint_after`, `set_report_following`,
`order_tree_columns` / `order_tree_layout` / `event_triggers_order`
(GUI: OnSpawned is its own column; an event that Then's an order
breaks the previous-hop line so cleanup waits for the event), formations
(`AIR_FORMATIONS` / `GROUND_FORMATIONS`), placement (`PlaceLayout`,
`place_offset`, `finger_four_offset`, `PLACEMENT_SPACING` = 150 m),
checkzones (`ZoneCoalition`, `ZoneMix`, `zone_defaults`,
`visual_range_m`, `near_visual_range`, `zone_mix_for_seats`), train
carriages (`catalog_carriage_scripts`, `carriage_label`), attack-area
suggestions via `weapon_range` (`OrderSpec::for_unit`,
`apply_suggested_attack_area`, `refresh_attack_areas_for_seat`,
`attack_area_range_limit`), waypoint altitude/area helpers, and catalog
loading (`bundled_catalog` from `assets/Models.Group`,
`builtin_plane_catalog`, `load_catalog` — subgroups `Planes` /
`All Planes` / `Aircraft`, `Vehicles`, `Trains`, `Ships`, `Fixed`,
`User Added`, loose-block fallback — `load_catalog_as_user_added`,
`merge_catalog`). `load_template` / `TemplateLoad` fills the builder
from a `.Group`: native files (`ENABLE / PULSE IN` + `Zone IN` +
`MISSION END` + `Units`) round-trip seats and orders; anything else is
rebuilt from world objects and `MCU_CMD_*` / waypoints, with warnings
for dropped icons, extra checkzones, NodeGates, and unmapped events.
Generated at a fixed origin (40 000, 40 000) on a
150 m MCU grid; moving it onto the map is the caller's job. Names other
modes look for: `Zone IN`, `ENABLE / PULSE IN`, `MISSION END`,
`Trigger Delete`, `Force Complete - High`. Never writes `NodeGates`.
**Several strike flights in one template** (2026-12-06): `wire_strike_package`
collects each flight's home report (`FlightHome`); with two or more, each
flight's `WP 2 Prox k` and `FAILSAFE WP2 k` pulse a one-shot
`Flight Done k` (Counter 1) instead of MISSION END, every aircraft's
OnKilled ticks `Flight Lost k` (flight size) → `Flight Done k`, and the
`FLIGHTS HOME` counter (number of flights) pulses MISSION END. ALL DESTROYED
loses its MISSION END link when every hooked aircraft is in a gated flight
(`StrikeWiring::gated`), so the last kill does not end the plan twice.
Before this the first flight home ran MISSION END (Force Complete,
Deactivate Units) for every flight. Bombs Away flights that share country
and bomber scripts also list their own aircraft as `ObjectName` filters
(`flight_object_names`, skipped if a name repeats), so the first box's
bombs do not start the next box's Time on Target. `place_strike_at`
moves later flights' hops with WP 1 / WP 2 (`box_routes`,
`place_box_routes`: each flight's home is its waypoint nearest its own
`WP 2 Prox k`, a hop nearer the target than the IP stays on the target,
the rest keep their offset from WP 1, rotated with the formation; a hop on
the flight's own AttackArea stays put) and puts each `WP 2 Prox k` and its
mark on that flight's home. Each flight's Mission Complete timer also goes to
its `Flight Done k`. One flight: output unchanged. All three are in
`is_heavy_strike_logic` for load. `place_flight_attack_areas` (Map aim points
of flights 2+) moves, with each AttackArea, that flight's waypoint and
proximity on the old attack point, the Complex Trigger its waypoint arms,
and the proximity's mark. The heavy strike breaks off after Time on Target:
Force Complete (high) → `HEAVY_BREAK_S` timer → Formation → Goto WP 2
(Area `HEAVY_HOME_AREA_M` 10 km — 5 km, the developers' IL-10 raid home hop,
still left a box circling; a heavy
flight's `WP 2 Prox` Distance is hypot(Area + 100, flight height), since its
mark is on the ground).
`PlaceLayout::CombatBox` places `BLACK_THURSDAY_BOX` (2026-12-07): the 16
slots of the developers' Black Thursday lead box by NumberInFormation
(forward, right, up), scaled by spacing / `PLACEMENT_SPACING`; groups sit in
`BLACK_THURSDAY_BOXES` (`combat_box_group`: lead, left, right, slot box —
the big diamond of boxes — and every 4 another diamond 7.5 km back).
Generate faces each strike flight at its IP from its lead's own start
(home + rotated group offset, iterated), so parallel routes stay parallel. Generate adds
`place_height_offset` (the ±100 / −200 m diamond steps) to airborne seats;
`infer_layout` takes it back off on load. `default_per_group` 16,
`max_per_group` 16 (8 for other layouts, the Builder's limit and the
loader's search). `air_formation_density` is Safe (1) for heavy bombers, as
Black Thursday writes. `build_box_raid` uses Combat Box and takes the group
step out with `place_offset`.
`OrderSpec::wp_speed_kmh` (2026-12-07): a Goto hop's own MCU_Waypoint Speed
(`hop_waypoint_speed`, else `waypoint_speed`); the chip shows it, the Builder
has a Speed row beside Area / Altitude, `read_waypoints_into_opts` takes the
most common Speed as the template speed and the others as hop speeds, and
`wire_strike_package` times FAILSAFE IP / WP2 from the IP / home hop's own
Speed. In a gated package each `Flight Done k` also pulses
`Flight Force Complete k` (that lead, high) and `Flight Cleanup k` (2 s) →
`Deactivate Flight k` (that flight's entities), so a box leaves as soon as it
is done. `infer_layout` (load) tries the whole group in file order first (unchanged), then
`infer_flight_layout`: every flight (`flights_of`: lead + followers by
NumberInFormation) fitted around its lead in the lead's YOri frame with
`layout_seat`, per group = largest flight; heights lose `place_height_offset`
by seat in flight. No fit warns "Non-standard placement". `TemplateSeat::custom_place` (2026-12-07): a
hand-placed start (north, east of origin, Layout frame); `seat_place_offset`
uses it instead of `place_offset` in generate and the formation view, and no
layout height step applies. Builder: left-drag a unit (`tpl_drag` holds the
view's centre and scale), Place › Moved › Reset to layout, dashed ring.
Load: a layout matches only if every unit is within `LAYOUT_MATCH_M` (5 m);
otherwise `keep_loaded_places` keeps every position (from Zone IN, or the
first unit; turned strike wingmen from their lead in the lead's YOri frame,
leads follow the Layout from home). Library packages set `waypoint_speed` from
`suggested_waypoint_speed_kmh` (`library_speed`); they wrote 100 before.
**Template mode. Consumed by Exclusive (bombers.rs `inspect_plan`
validates the cleanup graph).**

**Flight numbers (2026-12-14).** `renumber_flights` sets each lead (or any seat
that others follow) to 0 and its followers to 1, 2, 3 … in seat order.
`generate_template` runs it first (name, TCode and NumberInFormation come
from `number_in_formation` in `apply_plane_marks`, while `seat_place_offset`
places by seat index, so the two now agree). The builder calls it after
Follows, Duplicate and Remove. `load_template` calls it only when
`flights_repeat_a_slot` (a file written with a repeated slot did not fit its
own Combat Box and loaded as Non-standard placement). Fixture
`TemplateExamples/BomberMissions/B29_RepeatedSlot.Group` (Erik's
B29_VirginGroup: 16th B-29 a second "Red 19" in slot 8). Tests
`a_repeated_slot_in_a_sixteen_ship_box_is_renumbered`,
`a_file_with_a_repeated_slot_loads_as_its_combat_box`,
`renumbering_follows_seat_order_for_each_lead`.

### `airtask.rs` — Air Tasking and the built-in Air Support Library
(Since 2026-12-11 the library page lists only the folder packages; the
built-in list is kept for tests and generator code, not shown in the UI.)
`builtin_library` (`SortieDef`: aircraft, side, `ships` per flight,
`boxes` flights) and `build_sortie` / `build_cap` build each package with
the current template. `boxes > 1` goes through `build_box_raid`: one lead
per box with the strike package; heavy bombers take their slot in
`HEAVY_BOX_BELOW` (heights; positions come from the Combat Box layout's
`BLACK_THURSDAY_BOXES`, from the developers' 64-ship Black Thursday raid
`DEMOBlackThursday.Mission`: lead box, left box 1.8 km back / 2.1 km left,
right box 1.9 km back / 2.2 km right, slot box 5.3 km back; heights
7500 / 8000 / 7000 / 6500 m, i.e. 500 m below `HEAVY_STRIKE_ALTITUDE_M`
and the developers' 500 m steps). Each box's IP is the shared IP plus its
diamond offset in the route frame, so routes run parallel as Black
Thursday's do; the shared IP is first pushed out along its radial until
every box IP clears 10 km. Home (WP 2) and bomb run are shared.
`SortieDef::strike_only` (heavy bombers) opens the package on Strike with no
Fighter Sweep button and makes `build_cap` refuse. Library entry
**B-29 heavy raid** (`b29_raid`): 4 × 16 Simple B-29, USA 601, skill 2.
Tests `b29_raid_*`, `placing_the_b29_raid_moves_every_box_route`.

**CAP return home and formation (2026-12-15).** `cap_orders` starts with a
Formation order (`CAP_FORMATION` = `AIR_V_FORM`, density from
`formation_density`: loose for fighters), so a CAP has 6 orders and its RTB
Goto is index 5. `ensure_cap_shift` writes `CAP Shift` / `CAP Head Home`
with Random 100 (IL-2 reads Random as the chance to fire; 0 never fired);
`Stop Patrol` deactivates `Return to WP 1` and `Goto WP 1`–`4`; every `Go
Home Once …` counter that targeted `Goto WP 5` now targets the shift's
three steps (Stop Patrol, Force Complete - High, CAP Head Home); `WP 5` gets
`MISSION END`. The bring-up timer starts `CAP Shift`, so the shift runs on a
timer, with a check zone and on an exclusive plan alike (until 2026-12-17 only
`Plan N Start` did). On load `go_home_once_timer` follows `CAP Head Home` back
to the Goto timer, so the abort events come back into the Builder. `template::with_flight_events(seats, seat, edit)` runs an
edit of a lead's orders with the lead's and every follower's events in one
slice; used by `insert_goto_waypoint_after`, the builder's tree add /
normalize / remove, and `load_template`'s normalize (wingmen events index
the lead's orders). Tests `an_order_added_to_a_lead_moves_its_wingmens_events_too`,
`cap_diamond_loops_at_low_priority_until_abort`,
`cap_on_a_timer_checks_the_other_side_and_cleans_up_with_the_window`.

**Active-at-once credits (launch side 2026-12-14, return side 2026-12-17).**
`wire_side_active` launches through a chain of if / else steps that never
switches off a running timer (IL-2 pauses a deactivated timer and lets it finish
when activated again). Gate → `Credit 1` (0 s) + `Pass 1` (`CHAIN_STEP_S` 0.1 s)
→ `Pass 1 Go` → `Credit 2` + `Pass 2` … A free credit fires `Spend n` (off:
itself and the idle `Pass n Go`), `Launch n` and `Rearm n` (`CHAIN_REARM_S`
0.3 s, turns `Pass n Go` back on after `Pass n` fired into nothing). `Launch n`
pulses `Plan p Starter n` of every plan; only the armed plan's are on. The
starter starts the plan and, through `Plan p Took n`, switches on `Plan p
Return n`: the plan remembers the credit it holds. `Plan p Cancel` is 0.1 ×
credits + 0.3 s. A sortie's end (or a scramble's release) pulses all of that
plan's `Return` timers; the one that is on fires `Give n` and switches itself
off. So two ends in the same instant give back two credits, and a second end
gives nothing. The return chain before this lost a credit when two sorties ended
within 0.2 s, and scrambles bypassed it and got every credit back. The launch
chain before 2026-12-14 spent every credit on one launch (TheNightShift, 2nd
upload: the B-29 took both NATO credits, the F-86 never started).
`airtask::logic_sim::Sim` (test only) models timers / Activate / Deactivate
with both readings of Deactivate (`Off::Pause`, `Off::Cancel`) and both
orders for pulses due at the same instant; `chain_tests` run all four.

**Timer launches (2026-12-14).** `AirTaskInput::start_min` (map:
`PlacedMission::air_start_min`, default `DEFAULT_START_MIN` = 1) replaces
the first wait for that sortie (`sortie_marks_from`, `starting_at`).
`link_timer_only` runs every sortie's marks through `stagger_marks` before
it builds copies: marks in time order (ties in sortie order), any mark
within `LAUNCH_GAP_S` (30 s) of the previous one moves to previous + 30 s,
so no two flights spawn together and `mark_buckets` never sees a shared
mark on a timer (no `Draw`; `wire_draw` now only runs if the gap is 0).
The UI uses the same staggered marks (`ui::timer_schedules`, timeline,
`start_note`). Each `Plan N Start` carries `Desc "start=N"`;
`recall_sortie_start` reads it back on load (older files: the first wait).
`AirOptions::default().first_delay_min` is 1. **Reload hygiene:**
`detach_from_pack` (called in `install_base_map` for every sortie taken
out of an Air Tasking pack, with `objectives::strip_counter_events`) drops
every Target / Object / OnEvent that leaves the sortie, and those at a non-MCU
block in it. `drop_objective_links` runs before `inspect_base_map` copies the
sorties out. Before this, a reloaded sortie kept its links
into the old logic; after the next Generate those Indexes belonged to
something else (TheNightShift: the B-29 end timer fired the F-86's MISSION
END and targeted Plane Red 13; every B-29's OnKilled activated the F-86's
Zone Out ReActivate). Tests `stagger_pushes_only_marks_that_are_too_close`,
`two_sorties_on_the_same_minute_launch_a_gap_apart`,
`each_sortie_keeps_its_own_start_and_the_file_remembers_it`,
`a_sortie_read_out_of_a_package_drops_links_into_it`, UI
`two_missions_on_the_same_minute_launch_thirty_seconds_apart`.

### `weapon_range.rs` — weapon range data
Range tables keyed by script type-id (artillery max, armor / MG max
effective). `range_for_script`, `group_weapon_range`,
`attack_area_radius_m` / `suggested_attack_area_m` /
`shortest_range_m` / `area_exceeds_range` (Template Builder
AttackArea sizing, capped at 3000 m in the GUI), `ArmyUnitKind` +
`classify_army_unit` (Ship / Train / Artillery / MobileArtillery /
Armor / Supply / Infantry / AntiAir — used by Map and Army), `snap_ground_attack_areas`.
`is_infantry_script` / `group_is_infantry` detect squads.
`group_is_antiair` is a battery of flak or light AAA with no other vehicle class.
Fallbacks: `UNKNOWN_ARTILLERY_M` = 15 km, `UNKNOWN_ARMOR_M` = 2 km,
`ARTILLERY_RANGE_MIN_M` = 4.5 km. **Template, Map, Army Generator.**

### `terrain.rs` — measured ground heights
Sparse store of ground heights on a 100 m lattice (224 × 224-node tiles,
HGT1). The harvested Korea store is compiled in from `assets/korea_100m.hgt`
(`builtin` / `open_store`) so heights load with no AppData file. A newer
file at `%APPDATA%\IL2MissionUtility\terrain\korea_100m.hgt` is merged on
top. `lookup` falls back from 100 m to 200 / 400 / 800 m cells and reports
the spacing that answered; `ground_margin_m` / `parked_plane_margin_m` give
the lift for that spacing. Stores and answers only: no parsing, no placement.
**Map mode (Terrain tab), terrain_apply.rs.**

### `terrain_apply.rs` — units onto the measured ground at export
`apply_terrain_heights` runs on a finished tree just before it is written:
Vehicle / Train and their ground waypoints get terrain + margin, planes with
`StartType` 1–3 get terrain + a small lift, ships go to 0, entities keep
their offset. Units already within 5 m of the ground keep their Y;
unmeasured spots (or survey-only 800 m data) keep the old Y and are listed
in `ApplyReport`. Airborne planes, MCUs and static objects are never
touched; X/Z never change; applying twice is a no-op. ui.rs calls it for
Template, Exclusive, Army (generate + rework), Map and Fighter Pack exports
when *Apply terrain heights on export* is on (on by default; a session can turn it off) — not for Airfield.
**All generate paths except Airfield.**

### `heightprobe.rs` — terrain probe files
Builds Helper Input probe groups (`MCU_H_Input`, one per 100 m land node).
Each file holds at most 256 probes, because set-to-ground on a full
224 × 224 tile takes minutes. The 800 m survey pass is split the same way.
Ingest reads files the user snapped with the editor's *set to ground*, and
refuses ones that look unsnapped. `run_cli` serves `--probe-survey`,
`--probe-ingest`, `--probe-status`.
**Map mode (Terrain tab) and the command line.**

### `heighthelper.rs` — HeightHelper
Drives the Mission Editor key sequence (import, set to ground, save) over
those probe batches. Default is a 5-minute dry run with a timestamped log
and no keystrokes. `--shard K/N` splits the batches across machines;
`--live` writes `korea_mK.hgt`; `--height-merge` joins those into one
`HeightStore`. A failed batch stops the run so the next keystrokes are not
sent into a dialog. The utility and HeightHelper both cut probe lists into
files of 256. A survey file is one east-west line (one X, 204 km of Z, 800 m
apart). A land-tile file is 100 m spacing inside one 224-node tile (about
22.3 km west-east and 100 m north-south). `--chunk 61000` is about 14.5 MB,
roughly 78 km by 499 km, and is not either of those files.
**Command line (`--height-run`, `--height-merge`).**

### `editormap.rs` — editor map tiles
The mission-editor photographs (one picture per view, not the stitched mosaic):
PNG as captured, or WebP in the small set (`tools/mapcapture/compact_tiles.py`,
~180 MB, shipped as `IL2MissionUtility-MapPhotos.zip` on the release). The small
set trims the overlap between neighbouring captures, so its index lines carry
the tile's own `w` / `h` (`TileRef::w` / `h`; a line without them is the full
calibration view) and `tile_bounds` uses them. `image` has the `webp` feature.
The Map tab decodes up to four tiles at once (`paint_map_tiles`).
`References/MapCapture/lod0` is the zoomed-out set, about 70 m per pixel.
`korea_editor_map_extents.png` in that folder is one small picture of the
whole set. `korea_editor_map.json` places it on the Korea square. The Map
tab draws that picture at the opening scale, lod0 tiles after the view
zooms until 8×, and the close-up tiles in `References/MapCapture` from 8×
to 48×. `lod1` did not stitch and is not read. Pictures decode on a worker.
The photos are not built into the exe (about 1.5 GB as captured). `capture_dirs` lists
where they are looked for: the Settings › Map photos folder (the MapCapture
folder itself, or one holding `MapCapture` or `References\MapCapture`), then
`References\MapCapture` in the working folder and next to the exe.
`PhotoCheck::find` reports which sets are there without reading them;
`EditorMap::dir` is where a loaded set came from. Without the close-up set
`map_zoom_max` is 12× (48× with it), and zooming past it shows
`MAP_ZOOM_CAP_NOTE` once.
Ground placement does not read them. Open ground and woods are the packed
mask. `classify_rgb` is the olive and beige test used when that mask is baked.
**Map mode.**

### `watermap.rs` — water/terrain queries
Packed Korea terrain mask from `assets/combined_terrain.bin`
(`WMAP` + width/height + cells). Pixel (0,0) is the north-west corner
of the mission square. Bitfield: water `& 1`, road `& 2` (reserved),
open `& 4`, woods `& 8`. Woods are baked offline from editor tiles
(`py -3 tools/mapcapture/bake_woods.py`); placement does not open those
pictures. `TerrainMap` (`WaterMap` is a historical alias):
`builtin()`, `is_water_xz` / `is_open_xz` / `is_woods_xz`. Used by ship
placement (stay in water) and ground placement (stay on dry open land,
out of the woods).
**Map mode, Army Generator.**

### `main.rs`
Binary entry: declares every `src/*.rs` module (plus
`frontlines/timeline.rs` via `frontlines`). `--height-*` and `--probe-*`
run those tools and exit; otherwise it calls `ui::run()`.
There is no `lib.rs`.

## Header template (for per-file doc comments)

```rust
//! <file> — <one-line purpose>
//!
//! <2–6 sentences: what it owns, what it does NOT do, key design notes.>
//!
//! ## Public API
//! * `fn ...` — ...
//!
//! ## Used by
//! * ui.rs (<mode>) — ...
```
