//! IL-2 Group Generator — binary crate for IL-2 Sturmovik: Great Battles
//! (Korea map).
//!
//! Declares every `src/` module and boots the egui app via [`ui::run`].
//! `--height-run` / `--height-merge` run HeightHelper, and `--probe-*`
//! arguments run the terrain probe tools; see `heighthelper` and `heightprobe`.
//! There is no `lib.rs`. See `docs/src-guide.md` for the per-file map.
//! Parsing lives in [`parser`] → [`ast`]; writing in [`serialize`].

mod aircraft;
mod airfield;
mod airstart;
mod airtask;
mod ao_inside;
mod ast;
mod bombers;
mod bundled_airfields;
mod duplicate;
mod ending;
mod field_convert;
mod editormap;
mod flights;
mod frontlines;
mod geo;
mod harvest;
mod heighthelper;
mod heightprobe;
mod help;
mod korea_fields;
mod locale;
mod mapclip;
mod mapfighters;
mod mapground;
mod mapload;
mod mapnet;
mod mapshipping;
mod marks;
mod mission;
mod chokepoint;
mod model_spec;
mod objectives;
mod pack;
mod parser;
mod payloads;
mod placement;
mod provisions;
mod recce;
mod recon;
mod release;
mod richpaste;
mod scramble;
mod serialize;
mod shell;
mod template;
mod terrain;
mod terrain_apply;
mod theme;
mod ui;
mod warden;
mod watermap;
mod weapon_range;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = heighthelper::run_cli(&args) {
        std::process::exit(code);
    }
    if let Some(code) = heightprobe::run_cli(&args) {
        std::process::exit(code);
    }
    ui::run()
}
