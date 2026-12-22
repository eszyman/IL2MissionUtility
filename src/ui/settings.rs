//! # settings.rs — Settings page
//!
//! The four folders the utility reads and exports to, the harvester's
//! options, whether the map draws and exports the Warden marks, where the
//! editor map photos are (Map photos, `crate::editormap::PhotoCheck`), and this
//! copy's version against the latest GitHub release (`crate::release`).
//! Each folder's page lists the `.Group` files at the top of it
//! (Template, Army Generator, Air Support Library) or loads them
//! (Airfields), and Export / Generate opens its save dialog there.
//! Settings are kept in `%APPDATA%\IL2MissionUtility\settings.ini`. The
//! same file keeps the page that was up (`page=`), so the app reopens there.
//!
//! Hooks `ui.rs` calls: `settings_page`, `settings_text`,
//! `save_settings_now`, `load_settings`, `folder_groups`, `in_folder`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};

use crate::release::{self, ReleaseLook, VersionOrder};
use crate::shell;
use crate::theme::c;

use super::{ActivationView, AirView, AppMode, Page, Status, dialog, group_files_in_dir};

/// `page=` values in `settings.ini`, one per rail item. Activation keeps its
/// sub-mode, since Timer, Scramble and Exclusive are different pages.
const VIEW_KEYS: [(&str, Page); 15] = [
    ("map", Page::Map),
    ("airfields", Page::Airfields),
    ("forces", Page::Forces),
    ("template", Page::Template),
    ("army", Page::Army),
    ("library", Page::Library),
    ("activation", Page::Activation),
    ("activation-scramble", Page::Activation),
    ("activation-exclusive", Page::Activation),
    ("fighters", Page::Fighters),
    ("mission", Page::Mission),
    ("objectives", Page::Objectives),
    ("weather", Page::Weather),
    ("briefing", Page::Briefing),
    ("settings", Page::Settings),
];

/// Where the settings file lives (next to the exe when `APPDATA` is unset).
fn settings_path() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()?
                .parent()
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(|| PathBuf::from("."))
        .join("IL2MissionUtility")
        .join("settings.ini")
}

/// Folder listings are read again after this long, so a file saved there
/// shows up without a restart.
const FOLDER_REFRESH: Duration = Duration::from_secs(3);

/// A file dialog that opens in `folder` when that folder exists.
pub(super) fn in_folder(dialog: dialog::FileDialog, folder: &str) -> dialog::FileDialog {
    let dir = Path::new(folder.trim());
    if !folder.trim().is_empty() && dir.is_dir() {
        dialog.set_directory(dir)
    } else {
        dialog
    }
}

impl super::GroupGeneratorApp {
    /// Settings › Map photos: where the editor map photographs are, whether
    /// each set is found, and how to get them.
    fn map_photos_section(&mut self, ui: &mut egui::Ui) {
        shell::section_title(ui, "Map photos (high detail)", None);
        shell::hint(
            ui,
            "The detailed Korea map is made of photographs of the IL-2 mission editor map. They are about 1.5 GB, so they are not built into the utility or included in the GitHub download. Without them the map uses a built-in picture and stops zooming at 12×; with them it zooms to 48×.",
            false,
        );
        ui.add_space(4.0);
        let mut changed = false;
        egui::Grid::new("settings_map_photos")
            .num_columns(3)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                changed = folder_row(
                    ui,
                    (ui.available_width() - 290.0).clamp(300.0, 800.0),
                    "Map photos",
                    "Map",
                    &mut self.map_photos_folder,
                );
            });
        if changed {
            self.rearm_map_photos();
        }
        let found = crate::editormap::PhotoCheck::find(self.map_photos_dir().as_deref());
        let line = |ui: &mut egui::Ui, dir: &Option<PathBuf>, what: &str| {
            ui.horizontal_wrapped(|ui| match dir {
                Some(dir) => {
                    ui.label(RichText::new("✔").color(c::ACCENT_700));
                    ui.label(format!("{what}: {}", dir.display()));
                }
                None => {
                    ui.label(RichText::new("✖").color(c::WARN_TEXT));
                    ui.label(RichText::new(format!("{what}: not found")).strong());
                }
            });
        };
        line(ui, &found.close_up, "Close-up photos (zoom 8× to 48×)");
        line(ui, &found.overview, "Zoomed-out photos (lod0)");
        let loaded = crate::editormap::with_installed(|map| map.dir.clone());
        if let (Some(now), Some(want)) = (&loaded, &found.close_up)
            && now != want
        {
            shell::hint(
                ui,
                &format!(
                    "The map is using the photos in {}. The new folder is used the next time the utility starts.",
                    now.display()
                ),
                false,
            );
        }
        if found.close_up.is_none() || found.overview.is_none() {
            ui.add_space(4.0);
            ui.label(RichText::new("To get the high-detail map").strong());
            for step in MAP_PHOTO_STEPS {
                ui.label(format!("• {step}"));
            }
        }
    }

    /// `.Group` files at the top of `folder`, read at most every few seconds.
    pub(super) fn folder_groups(&self, folder: &str) -> Vec<PathBuf> {
        let dir = PathBuf::from(folder.trim());
        let mut cache = self.folder_cache.borrow_mut();
        if let Some((at, files)) = cache.get(&dir)
            && at.elapsed() < FOLDER_REFRESH
        {
            return files.clone();
        }
        let files = group_files_in_dir(&dir);
        cache.insert(dir, (Instant::now(), files.clone()));
        files
    }

    /// Everything Settings keeps, one `key=value` line each.
    pub(super) fn settings_text(&self) -> String {
        format!(
            "templates={}\narmy={}\nlibrary={}\nairfields={}\nmissions={}\nradius={}\nkeep_ai={}\nwarden={}\nrandom_marks={}\nmap_photos={}\n",
            self.tpl_folder.trim(),
            self.army_folder.trim(),
            self.library_folder.trim(),
            self.harvest_db_dir.trim(),
            self.harvest_missions_dir.trim(),
            self.harvest_cfg.radius_m,
            self.harvest_cfg.keep_ai_planes,
            self.warden_marks,
            self.random_marks,
            self.map_photos_folder.trim(),
        )
    }

    /// Read the settings file, if there is one, and open the page that was
    /// up last time. Unknown keys are ignored.
    pub(super) fn load_settings(&mut self) {
        let text = match std::fs::read_to_string(settings_path()) {
            Ok(text) => text,
            Err(err) => {
                self.settings_unreadable = err.kind() != std::io::ErrorKind::NotFound;
                return;
            }
        };
        self.apply_settings_text(&text);
        self.settings_saved = self.settings_text();
        let page = text.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "page").then(|| value.trim())
        });
        if let Some(page) = page {
            self.go_view_key(page);
        }
        self.view_saved = Some(self.view_key());
    }

    /// The page on screen as a `page=` value.
    pub(super) fn view_key(&self) -> &'static str {
        let page = self.page();
        if page != Page::Activation {
            return VIEW_KEYS
                .iter()
                .find(|(_, p)| *p == page)
                .map_or("template", |(key, _)| key);
        }
        if self.mode == AppMode::Exclusive {
            "activation-exclusive"
        } else if self.air_view == AirView::Scramble {
            "activation-scramble"
        } else {
            "activation"
        }
    }

    /// Open the page a `page=` value names. An unknown value changes nothing.
    pub(super) fn go_view_key(&mut self, key: &str) {
        let Some(&(key, page)) = VIEW_KEYS.iter().find(|(k, _)| *k == key) else {
            return;
        };
        match key {
            "activation" => self.go_activation(ActivationView::Timer),
            "activation-scramble" => self.go_activation(ActivationView::Scramble),
            "activation-exclusive" => self.go_activation(ActivationView::Exclusive),
            _ => self.go_page(page),
        }
    }

    /// End of each frame: write the file when the page changed, so the next
    /// launch opens on it. Quiet; only a failed write shows in the status.
    pub(super) fn save_view(&mut self) {
        if self.settings_unreadable {
            return;
        }
        let view = self.view_key();
        if self.view_saved == Some(view) {
            return;
        }
        if let Err(err) = self.write_settings_file() {
            self.status = Status::Error(format!("Could not save the open page: {err}"));
        }
    }

    /// The file's text: everything Settings keeps, then the open page.
    pub(super) fn settings_file_text(&self) -> String {
        format!("{}page={}\n", self.settings_text(), self.view_key())
    }

    /// Write `settings.ini` (not in tests) and note what it now holds.
    fn write_settings_file(&mut self) -> std::io::Result<PathBuf> {
        let text = self.settings_file_text();
        self.settings_saved = self.settings_text();
        self.view_saved = Some(self.view_key());
        let path = settings_path();
        if cfg!(test) {
            return Ok(path);
        }
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, text))
            .map(|()| path)
    }

    pub(super) fn apply_settings_text(&mut self, text: &str) {
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().to_string();
            match key.trim() {
                "templates" if !value.is_empty() => self.tpl_folder = value,
                "army" if !value.is_empty() => self.army_folder = value,
                "library" if !value.is_empty() => self.library_folder = value,
                "airfields" if !value.is_empty() => self.harvest_db_dir = value,
                "missions" if !value.is_empty() => self.harvest_missions_dir = value,
                "radius" => {
                    if let Ok(r) = value.parse::<f64>() {
                        self.harvest_cfg.radius_m = r.clamp(1000.0, 10_000.0);
                    }
                }
                "keep_ai" => self.harvest_cfg.keep_ai_planes = value == "true",
                "warden" => self.warden_marks = value != "false",
                "random_marks" => self.random_marks = value != "false",
                "map_photos" if value != self.map_photos_folder.trim() => {
                    self.map_photos_folder = value;
                    self.rearm_map_photos();
                }
                _ => {}
            }
        }
    }

    /// Write the settings file now. Tests never write it.
    pub(super) fn save_settings_now(&mut self) {
        if cfg!(test) {
            let _ = self.write_settings_file();
            self.status = Status::Info("Settings saved.".into());
            return;
        }
        self.settings_unreadable = false;
        self.status = match self.write_settings_file() {
            Ok(path) => Status::Info(format!("Settings saved to {}.", path.display())),
            Err(err) => Status::Error(format!(
                "Could not save {}: {err}",
                settings_path().display()
            )),
        };
    }

    pub(super) fn settings_page(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("settings_page")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(8.0);
                    ui.set_max_width(1100.0);
                    self.settings_body(ui);
                });
        });
        // Saved as soon as something changes, so nothing is lost on exit.
        let now = self.settings_text();
        if now != self.settings_saved {
            let before = std::mem::take(&mut self.status);
            self.save_settings_now();
            if matches!(self.status, Status::Info(_)) {
                self.status = before;
            }
        }
    }

    fn settings_body(&mut self, ui: &mut egui::Ui) {
        // Saved as they change; a failed write says so and can be retried.
        let failed = matches!(&self.status, Status::Error(text) if text.starts_with("Could not save"));
        if failed {
            let mut retry = false;
            ui.horizontal(|ui| {
                shell::warning(ui, "The settings could not be saved.");
                retry = ui.button("Retry save").clicked();
            });
            if retry {
                self.save_settings_now();
            }
        } else {
            shell::hint(ui, "Settings are saved automatically as you change them.", false);
        }
        ui.add_space(4.0);
        shell::section_title(ui, "Folders", None);
        shell::hint(
            ui,
            "Each page lists the .Group files at the top of its folder, and Export / Generate opens there. Airfields loads every airfield group in its folder.",
            false,
        );
        ui.add_space(4.0);
        let mut airfields_changed = false;
        // The path takes the width the label and Browse… leave.
        let field_w = (ui.available_width() - 290.0).clamp(300.0, 800.0);
        egui::Grid::new("settings_folders")
            .num_columns(3)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                folder_row(ui, field_w, "Templates", "Template", &mut self.tpl_folder);
                folder_row(ui, field_w, "Army Generator", "Army Generator", &mut self.army_folder);
                folder_row(
                    ui,
                    field_w,
                    "Air Support Library",
                    "Air Support Library",
                    &mut self.library_folder,
                );
                airfields_changed =
                    folder_row(ui, field_w, "Airfields", "Airfields", &mut self.harvest_db_dir);
            });
        if airfields_changed {
            // Read the airfield database again from the new folder.
            self.airbase_scan_dir.clear();
            self.provisions_loaded_for.clear();
        }
        ui.add_space(12.0);
        ui.separator();
        shell::section_title(ui, "Harvester", None);
        egui::Grid::new("settings_harvest")
            .num_columns(3)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                folder_row(
                    ui,
                    (ui.available_width() - 290.0).clamp(300.0, 800.0),
                    "Game Missions folder",
                    "Harvester",
                    &mut self.harvest_missions_dir,
                );
            });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Radius");
            ui.add(
                egui::DragValue::new(&mut self.harvest_cfg.radius_m)
                    .range(1000.0..=10000.0)
                    .speed(50.0)
                    .suffix(" m"),
            )
            .on_hover_text("Objects this close to the field are cut out with it; logic further out is kept through links.");
            ui.checkbox(&mut self.harvest_cfg.keep_ai_planes, "Keep AI planes");
        });
        shell::hint(
            ui,
            "The harvester watches the Missions folder for a new _gen.mission and files each airfield in the Airfields folder.",
            false,
        );
        ui.add_space(12.0);
        ui.separator();
        shell::section_title(ui, "Map", None);
        ui.checkbox(
            &mut self.warden_marks,
            "Warden marks (Bullseye and Home Plate)",
        )
        .on_hover_text("Each side's Bullseye range rings and Home Plate outline, for Warden.");
        shell::hint(
            ui,
            "Off: the map does not show them and Export Base Map leaves them out of the file.",
            false,
        );
        ui.add_space(6.0);
        ui.checkbox(&mut self.random_marks, "Random flight names and tail numbers")
            .on_hover_text("Each AI flight gets its own colour and number, so missions do not all start with Red 11.");
        shell::hint(
            ui,
            "On: each Export Base Map draws new ones, and no two flights in the file share a colour and number. Off: flights keep the names their templates gave them. Hand-named aircraft are never renamed.",
            false,
        );
        ui.add_space(12.0);
        ui.separator();
        self.map_photos_section(ui);
        ui.add_space(12.0);
        ui.separator();
        self.version_section(ui);
        ui.add_space(12.0);
        ui.label(
            RichText::new(format!("Kept in {}", settings_path().display()))
                .small()
                .color(c::NEUTRAL_700),
        );
    }
}

impl super::GroupGeneratorApp {
    /// Settings › Version: this copy against the latest GitHub release, the
    /// release page, and Check again (the same check the app runs at startup).
    fn version_section(&mut self, ui: &mut egui::Ui) {
        shell::section_title(ui, "Version", None);
        let this = release::VERSION;
        let (line, color, page) = match self.release.look() {
            ReleaseLook::NotChecked => (
                format!("This copy is {this}. GitHub has not been checked yet."),
                c::NEUTRAL_700,
                None,
            ),
            ReleaseLook::Checking => (
                format!("This copy is {this}. Checking the latest GitHub release."),
                c::NEUTRAL_700,
                None,
            ),
            ReleaseLook::Ready { published, order } => {
                let line = match order {
                    VersionOrder::Same => {
                        format!("This copy is {this}, the same as the latest GitHub release ({}).", published.tag)
                    }
                    VersionOrder::Behind => format!(
                        "This copy is {this}. A newer release, {}, is on GitHub.",
                        published.tag
                    ),
                    VersionOrder::Ahead => format!(
                        "This copy is {this}. The latest GitHub release is still {}.",
                        published.tag
                    ),
                };
                let color = if order == VersionOrder::Behind {
                    c::WARN_TEXT
                } else {
                    c::TEXT
                };
                let page = (!published.page.is_empty()).then_some(published.page);
                (line, color, page)
            }
            ReleaseLook::Failed(err) => (
                format!("This copy is {this}. {err}"),
                c::WARN_TEXT,
                Some(release::RELEASES_PAGE.to_string()),
            ),
        };
        ui.label(RichText::new(line).color(color));
        ui.add_space(4.0);
        let busy = self.release.busy();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new("Check again").min_size(egui::vec2(0.0, 28.0)),
                )
                .on_hover_text("Ask GitHub for the latest release now.")
                .clicked()
            {
                self.release.start(ui.ctx());
            }
            if let Some(page) = page {
                ui.hyperlink_to("Open the release on GitHub", page);
            }
        });
        shell::hint(
            ui,
            "Checked each time the utility starts. To update, download the new exe from the release and replace this one; settings are kept.",
            false,
        );
    }
}

/// How to get the editor map photos, shown in Settings › Map photos while a
/// set is missing. USER_MANUAL.md › Settings › Map photos says the same.
const MAP_PHOTO_STEPS: [&str; 4] = [
    "Get the MapCapture folder: it is References\\MapCapture in the IL2MissionUtility source folder (made with tools\\mapcapture), or a copy shared by whoever gave you the utility.",
    "Only these parts are used (about 1.5 GB): calibration.json and the tiles folder, and in lod0 the same two plus korea_editor_map.json and korea_editor_map_extents.png. The big .tif and .png mosaics, lod1 and the old captures can be left out.",
    "Click Browse… above and pick that MapCapture folder (or the folder that holds it), or put it next to IL2MissionUtility.exe as References\\MapCapture and leave Map photos empty.",
    "The Map page picks the photos up at once; the two lines above turn to ✔ when each set is found.",
];

/// One folder row: label, path, Browse…. Returns true when Browse picked a
/// folder or the typed path was committed (focus left the field).
fn folder_row(ui: &mut egui::Ui, width: f32, label: &str, page: &str, value: &mut String) -> bool {
    let mut changed = false;
    ui.label(label).on_hover_text(format!("Used by {page}"));
    let full = value.clone();
    let edit = ui
        .add(
            egui::TextEdit::singleline(value)
                .desired_width(width)
                .min_size(egui::vec2(120.0, 28.0)),
        )
        .on_hover_text(full);
    if edit.lost_focus() {
        changed = true;
    }
    if ui.button("Browse…").clicked() {
        let start = super::settings::in_folder(dialog::FileDialog::new(), value);
        if let Some(dir) = start.pick_folder() {
            *value = dir.display().to_string();
            changed = true;
        }
    }
    let exists = Path::new(value.trim()).is_dir();
    ui.end_row();
    if !exists && !value.trim().is_empty() {
        ui.label("");
        ui.label(
            RichText::new("Folder not found")
                .small()
                .color(c::WARN_TEXT),
        );
        ui.label("");
        ui.end_row();
    }
    changed
}
