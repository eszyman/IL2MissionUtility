//! Editor map tiles photographed from the mission editor.
//!
//! The stitched TIFF and PNG are the same picture at full resolution and are
//! too large to keep open. This module reads an index only: one picture per
//! view (PNG as captured, WebP in the small set), plus the calibration that places it on the Korea square. `References/MapCapture`
//! is the close-up set. `References/MapCapture/lod0` is the zoomed-out set
//! (about 70 m per pixel). `korea_editor_map_extents.png` in that folder is one
//! small picture of the whole set; this module records its path and the bounds
//! from `korea_editor_map.json` and does not decode it. `lod1` did not stitch
//! and is not read. The Map tab draws the tiles that intersect the current view.
//! Ground placement does not read them. Open ground and woods come from the
//! packed terrain mask. Woods are baked into that mask offline
//! (`py -3 tools/mapcapture/bake_woods.py`), using the same olive and beige
//! test as `classify_rgb`.
//!
//! The small set (`py -3 tools/mapcapture/compact_tiles.py`, about 180 MB) is
//! WebP with the overlap between neighbouring captures trimmed off; each of
//! its index lines gives the tile's own `w` / `h`. Tiles keep full resolution.
//!
//! The photographs are not built into the exe (about 1.5 GB as captured). They are looked
//! for under the folder chosen in Settings › Map photos, then
//! `References/MapCapture` in the working folder and next to the exe
//! (`capture_dirs`). Without them the Map tab uses the built-in JPEG and stops
//! zooming at 12×.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static INSTALLED: OnceLock<EditorMap> = OnceLock::new();
static OVERVIEW: OnceLock<EditorMap> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    /// Green vegetation on the editor map.
    Wood,
    /// Beige field or open ground.
    Field,
}

#[derive(Clone, Debug)]
pub struct TileRef {
    pub row: i32,
    pub col: i32,
    pub z_left: f64,
    pub x_top: f64,
    /// Picture size in pixels. The small set trims the capture overlap, so
    /// its tiles are smaller than the calibration's view and the index says
    /// so with `w` / `h`. A line without them is the full view.
    pub w: u32,
    pub h: u32,
    pub path: PathBuf,
}

pub struct EditorMap {
    pub mpp_z: f64,
    pub mpp_x: f64,
    tiles: Vec<TileRef>,
    buckets: HashMap<(i32, i32), Vec<usize>>,
    /// The folder the set was read from.
    pub dir: PathBuf,
}

pub fn install(map: EditorMap) {
    let _ = INSTALLED.set(map);
}

pub fn install_overview(map: EditorMap) {
    let _ = OVERVIEW.set(map);
}

pub fn with_installed<R>(f: impl FnOnce(&EditorMap) -> R) -> Option<R> {
    INSTALLED.get().map(f)
}

pub fn with_overview<R>(f: impl FnOnce(&EditorMap) -> R) -> Option<R> {
    OVERVIEW.get().map(f)
}

/// `MapCapture` folders to try, best first. `chosen` is the Settings › Map
/// photos folder: the MapCapture folder itself, or a folder holding
/// `MapCapture` or `References\MapCapture` (the repo, or the exe's folder).
/// Then `References\MapCapture` in the working folder and next to the exe.
pub fn capture_dirs(chosen: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = chosen.filter(|dir| !dir.as_os_str().is_empty()) {
        out.push(dir.to_path_buf());
        out.push(dir.join("MapCapture"));
        out.push(dir.join("References").join("MapCapture"));
    }
    let mut roots = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.to_path_buf());
        }
    }
    out.extend(
        roots
            .into_iter()
            .map(|root| root.join("References").join("MapCapture")),
    );
    out
}

/// A folder holds a tile set when it has `calibration.json` and `tiles\index.jsonl`.
fn has_tile_set(dir: &Path) -> bool {
    dir.join("calibration.json").is_file() && dir.join("tiles").join("index.jsonl").is_file()
}

/// Where the two photo sets would be read from, without reading them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhotoCheck {
    /// The close-up set (zoom past 8×, up to 48×).
    pub close_up: Option<PathBuf>,
    /// The zoomed-out `lod0` set.
    pub overview: Option<PathBuf>,
}

impl PhotoCheck {
    pub fn find(chosen: Option<&Path>) -> Self {
        let dirs = capture_dirs(chosen);
        Self {
            close_up: dirs.iter().find(|dir| has_tile_set(dir)).cloned(),
            overview: dirs
                .iter()
                .map(|dir| dir.join("lod0"))
                .find(|dir| has_tile_set(dir)),
        }
    }
}

fn bucket_key(m: f64) -> i32 {
    (m / 20_000.0).floor() as i32
}

impl EditorMap {
    pub fn load_default(chosen: Option<&Path>) -> Option<Self> {
        capture_dirs(chosen)
            .into_iter()
            .find_map(|dir| Self::load(&dir).ok())
    }

    /// Zoomed-out editor capture. Same `z_left` / `x_top` placement as the
    /// close-up tiles. The stitched mosaic in that folder is not opened.
    pub fn load_overview(chosen: Option<&Path>) -> Option<Self> {
        capture_dirs(chosen)
            .into_iter()
            .map(|dir| dir.join("lod0"))
            .find_map(|dir| Self::load(&dir).ok())
    }

    pub fn load(dir: &Path) -> Result<Self, String> {
        let cal = std::fs::read_to_string(dir.join("calibration.json"))
            .map_err(|e| format!("calibration.json: {e}"))?;
        let mpp_z = json_number(&cal, "mpp_z").ok_or("calibration is missing mpp_z")?;
        let mpp_x = json_number(&cal, "mpp_x").ok_or("calibration is missing mpp_x")?;
        let viewport = json_array4(&cal, "viewport").ok_or("calibration is missing viewport")?;
        let tile_w = viewport[2] as u32;
        let tile_h = viewport[3] as u32;
        if mpp_z <= 0.0 || mpp_x <= 0.0 || tile_w == 0 || tile_h == 0 {
            return Err("calibration has an empty view".into());
        }
        let index = std::fs::read_to_string(dir.join("tiles").join("index.jsonl"))
            .map_err(|e| format!("tiles/index.jsonl: {e}"))?;
        let mut tiles = Vec::new();
        for line in index.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Some(file) = json_string(line, "file") else {
                continue;
            };
            let Some(row) = json_number(line, "row") else {
                continue;
            };
            let Some(col) = json_number(line, "col") else {
                continue;
            };
            let Some(z_left) = json_number(line, "z_left") else {
                continue;
            };
            let Some(x_top) = json_number(line, "x_top") else {
                continue;
            };
            let size = |key: &str, full: u32| {
                json_number(line, key)
                    .filter(|v| *v >= 1.0)
                    .map_or(full, |v| v as u32)
            };
            tiles.push(TileRef {
                row: row as i32,
                col: col as i32,
                z_left,
                x_top,
                w: size("w", tile_w),
                h: size("h", tile_h),
                path: dir.join("tiles").join(file),
            });
        }
        if tiles.is_empty() {
            return Err("the tile index is empty".into());
        }
        tiles.sort_by_key(|t| (t.row, t.col));
        let map = Self {
            mpp_z,
            mpp_x,
            tiles,
            buckets: HashMap::new(),
            dir: dir.to_path_buf(),
        };
        let mut buckets: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (i, tile) in map.tiles.iter().enumerate() {
            let (x0, x1, z0, z1) = map.tile_bounds(tile);
            let mut ix = bucket_key(x0);
            while ix <= bucket_key(x1) {
                let mut iz = bucket_key(z0);
                while iz <= bucket_key(z1) {
                    buckets.entry((ix, iz)).or_default().push(i);
                    iz += 1;
                }
                ix += 1;
            }
        }
        Ok(Self { buckets, ..map })
    }

    pub fn tile_bounds(&self, tile: &TileRef) -> (f64, f64, f64, f64) {
        let z1 = tile.z_left + f64::from(tile.w) * self.mpp_z;
        let x0 = tile.x_top - f64::from(tile.h) * self.mpp_x;
        (x0, tile.x_top, tile.z_left, z1)
    }

    /// Tiles that meet the world box `(x0, x1, z0, z1)`. The bucket index
    /// keeps a pan from walking every tile on the map.
    pub fn tiles_touching(&self, x0: f64, x1: f64, z0: f64, z1: f64) -> Vec<&TileRef> {
        let hits = |tile: &TileRef| {
            let (sx, nx, wz, ez) = self.tile_bounds(tile);
            nx > x0 && sx < x1 && ez > z0 && wz < z1
        };
        if self.buckets.is_empty() {
            return self.tiles.iter().filter(|tile| hits(tile)).collect();
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut ix = bucket_key(x0);
        let ix1 = bucket_key(x1);
        let iz1 = bucket_key(z1);
        while ix <= ix1 {
            let mut iz = bucket_key(z0);
            while iz <= iz1 {
                if let Some(indexes) = self.buckets.get(&(ix, iz)) {
                    for &i in indexes {
                        if seen.insert(i) && hits(&self.tiles[i]) {
                            out.push(&self.tiles[i]);
                        }
                    }
                }
                iz += 1;
            }
            ix += 1;
        }
        out
    }
}

/// One small picture of the lod0 capture, for the map's opening scale.
///
/// `korea_editor_map.json` is the stitched image's georef (`il2_x_north` is
/// the top edge, `il2_z_west` the left edge). The extents file is that same
/// picture scaled down, so it covers the same ground. The PNG is not opened.
#[derive(Clone, Debug)]
pub struct OverviewExtents {
    pub path: PathBuf,
    pub x_top: f64,
    pub x_bottom: f64,
    pub z_left: f64,
    pub z_right: f64,
}

impl OverviewExtents {
    pub fn load(chosen: Option<&Path>) -> Option<Self> {
        capture_dirs(chosen)
            .into_iter()
            .map(|dir| dir.join("lod0"))
            .find_map(|dir| Self::from_dir(&dir).ok())
    }

    pub fn from_dir(dir: &Path) -> Result<Self, String> {
        let path = dir.join("korea_editor_map_extents.png");
        if !path.is_file() {
            return Err("korea_editor_map_extents.png is missing".into());
        }
        let text = std::fs::read_to_string(dir.join("korea_editor_map.json"))
            .map_err(|e| format!("korea_editor_map.json: {e}"))?;
        let (x_bottom, x_top, z_left, z_right) = mosaic_bounds(&text)?;
        Ok(Self {
            path,
            x_top,
            x_bottom,
            z_left,
            z_right,
        })
    }
}

/// World edges of the stitched lod0 image: south, north, west, east.
fn mosaic_bounds(text: &str) -> Result<(f64, f64, f64, f64), String> {
    let x_top =
        json_number(text, "il2_x_north").ok_or("korea_editor_map.json is missing il2_x_north")?;
    let z_left =
        json_number(text, "il2_z_west").ok_or("korea_editor_map.json is missing il2_z_west")?;
    let width = json_number(text, "width").ok_or("korea_editor_map.json is missing width")?;
    let height = json_number(text, "height").ok_or("korea_editor_map.json is missing height")?;
    let mpp_x = json_number(text, "meters_per_pixel_x")
        .ok_or("korea_editor_map.json is missing meters_per_pixel_x")?;
    let mpp_z = json_number(text, "meters_per_pixel_z")
        .ok_or("korea_editor_map.json is missing meters_per_pixel_z")?;
    if width <= 0.0 || height <= 0.0 || mpp_x <= 0.0 || mpp_z <= 0.0 {
        return Err("korea_editor_map.json has an empty image".into());
    }
    Ok((
        x_top - height * mpp_x,
        x_top,
        z_left,
        z_left + width * mpp_z,
    ))
}

/// One editor-map pixel. Contours, the grid, and type are left unclassified.
pub fn classify_rgb(r: u8, g: u8, b: u8) -> Option<Cover> {
    if r >= 205 && g >= 185 && b >= 160 && r as i16 + 8 >= g as i16 && r as i16 - b as i16 <= 60 {
        return Some(Cover::Field);
    }
    if g as i16 + 18 >= r as i16 && g as i16 > b as i16 + 25 && (140..215).contains(&g) && b < 165 {
        return Some(Cover::Wood);
    }
    None
}

fn json_number(text: &str, key: &str) -> Option<f64> {
    let pat = format!("\"{key}\"");
    let i = text.find(&pat)?;
    let rest = text[i + pat.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let end = rest
        .find(|c: char| {
            !(c.is_ascii_digit() || c == '.' || c == '-' || c == 'e' || c == 'E' || c == '+')
        })
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn json_string(text: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let i = text.find(&pat)?;
    let rest = text[i + pat.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn json_array4(text: &str, key: &str) -> Option<[f64; 4]> {
    let pat = format!("\"{key}\"");
    let i = text.find(&pat)?;
    let rest = text[i + pat.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('[')?;
    let end = rest.find(']')?;
    let mut nums = rest[..end]
        .split(',')
        .filter_map(|s| s.trim().parse::<f64>().ok());
    Some([nums.next()?, nums.next()?, nums.next()?, nums.next()?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beige_is_field_and_olive_is_wood() {
        assert_eq!(classify_rgb(222, 207, 181), Some(Cover::Field));
        assert_eq!(classify_rgb(190, 190, 150), Some(Cover::Wood));
        assert_eq!(classify_rgb(180, 190, 140), Some(Cover::Wood));
        assert_eq!(classify_rgb(40, 30, 20), None);
        assert_eq!(classify_rgb(150, 155, 170), None);
    }

    #[test]
    fn tile_bounds_and_overlap_query() {
        let map = EditorMap {
            mpp_z: 10.0,
            mpp_x: 10.0,
            tiles: vec![TileRef {
                row: 0,
                col: 1,
                z_left: 1_000.0,
                x_top: 5_000.0,
                w: 100,
                h: 50,
                path: PathBuf::new(),
            }],
            buckets: HashMap::new(),
            dir: PathBuf::new(),
        };
        let (x0, x1, z0, z1) = map.tile_bounds(&map.tiles[0]);
        assert_eq!((x0, x1, z0, z1), (4_500.0, 5_000.0, 1_000.0, 2_000.0));
        assert!(map.tiles_touching(4_600.0, 4_700.0, 1_100.0, 1_200.0).len() == 1);
        assert!(map.tiles_touching(100.0, 200.0, 100.0, 200.0).is_empty());
    }

    #[test]
    fn trimmed_tiles_carry_their_own_size() {
        let dir = std::env::temp_dir().join(format!("il2mu_trimmed_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("tiles")).unwrap();
        std::fs::write(
            dir.join("calibration.json"),
            r#"{"mpp_z": 10.0, "mpp_x": 5.0, "viewport": [0, 0, 100, 60]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("tiles").join("index.jsonl"),
            concat!(
                r#"{"row": 0, "col": 0, "file": "r0000_c0000.png", "z_left": 0.0, "x_top": 300.0}"#,
                "\n",
                r#"{"row": 0, "col": 1, "file": "r0000_c0001.webp", "z_left": 950.0, "x_top": 290.0, "w": 90, "h": 56}"#,
                "\n",
            ),
        )
        .unwrap();
        let map = EditorMap::load(&dir).unwrap();
        // A line without w / h is the full view.
        assert_eq!(map.tile_bounds(&map.tiles[0]), (0.0, 300.0, 0.0, 1_000.0));
        // A trimmed tile uses its own size.
        assert_eq!((map.tiles[1].w, map.tiles[1].h), (90, 56));
        assert_eq!(map.tile_bounds(&map.tiles[1]), (10.0, 290.0, 950.0, 1_850.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn index_numbers_round_trip() {
        let line =
            r#"{"row": 2, "col": 4, "file": "r0002_c0004.png", "z_left": 12.5, "x_top": 80.0}"#;
        assert_eq!(json_number(line, "row"), Some(2.0));
        assert_eq!(json_number(line, "z_left"), Some(12.5));
        assert_eq!(
            json_string(line, "file").as_deref(),
            Some("r0002_c0004.png")
        );
        let cal = "\"viewport\": [\n  1,\n  2,\n  1435,\n  901\n]";
        assert_eq!(
            json_array4(cal, "viewport"),
            Some([1.0, 2.0, 1435.0, 901.0])
        );
    }

    #[test]
    fn lod0_overview_covers_the_korea_square() {
        let dir = Path::new("References/MapCapture/lod0");
        if !dir.join("calibration.json").is_file() {
            return;
        }
        let map = EditorMap::load(dir).expect("lod0 index");
        assert!(map.tiles.len() > 1);
        assert!(
            (map.mpp_z - 70.0).abs() < 5.0 && (map.mpp_x - 70.0).abs() < 5.0,
            "lod0 scale {} {}",
            map.mpp_z,
            map.mpp_x
        );
        let mut north = f64::MIN;
        let mut south = f64::MAX;
        let mut west = f64::MAX;
        let mut east = f64::MIN;
        for tile in &map.tiles {
            let (x0, x1, z0, z1) = map.tile_bounds(tile);
            north = north.max(x1);
            south = south.min(x0);
            west = west.min(z0);
            east = east.max(z1);
        }
        assert!((north - 499_200.0).abs() < 1.0, "north {north}");
        assert!(south.abs() < 1.0, "south {south}");
        assert!(west < 100.0, "west {west}");
        assert!(east > 499_200.0, "east {east}");
    }

    #[test]
    fn map_photos_are_found_from_the_chosen_folder_or_its_parents() {
        let root = std::env::temp_dir().join(format!("il2mu_photos_{}", std::process::id()));
        let capture = root.join("References").join("MapCapture");
        let tile_set = |dir: &Path| {
            std::fs::create_dir_all(dir.join("tiles")).unwrap();
            std::fs::write(
                dir.join("calibration.json"),
                r#"{"mpp_z": 10.0, "mpp_x": 10.0, "viewport": [0, 0, 100, 100]}"#,
            )
            .unwrap();
            std::fs::write(
                dir.join("tiles").join("index.jsonl"),
                r#"{"file": "r0000_c0000.png", "row": 0, "col": 0, "z_left": 1000.0, "x_top": 2000.0}"#,
            )
            .unwrap();
        };
        tile_set(&capture);
        tile_set(&capture.join("lod0"));
        for chosen in [root.clone(), root.join("References"), capture.clone()] {
            let found = PhotoCheck::find(Some(&chosen));
            assert_eq!(found.close_up.as_deref(), Some(capture.as_path()), "{chosen:?}");
            assert_eq!(
                found.overview,
                Some(capture.join("lod0")),
                "{chosen:?}"
            );
            let map = EditorMap::load_default(Some(&chosen)).expect("close-up set");
            assert_eq!(map.dir, capture);
            assert_eq!(map.tiles.len(), 1);
        }
        // A folder without the set falls through to the default places.
        let empty = root.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert_ne!(
            PhotoCheck::find(Some(&empty)).close_up.as_deref(),
            Some(empty.as_path())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mosaic_json_places_the_image_on_the_square() {
        let text = r#"{"il2_x_north": 499200.0, "il2_z_west": 0.0, "width": 100, "height": 50, "meters_per_pixel_x": 10.0, "meters_per_pixel_z": 20.0}"#;
        let (south, north, west, east) = mosaic_bounds(text).unwrap();
        assert_eq!(
            (south, north, west, east),
            (498_700.0, 499_200.0, 0.0, 2_000.0)
        );
    }

    #[test]
    fn extents_image_covers_the_korea_square() {
        let dir = Path::new("References/MapCapture/lod0");
        if !dir.join("korea_editor_map_extents.png").is_file() {
            return;
        }
        let image = OverviewExtents::from_dir(dir).expect("extents georef");
        assert!(image.path.ends_with("korea_editor_map_extents.png"));
        assert!(
            (image.x_top - 499_200.0).abs() < 1.0,
            "north {}",
            image.x_top
        );
        assert!(image.z_left.abs() < 1.0, "west {}", image.z_left);
        assert!(image.x_bottom < 1.0, "south {}", image.x_bottom);
        assert!(image.z_right > 499_200.0, "east {}", image.z_right);
    }
}
