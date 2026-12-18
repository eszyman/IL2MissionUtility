//! mission.rs — a whole Korea `.mission` (weather, time, briefing, type)
//!
//! Map mode writes a `.Group`. This module wraps that group in the mission
//! file the editor opens: Options (map, season, clock, clouds, precipitation,
//! sea state, mission type) plus the language sidecar for the title and the
//! description. The description is basic HTML (`b`, `i`, `u`, `br`, mono).
//! The first use of a group label
//! keeps its index. A later object that points at the same index gets a
//! copy, because the editor refuses a mission where two objects share a
//! localization index. The title and description are appended after that.
//!
//! Load reads the Options header, the English sidecar, and the embedded
//! group text. The UI parses that group and restores the Map tab. This
//! module describes the sky, writes the file, and reads it back.
//!
//! ## Public API
//! * `MissionKind` / `MissionPackage` / `MissionWork` — the type, and one package for all types
//! * `CloudPreset` / `Precip` / `MissionScene` / `SeasonClimate`
//! * `Briefing` — formatted text, `to_html`, and `insert` for a formatted paste
//! * `fn sample_slice` — west-east Korea heights
//! * `KOREA_HIGHEST_GROUND_M` — highest measured ground, for the altitude scale
//! * `fn render_mission` / `fn stamp_briefing` / `fn uniquify_locale` / `fn describe`
//! * `fn load_utility_mission` / `fn embedded_group` — a file this utility wrote
//! * `fn ndb_chart` — mono NDB table for airfields used in the group
//!
//! ## Used by
//! * ui/mission.rs — the Mission tab and Create Mission

use std::collections::{HashMap, HashSet};

use nom::bytes::complete::{tag, take_while, take_while1};
use nom::character::complete::{char, digit1, multispace0};
use nom::combinator::{map_res, opt, recognize};
use nom::error::{Error, ErrorKind};
use nom::sequence::preceded;
use nom::{Err, IResult, Parser};

use crate::frontlines::Season;
use crate::geo::{self, MAP_MAX, MAP_MIN};
use crate::locale::LocaleTable;
use crate::terrain::HeightStore;

const NEWLINE: &str = "\r\n";
/// Written into `LCAuthor`. Load accepts a mission only when the English
/// sidecar still has this name.
pub const UTILITY_AUTHOR: &str = "IL-2 Mission Utility";

/// Single-player, co-op, or deathmatch. The integer is what `MissionType`
/// stores. A freeflight `_gen.mission` uses a different code; an authored
/// mission uses these (co-op converters write `1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissionKind {
    Single,
    Coop,
    Deathmatch,
}

impl MissionKind {
    pub const ALL: [MissionKind; 3] = [
        MissionKind::Single,
        MissionKind::Coop,
        MissionKind::Deathmatch,
    ];

    pub fn index(self) -> usize {
        match self {
            MissionKind::Single => 0,
            MissionKind::Coop => 1,
            MissionKind::Deathmatch => 2,
        }
    }

    pub fn code(self) -> i32 {
        self.index() as i32
    }

    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            0 => Some(MissionKind::Single),
            1 => Some(MissionKind::Coop),
            2 => Some(MissionKind::Deathmatch),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MissionKind::Single => "Single-player",
            MissionKind::Coop => "Co-op",
            MissionKind::Deathmatch => "Deathmatch",
        }
    }
}

/// Editor cloud configs, in the order the atmosphere list shows them.
/// The folder name is also the `CloudConfig` path under the season word.
const CLOUD_PRESETS: [&str; 50] = [
    "00_clear_00",
    "00_clear_01",
    "00_clear_02",
    "00_clear_03",
    "00_clear_04",
    "00_clear_05",
    "00_clear_06",
    "00_clear_07",
    "00_clear_08",
    "00_clear_09",
    "01_light_00",
    "01_light_01",
    "01_light_02",
    "01_light_03",
    "01_light_04",
    "01_light_05",
    "01_light_06",
    "01_light_07",
    "01_light_08",
    "01_light_09",
    "02_medium_00",
    "02_medium_01",
    "02_medium_02",
    "02_medium_03",
    "02_medium_04",
    "02_medium_05",
    "02_medium_06",
    "02_medium_07",
    "02_medium_08",
    "02_medium_09",
    "03_heavy_00",
    "03_heavy_01",
    "03_heavy_02",
    "03_heavy_03",
    "03_heavy_04",
    "03_heavy_05",
    "03_heavy_06",
    "03_heavy_07",
    "03_heavy_08",
    "03_heavy_09",
    "04_overcast_00",
    "04_overcast_01",
    "04_overcast_02",
    "04_overcast_03",
    "04_overcast_04",
    "04_overcast_05",
    "04_overcast_06",
    "04_overcast_07",
    "04_overcast_08",
    "04_overcast_09",
];

/// One entry from the editor's Clouds and Haze list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudPreset(u8);

impl CloudPreset {
    pub const COUNT: usize = 50;
    /// `01_light_00`, the preset a new package starts on.
    pub const LIGHT: CloudPreset = CloudPreset(10);

    pub fn new(index: u8) -> Self {
        Self(index.min((Self::COUNT - 1) as u8))
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }

    pub fn name(self) -> &'static str {
        CLOUD_PRESETS[self.index()]
    }

    /// Folder under the season word. The editor stores `01_Light_00`, not the
    /// lowercase name shown in the atmosphere list.
    pub fn config_folder(self) -> String {
        let name = self.name();
        let mut parts = name.splitn(3, '_');
        let Some(prefix) = parts.next() else {
            return name.to_string();
        };
        let Some(word) = parts.next() else {
            return name.to_string();
        };
        let Some(suffix) = parts.next() else {
            return name.to_string();
        };
        let word = match word {
            "clear" => "Clear",
            "light" => "Light",
            "medium" => "Medium",
            "heavy" => "Heavy",
            "overcast" => "Overcast",
            other => other,
        };
        format!("{prefix}_{word}_{suffix}")
    }

    /// `01_Light_00` or `01_light_00`, the folder in a `CloudConfig` path.
    pub fn from_folder(folder: &str) -> Option<Self> {
        let folder = folder.to_ascii_lowercase();
        CLOUD_PRESETS
            .iter()
            .position(|name| *name == folder)
            .map(|index| Self(index as u8))
    }

    /// Cloud base the editor filled in for this preset on the captured view.
    pub fn suggested_base_m(self) -> f32 {
        match &self.name()[..2] {
            "00" => 500.0,
            "01" => 700.0,
            "02" => 600.0,
            "03" => 800.0,
            _ => 500.0,
        }
    }

    /// The briefing name for this family. Heavy and overcast are both Overcast.
    pub fn cover_word(self) -> &'static str {
        match &self.name()[..2] {
            "00" => "Clear",
            "01" => "Partly Cloudy",
            "02" => "Mostly Cloudy",
            _ => "Overcast",
        }
    }

    /// `CloudHeight` written for this family. The user does not edit it.
    pub fn file_height_m(self) -> i32 {
        match &self.name()[..2] {
            "00" => 300,
            "01" => 500,
            "02" => 750,
            "03" => 900,
            _ => 400,
        }
    }
}

/// Highest measured ground on the Korea 100 m lattice, meters above the sea.
/// The node is X 457200, Z 346900.
pub const KOREA_HIGHEST_GROUND_M: f32 = 2509.0;

/// `PrecType` in the mission file.
///
/// `References/_gen.Mission` writes `PrecType = 1` with heavy rain.
/// `0` is no rain: none when `PrecLevel` is 0, snow when the level is above 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precip {
    None,
    Rain,
    Snow,
}

impl Precip {
    pub fn label(self) -> &'static str {
        match self {
            Precip::None => "None",
            Precip::Rain => "Rain",
            Precip::Snow => "Snow",
        }
    }

    pub fn code(self) -> i32 {
        match self {
            Precip::Rain => 1,
            Precip::None | Precip::Snow => 0,
        }
    }
}

/// Douglas sea state 0–6, the range the atmosphere dialog edits.
pub fn sea_state_name(state: u32) -> &'static str {
    match state {
        0 => "Calm",
        1 => "Smooth",
        2 => "Slight",
        3 => "Moderate",
        4 => "Rough",
        5 => "Very rough",
        _ => "High",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleBit {
    Bold,
    Italic,
    Underline,
    Mono,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    pub(crate) mono: bool,
}

impl Style {
    fn has(self, bit: StyleBit) -> bool {
        match bit {
            StyleBit::Bold => self.bold,
            StyleBit::Italic => self.italic,
            StyleBit::Underline => self.underline,
            StyleBit::Mono => self.mono,
        }
    }

    fn set(&mut self, bit: StyleBit, on: bool) {
        match bit {
            StyleBit::Bold => self.bold = on,
            StyleBit::Italic => self.italic = on,
            StyleBit::Underline => self.underline = on,
            StyleBit::Mono => self.mono = on,
        }
    }

    pub(crate) fn any(self) -> bool {
        self.bold || self.italic || self.underline || self.mono
    }

    /// The styles both have.
    pub(crate) fn shared(self, other: Style) -> Style {
        Style {
            bold: self.bold && other.bold,
            italic: self.italic && other.italic,
            underline: self.underline && other.underline,
            mono: self.mono && other.mono,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Mark {
    start: usize,
    end: usize,
    style: Style,
}

impl Mark {
    fn same_style(&self, other: &Mark) -> bool {
        self.style == other.style
    }
}

/// One styled piece of briefing text, covering the editor string in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BriefPiece {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub mono: bool,
}

/// One preview line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BriefLine {
    pub pieces: Vec<BriefPiece>,
}

/// Briefing text. The editor shows `text`; Create Mission writes [`Briefing::to_html`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Briefing {
    pub text: String,
    marks: Vec<Mark>,
}

impl Default for Briefing {
    fn default() -> Self {
        Self {
            text: "Primary objective\n\nDescribe the mission.".to_string(),
            marks: Vec::new(),
        }
    }
}

impl Briefing {
    /// Briefing text with no marks.
    pub fn empty() -> Self {
        Self {
            text: String::new(),
            marks: Vec::new(),
        }
    }

    /// Text with a style on each character. A line break carries none.
    pub(crate) fn from_styled_chars(chars: &[(char, Style)]) -> Self {
        let mut out = Self::empty();
        for (ch, style) in chars {
            let start = out.text.len();
            out.text.push(*ch);
            if style.any() && *ch != '\n' {
                out.marks.push(Mark {
                    start,
                    end: out.text.len(),
                    style: *style,
                });
            }
        }
        out.merge_marks();
        out
    }

    pub fn has_style(&self) -> bool {
        !self.marks.is_empty()
    }

    /// The byte range on its own, with its styles.
    pub fn slice(&self, start: usize, end: usize) -> Self {
        let marks = self
            .marks
            .iter()
            .filter(|mark| mark.end > start && mark.start < end)
            .map(|mark| Mark {
                start: mark.start.max(start) - start,
                end: mark.end.min(end) - start,
                style: mark.style,
            })
            .collect();
        Self {
            text: self.text[start..end].to_string(),
            marks,
        }
    }

    /// Replace the byte range with `clip`, which keeps its own styles. Text
    /// around it keeps its styles too.
    pub fn insert(&mut self, start: usize, end: usize, clip: &Briefing) {
        let tail = self.slice(end, self.text.len());
        let mut out = self.slice(0, start);
        for part in [clip, &tail] {
            let at = out.text.len();
            out.text.push_str(&part.text);
            out.marks.extend(part.marks.iter().map(|mark| Mark {
                start: mark.start + at,
                end: mark.end + at,
                style: mark.style,
            }));
        }
        out.merge_marks();
        *self = out;
    }

    /// Turn `bit` on for the byte range, or off when the whole range already has it.
    pub fn toggle(&mut self, start: usize, end: usize, bit: StyleBit) {
        if start >= end || end > self.text.len() {
            return;
        }
        let on = !self.range_has(start, end, bit);
        self.restyle(start, end, |style| style.set(bit, on));
    }

    /// Styled pieces covering `text` exactly, for the entry box.
    pub fn pieces(&self) -> Vec<BriefPiece> {
        let mut cuts = vec![0, self.text.len()];
        for mark in &self.marks {
            cuts.push(mark.start);
            cuts.push(mark.end);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let mut out = Vec::new();
        for pair in cuts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a >= b {
                continue;
            }
            out.push(self.piece(a, b));
        }
        out
    }

    /// Lines as the briefing shows them.
    pub fn preview_lines(&self) -> Vec<BriefLine> {
        let mut out = Vec::new();
        for (a, b) in line_ranges(&self.text) {
            let mut pieces = Vec::new();
            if a < b {
                let mut cuts = vec![a, b];
                for mark in &self.marks {
                    if mark.end > a && mark.start < b {
                        cuts.push(mark.start.max(a));
                        cuts.push(mark.end.min(b));
                    }
                }
                cuts.sort_unstable();
                cuts.dedup();
                for pair in cuts.windows(2) {
                    if pair[0] < pair[1] {
                        pieces.push(self.piece(pair[0], pair[1]));
                    }
                }
            }
            out.push(BriefLine { pieces });
        }
        out
    }

    /// The user's briefing from the description HTML. The weather preamble
    /// is not part of this text. Tags are `b`, `i`, `u`, `br`, and `style` (mono).
    /// A `span` or a list is skipped: the game prints those tags as text.
    pub fn from_html(html: &str) -> Result<Self, String> {
        let mut text = String::new();
        let mut marks = Vec::new();
        let mut style = Style::default();
        let mut mark_at: Option<usize> = None;
        let mut rest = html;
        while !rest.is_empty() {
            if rest.starts_with('<') {
                let (tag, attrs, next) = html_tag(rest)?;
                match tag {
                    "br" => text.push('\n'),
                    "b" | "/b" | "i" | "/i" | "u" | "/u" => {
                        close_mark(&text, &mut marks, &mut mark_at, style);
                        match tag {
                            "b" if !style.bold => style.bold = true,
                            "/b" if style.bold => style.bold = false,
                            "i" if !style.italic => style.italic = true,
                            "/i" if style.italic => style.italic = false,
                            "u" if !style.underline => style.underline = true,
                            "/u" if style.underline => style.underline = false,
                            _ => {
                                return Err(
                                    "The briefing HTML opens or closes a style twice.".into()
                                );
                            }
                        }
                        if style.any() {
                            mark_at = Some(text.len());
                        }
                    }
                    "span" | "/span" | "ul" | "/ul" | "ol" | "/ol" | "/li" => {}
                    "li" => {
                        if !text.is_empty() && !text.ends_with('\n') {
                            close_mark(&text, &mut marks, &mut mark_at, style);
                            text.push('\n');
                            if style.any() {
                                mark_at = Some(text.len());
                            }
                        }
                    }
                    "style" => {
                        if !attrs.contains("Style.RichText.Mono") {
                            return Err(
                                "The briefing has a font this utility does not write.".into()
                            );
                        }
                        if style.mono {
                            return Err("The briefing HTML opens or closes a style twice.".into());
                        }
                        close_mark(&text, &mut marks, &mut mark_at, style);
                        style.mono = true;
                        mark_at = Some(text.len());
                    }
                    "/style" => {
                        if !style.mono {
                            return Err("The briefing HTML opens or closes a style twice.".into());
                        }
                        close_mark(&text, &mut marks, &mut mark_at, style);
                        style.mono = false;
                        if style.any() {
                            mark_at = Some(text.len());
                        }
                    }
                    other => {
                        return Err(format!(
                            "The briefing has a tag this utility does not write: <{other}>."
                        ));
                    }
                }
                rest = next;
                continue;
            }
            if rest.starts_with('&') {
                let (ch, next) = html_entity(rest)?;
                text.push(ch);
                rest = next;
                continue;
            }
            let ch = rest.chars().next().expect("rest is not empty");
            text.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
        if style.any() {
            return Err("The briefing HTML leaves a style open.".into());
        }
        close_mark(&text, &mut marks, &mut mark_at, Style::default());
        let mut briefing = Briefing { text, marks };
        briefing.strip_bullet_prefixes();
        Ok(briefing)
    }

    pub fn to_html(&self) -> String {
        let lines = line_ranges(&self.text);
        let mut out = String::new();
        for (index, (a, b)) in lines.iter().enumerate() {
            if index > 0 {
                out.push_str("<br>");
            }
            let skip = bullet_prefix_len(&self.text[*a..*b]);
            out.push_str(&self.styled_range(*a + skip, *b));
        }
        out
    }

    /// Drop a leading `• ` left by the old list button. The game shows that
    /// character next to a tag it does not understand.
    fn strip_bullet_prefixes(&mut self) {
        let ranges = line_ranges(&self.text);
        let edits: Vec<(usize, usize)> = ranges
            .into_iter()
            .filter_map(|(a, b)| {
                let skip = bullet_prefix_len(&self.text[a..b]);
                if skip == 0 { None } else { Some((a, a + skip)) }
            })
            .collect();
        for (a, b) in edits.into_iter().rev() {
            self.splice(a, b, "");
        }
    }

    /// Keep marks aligned when the text edit replaces `text`.
    pub fn rebase(&mut self, new_text: &str) {
        if new_text == self.text {
            return;
        }
        let old = self.text.clone();
        let mut prefix = old
            .bytes()
            .zip(new_text.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while prefix > 0 && (!old.is_char_boundary(prefix) || !new_text.is_char_boundary(prefix)) {
            prefix -= 1;
        }
        let mut suffix = 0usize;
        let old_b = old.as_bytes();
        let new_b = new_text.as_bytes();
        while suffix < old.len() - prefix
            && suffix < new_text.len() - prefix
            && old_b[old.len() - 1 - suffix] == new_b[new_text.len() - 1 - suffix]
        {
            suffix += 1;
        }
        while suffix > 0
            && (!old.is_char_boundary(old.len() - suffix)
                || !new_text.is_char_boundary(new_text.len() - suffix))
        {
            suffix -= 1;
        }
        let old_end = old.len() - suffix;
        let new_end = new_text.len() - suffix;
        let delta = new_end as isize - old_end as isize;
        let mut kept = Vec::new();
        for mark in &self.marks {
            if mark.end <= prefix {
                kept.push(mark.clone());
            } else if mark.start >= old_end {
                let mut next = mark.clone();
                next.start = shift(mark.start, delta);
                next.end = shift(mark.end, delta);
                kept.push(next);
            } else if mark.start <= prefix && mark.end >= old_end {
                let mut next = mark.clone();
                next.end = shift(mark.end, delta);
                kept.push(next);
            } else if mark.start < prefix && mark.end <= old_end {
                let mut next = mark.clone();
                next.end = prefix;
                if next.start < next.end {
                    kept.push(next);
                }
            } else if mark.start >= prefix && mark.start < old_end && mark.end > old_end {
                let mut next = mark.clone();
                next.start = new_end;
                next.end = shift(mark.end, delta);
                if next.start < next.end {
                    kept.push(next);
                }
            }
        }
        self.text = new_text.to_string();
        self.marks = kept;
        self.merge_marks();
    }

    fn piece(&self, a: usize, b: usize) -> BriefPiece {
        let style = self.style_at(a);
        BriefPiece {
            text: self.text[a..b].to_string(),
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            mono: style.mono,
        }
    }

    fn styled_range(&self, start: usize, end: usize) -> String {
        if start >= end {
            return String::new();
        }
        let mut cuts = vec![start, end];
        for mark in &self.marks {
            if mark.end > start && mark.start < end {
                cuts.push(mark.start.max(start));
                cuts.push(mark.end.min(end));
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        let mut out = String::new();
        for pair in cuts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a >= b {
                continue;
            }
            let piece = html_escape_breaks(&self.text[a..b]);
            if piece.is_empty() {
                continue;
            }
            out.push_str(&wrap_style(&piece, self.style_at(a)));
        }
        out
    }

    fn splice(&mut self, start: usize, end: usize, insert: &str) {
        let mut next = String::new();
        next.push_str(&self.text[..start]);
        next.push_str(insert);
        next.push_str(&self.text[end..]);
        self.rebase(&next);
    }

    fn style_at(&self, at: usize) -> Style {
        self.marks
            .iter()
            .find(|mark| mark.start <= at && at < mark.end)
            .map(|mark| mark.style)
            .unwrap_or_default()
    }

    fn range_has(&self, start: usize, end: usize, bit: StyleBit) -> bool {
        let mut at = start;
        let mut marks: Vec<&Mark> = self
            .marks
            .iter()
            .filter(|mark| mark.end > start && mark.start < end)
            .collect();
        marks.sort_by_key(|mark| mark.start);
        for mark in marks {
            if mark.start > at || !mark.style.has(bit) {
                return false;
            }
            at = at.max(mark.end);
            if at >= end {
                return true;
            }
        }
        false
    }

    fn restyle(&mut self, start: usize, end: usize, edit: impl Fn(&mut Style)) {
        let mut next = Vec::new();
        for mark in self.marks.drain(..) {
            if mark.end <= start || mark.start >= end {
                next.push(mark);
                continue;
            }
            if mark.start < start {
                next.push(Mark {
                    end: start,
                    ..mark.clone()
                });
            }
            if mark.end > end {
                next.push(Mark {
                    start: end,
                    ..mark.clone()
                });
            }
            let a = mark.start.max(start);
            let b = mark.end.min(end);
            if a >= b {
                continue;
            }
            let mut style = mark.style;
            edit(&mut style);
            if style.any() {
                next.push(Mark {
                    start: a,
                    end: b,
                    style,
                });
            }
        }
        let mut gap_style = Style::default();
        edit(&mut gap_style);
        if gap_style.any() {
            let mut covered: Vec<(usize, usize)> = next
                .iter()
                .filter(|mark| mark.end > start && mark.start < end)
                .map(|mark| (mark.start.max(start), mark.end.min(end)))
                .collect();
            covered.sort_unstable();
            let mut at = start;
            let mut gaps = Vec::new();
            for (a, b) in covered {
                if a > at {
                    gaps.push((at, a));
                }
                at = at.max(b);
            }
            if at < end {
                gaps.push((at, end));
            }
            for (a, b) in gaps {
                next.push(Mark {
                    start: a,
                    end: b,
                    style: gap_style,
                });
            }
        }
        self.marks = next;
        self.merge_marks();
    }

    fn merge_marks(&mut self) {
        self.marks
            .retain(|mark| mark.start < mark.end && mark.end <= self.text.len());
        self.marks.sort_by_key(|mark| mark.start);
        let mut merged: Vec<Mark> = Vec::new();
        for mark in self.marks.drain(..) {
            if let Some(prev) = merged.last_mut()
                && prev.end == mark.start
                && prev.same_style(&mark)
            {
                prev.end = mark.end;
            } else {
                merged.push(mark);
            }
        }
        self.marks = merged;
    }
}

fn close_mark(text: &str, marks: &mut Vec<Mark>, mark_at: &mut Option<usize>, style: Style) {
    let Some(start) = mark_at.take() else {
        return;
    };
    if start < text.len() && style.any() {
        marks.push(Mark {
            start,
            end: text.len(),
            style,
        });
    }
}

fn html_tag(input: &str) -> Result<(&str, &str, &str), String> {
    let rest = input
        .strip_prefix('<')
        .ok_or_else(|| "The briefing HTML has an unclosed tag.".to_string())?;
    let end = rest
        .find('>')
        .ok_or_else(|| "The briefing HTML has an unclosed tag.".to_string())?;
    let raw = rest[..end].trim();
    let raw = raw.strip_suffix('/').unwrap_or(raw).trim();
    if raw.is_empty() {
        return Err("The briefing HTML has an empty tag.".into());
    }
    let split = raw.find(char::is_whitespace).unwrap_or(raw.len());
    let name = &raw[..split];
    let attrs = raw[split..].trim();
    Ok((name, attrs, &rest[end + 1..]))
}

fn html_entity(input: &str) -> Result<(char, &str), String> {
    let rest = input
        .strip_prefix('&')
        .ok_or_else(|| "The briefing HTML has an unfinished character code.".to_string())?;
    let end = rest
        .find(';')
        .ok_or_else(|| "The briefing HTML has an unfinished character code.".to_string())?;
    let ch = match &rest[..end] {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        other => {
            return Err(format!(
                "The briefing HTML has an unknown character code: &{other};."
            ));
        }
    };
    Ok((ch, &rest[end + 1..]))
}

fn shift(index: usize, delta: isize) -> usize {
    index.saturating_add_signed(delta)
}

fn html_escape_breaks(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '\n' => out.push_str("<br>"),
            '\r' => {}
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn wrap_style(piece: &str, style: Style) -> String {
    let mut out = piece.to_string();
    if style.bold {
        out = format!("<b>{out}</b>");
    }
    if style.italic {
        out = format!("<i>{out}</i>");
    }
    if style.underline {
        out = format!("<u>{out}</u>");
    }
    if style.mono {
        out = format!("<style style=\"Style.RichText.Mono\">{out}</style>");
    }
    out
}

/// `(start, end)` of each line, not including the newline.
fn line_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (index, ch) in text.char_indices() {
        if ch == '\n' {
            out.push((start, index));
            start = index + ch.len_utf8();
        }
    }
    out.push((start, text.len()));
    out
}

fn bullet_prefix_len(line: &str) -> usize {
    line.strip_prefix("\u{2022} ")
        .map(|rest| line.len() - rest.len())
        .unwrap_or(0)
}

/// One saved mission: title, clock, weather, briefing.
#[derive(Clone, Debug, PartialEq)]
pub struct MissionPackage {
    pub title: String,
    pub hour: u32,
    pub minute: u32,
    pub clouds: CloudPreset,
    /// Cloud base, meters above sea level (`CloudLevel`).
    pub cloud_base_m: f32,
    pub precip: Precip,
    /// 0–10. Zero is written when precipitation is None.
    pub prec_level: u32,
    /// 0–6.
    pub sea_state: u32,
    /// Direction the wind blows from, degrees. Upper layers veer from this.
    pub wind_from_deg: i32,
    /// Surface speed, meters per second. Upper layers add to this, up to 25.
    pub wind_speed_mps: u32,
    pub temperature_c: i32,
    /// Millimeters of mercury, the unit the atmosphere dialog uses.
    pub pressure_mmhg: i32,
    /// 0 is clear air, 1 is the thickest haze. Written with two decimal places.
    pub haze: f32,
    /// Set when the user edits wind, temperature, or pressure.
    /// While this is false, those three follow the Map season.
    pub climate_custom: bool,
    pub briefing: Briefing,
}

impl Default for MissionPackage {
    fn default() -> Self {
        Self {
            title: "Korea".to_string(),
            hour: 8,
            minute: 0,
            clouds: CloudPreset::LIGHT,
            cloud_base_m: CloudPreset::LIGHT.suggested_base_m(),
            precip: Precip::None,
            prec_level: 0,
            sea_state: 2,
            wind_from_deg: 200,
            wind_speed_mps: 5,
            temperature_c: 24,
            pressure_mmhg: 752,
            haze: 0.0,
            climate_custom: false,
            briefing: Briefing::default(),
        }
    }
}

impl MissionPackage {
    pub fn clamp_weather(&mut self) {
        self.cloud_base_m = (self.cloud_base_m / 10.0).round() * 10.0;
        self.cloud_base_m = self.cloud_base_m.clamp(0.0, 8_000.0);
        self.temperature_c = self.temperature_c.clamp(-40, 45);
        self.pressure_mmhg = self.pressure_mmhg.clamp(700, 790);
        self.wind_from_deg = self.wind_from_deg.rem_euclid(360);
        self.wind_speed_mps = self.wind_speed_mps.min(25);
        self.haze = (self.haze * 100.0).round() / 100.0;
        self.haze = self.haze.clamp(0.0, 1.0);
        self.clouds = CloudPreset::new(self.clouds.0);
    }

    /// Put wind direction, speed, temperature, and pressure back on the
    /// season, and keep following it until the user edits one of them.
    pub fn use_typical(&mut self, scene: MissionScene) {
        let climate = scene.typical();
        self.temperature_c = climate.temperature_c;
        self.pressure_mmhg = climate.pressure_mmhg;
        self.wind_from_deg = climate.wind_from_deg;
        self.wind_speed_mps = climate.wind_speed_mps;
        self.climate_custom = false;
    }

    /// Season defaults, unless the user has edited them.
    pub fn follow_season(&mut self, scene: MissionScene) {
        if !self.climate_custom {
            let climate = scene.typical();
            self.temperature_c = climate.temperature_c;
            self.pressure_mmhg = climate.pressure_mmhg;
            self.wind_from_deg = climate.wind_from_deg;
            self.wind_speed_mps = climate.wind_speed_mps;
        }
    }

    pub fn clock(&self) -> String {
        format!("{}:{}:0", self.hour.min(23), self.minute.min(59))
    }
}

/// The mission on screen. The type is only a switch: the title, time,
/// weather, date, and briefing are the same whichever type is chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct MissionWork {
    pub active: MissionKind,
    pub package: MissionPackage,
    /// Byte selection in the briefing, remembered so Bold can use it.
    pub sel: Option<(usize, usize)>,
    /// What was last copied or cut in the briefing, with its styles. The
    /// clipboard only gets the text.
    pub copied: Option<Briefing>,
    /// Day, month, year for the briefing, the season, and the mission file.
    /// None follows the Map strip.
    pub date_override: Option<(u8, u8, u16)>,
    /// The Map strip date the Mission date last followed, day, month, year.
    /// When the strip moves off it, the Mission date follows the strip again.
    pub map_date: Option<(u8, u8, u16)>,
    pub dragging_clouds: bool,
    /// Meters between the pointer and the cloud base when a drag starts.
    pub cloud_grab_m: f32,
}

impl Default for MissionWork {
    fn default() -> Self {
        Self {
            active: MissionKind::Single,
            package: MissionPackage::default(),
            sel: None,
            copied: None,
            date_override: None,
            map_date: None,
            dragging_clouds: false,
            cloud_grab_m: 0.0,
        }
    }
}

/// Season and date of the mission. The landscape prefix is what the
/// mission file loads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissionScene {
    pub season: Season,
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl MissionScene {
    pub fn prefix(self) -> &'static str {
        match self.season {
            Season::EarlySpring | Season::LateSpring => "sp",
            Season::Summer => "su",
            Season::Fall => "au",
            Season::Winter => "wi",
        }
    }

    /// Cloud-config folder. This editor stores every Korea sky under
    /// `summer\`, including a spring landscape. A March mission that loads
    /// (`MiG-15 Orbit`) uses `summer\02_Medium_03\sky.ini`. `spring\` does not.
    pub fn sky_word(self) -> &'static str {
        let _ = self;
        "summer"
    }

    pub fn date(self) -> String {
        format!("{}.{}.{}", self.day, self.month, self.year)
    }

    /// `25 June 1950`. The briefing uses this; the file still stores [`Self::date`].
    pub fn long_date(self) -> String {
        format!("{} {} {}", self.day, month_name(self.month), self.year)
    }

    /// Wind, temperature, and pressure typical of this season on the Korea map.
    /// Winter is the northwest monsoon and a high. Summer is a southerly
    /// monsoon and a lower pressure.
    pub fn typical(self) -> SeasonClimate {
        match self.season {
            Season::Winter => SeasonClimate {
                temperature_c: -8,
                pressure_mmhg: 768,
                wind_from_deg: 330,
                wind_speed_mps: 8,
            },
            Season::EarlySpring => SeasonClimate {
                temperature_c: 6,
                pressure_mmhg: 762,
                wind_from_deg: 320,
                wind_speed_mps: 6,
            },
            Season::LateSpring => SeasonClimate {
                temperature_c: 14,
                pressure_mmhg: 758,
                wind_from_deg: 250,
                wind_speed_mps: 4,
            },
            Season::Summer => SeasonClimate {
                temperature_c: 24,
                pressure_mmhg: 752,
                wind_from_deg: 200,
                wind_speed_mps: 5,
            },
            Season::Fall => SeasonClimate {
                temperature_c: 10,
                pressure_mmhg: 764,
                wind_from_deg: 340,
                wind_speed_mps: 6,
            },
        }
    }
}

/// Wind from, temperature, and pressure for one season.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeasonClimate {
    pub temperature_c: i32,
    pub pressure_mmhg: i32,
    pub wind_from_deg: i32,
    /// Surface wind, meters per second.
    pub wind_speed_mps: u32,
}

/// Heading the wind blows toward. The file stores this; the briefing says
/// the direction it blows from.
pub fn wind_to_deg(from_deg: i32) -> i32 {
    (from_deg + 180).rem_euclid(360)
}

/// Altitude in meters, the direction the wind blows toward, and speed.
/// The file stores the toward-heading. The briefing says where it blows from.
fn wind_rows(package: &MissionPackage) -> [(i32, i32, u32); 5] {
    let speed = package.wind_speed_mps.min(25);
    let to = wind_to_deg(package.wind_from_deg);
    let row = |alt: i32, turn: i32, extra: u32| {
        (alt, (to + turn).rem_euclid(360), (speed + extra).min(25))
    };
    [
        row(0, 0, 0),
        row(500, 10, 2),
        row(1000, 15, 4),
        row(2000, 25, 6),
        row(5000, 30, 8),
    ]
}

fn wind_layers(package: &MissionPackage) -> String {
    let mut out = String::from("  WindLayers");
    out.push_str(NEWLINE);
    out.push_str("  {");
    out.push_str(NEWLINE);
    for (alt, dir, speed) in wind_rows(package) {
        out.push_str(&format!("    {alt} :     {dir} :     {speed};"));
        out.push_str(NEWLINE);
    }
    out.push_str("  }");
    out.push_str(NEWLINE);
    out
}

/// `0` is the word the game writes for `Turbulence = 0`.
fn turbulence_phrase(level: i32) -> &'static str {
    match level {
        ..=0 => "No turbulence",
        1 => "Light turbulence",
        2 => "Moderate turbulence",
        _ => "Severe turbulence",
    }
}

fn precip_phrase(package: &MissionPackage) -> String {
    let level = package.prec_level.min(10);
    let word = match package.precip {
        Precip::None => return "no precipitation".to_string(),
        Precip::Rain => "rain",
        Precip::Snow => "snow",
    };
    if level == 0 {
        return "no precipitation".to_string();
    }
    let weight = if level <= 3 {
        "light "
    } else if level <= 7 {
        ""
    } else {
        "heavy "
    };
    format!("{weight}{word}")
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub fn month_name(month: u8) -> &'static str {
    MONTHS
        .get(month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("June")
}

pub fn days_in_month(month: u8, year: u16) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) => 29,
        2 => 28,
        _ => 30,
    }
}

/// `d.m.yyyy` as stored in Options, or nothing when it is not that form.
pub fn parse_file_date(text: &str) -> Option<(u8, u8, u16)> {
    let mut parts = text.split('.');
    let day: u8 = parts.next()?.parse().ok()?;
    let month: u8 = parts.next()?.parse().ok()?;
    let year: u16 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) {
        return None;
    }
    let max = days_in_month(month, year);
    if !(1..=max).contains(&day) {
        return None;
    }
    Some((day, month, year))
}

/// The weather block, as the player reads it. Labels are drawn underlined.
pub struct WeatherBrief {
    pub date: String,
    pub weather: String,
    pub wind: String,
    /// The words after `Temperature:`.
    pub temperature: String,
    /// Ground wind, then 500, 1000, 2000, and 5000 m.
    pub balloon: Vec<String>,
    pub turbulence: &'static str,
}

struct WeatherParts {
    date: String,
    cover: &'static str,
    base: i32,
    precip: String,
    sea: String,
    from: i32,
    speed: u32,
    temp: i32,
    pressure: i32,
}

fn weather_parts(package: &MissionPackage, scene: &MissionScene) -> WeatherParts {
    WeatherParts {
        date: scene.long_date(),
        cover: package.clouds.cover_word(),
        base: package.cloud_base_m.round().max(0.0) as i32,
        precip: precip_phrase(package),
        sea: sea_state_name(package.sea_state).to_lowercase(),
        from: package.wind_from_deg.rem_euclid(360),
        speed: package.wind_speed_mps.min(25),
        temp: package.temperature_c,
        pressure: package.pressure_mmhg,
    }
}

pub fn weather_brief(package: &MissionPackage, scene: &MissionScene) -> WeatherBrief {
    let w = weather_parts(package, scene);
    WeatherBrief {
        date: w.date,
        weather: format!(
            "{} at {} m, {}, {} sea state",
            w.cover, w.base, w.precip, w.sea
        ),
        wind: format!("Wind at ground level, from {} deg, {}m/s", w.from, w.speed),
        temperature: format!("{} C. Pressure {} mmHg.", w.temp, w.pressure),
        balloon: wind_rows(package)
            .into_iter()
            .map(|(alt, to, speed)| balloon_text(alt, (to + 180).rem_euclid(360), speed))
            .collect(),
        turbulence: turbulence_phrase(0),
    }
}

fn balloon_text(alt: i32, from: i32, speed: u32) -> String {
    let wind = format!("From {from}°, {speed}m/s");
    if alt == 0 {
        format!("Wind at ground level: {wind}")
    } else {
        format!("Wind at {alt} m: {wind}")
    }
}

fn balloon_html(alt: i32, from: i32, speed: u32) -> String {
    let wind = format!("From {from}°, <ms-mph-v>{speed}</ms-mph-v><ms-mph-u/>");
    if alt == 0 {
        format!("Wind at ground level: {wind}")
    } else {
        format!("Wind at <m-ft-v>{alt}</m-ft-v> <m-ft-u/>: {wind}")
    }
}

fn weather_html(package: &MissionPackage, scene: &MissionScene) -> String {
    let w = weather_parts(package, scene);
    let mut out = format!(
        "<u>Date:</u> {date}<br><u>Weather:</u> {cover} at <m-ft-v>{base}</m-ft-v> <m-ft-u/>, {precip}, {sea} sea state<br>Wind at ground level, from {from} deg, <ms-mph-v>{speed}</ms-mph-v><ms-mph-u/><br><u>Temperature:</u> {temp} C. Pressure {pressure} mmHg.<br><br><u>Weather balloon report:</u><br>",
        date = w.date,
        cover = w.cover,
        base = w.base,
        precip = w.precip,
        sea = w.sea,
        from = w.from,
        speed = w.speed,
        temp = w.temp,
        pressure = w.pressure,
    );
    for (alt, to, speed) in wind_rows(package) {
        out.push_str(&balloon_html(alt, (to + 180).rem_euclid(360), speed));
        out.push_str("<br>");
    }
    out.push_str(turbulence_phrase(0));
    out.push_str("<br><br>");
    out
}

/// The date, weather, balloon report, then the user's briefing. One line, HTML.
pub fn describe(package: &MissionPackage, scene: &MissionScene) -> String {
    let mut out = weather_html(package, scene);
    out.push_str(&package.briefing.to_html());
    out
}

/// Description HTML plus the NDB table for airfields named in `group`.
/// The table is not part of the editable briefing.
pub fn with_ndb_chart(html: &str, group: &str) -> String {
    let chart = ndb_chart(group);
    if chart.is_empty() {
        html.to_string()
    } else {
        format!("{html}<br><br>{chart}")
    }
}

/// In-game mono table of NDB idents for airfields whose names appear in the
/// group. Ident codes are Latin. An empty string means none of the chart's
/// fields are in the group.
pub fn ndb_chart(group: &str) -> String {
    ndb_html(&matching_ndb(&group_name_keys(group)))
}

/// Plain chart rows for the preview. `names` are file stems or field names.
/// An empty list means none of the chart's fields were named.
pub fn ndb_lines_for_names(names: &[String]) -> Vec<String> {
    let keys: Vec<String> = names.iter().map(|name| name_key(name)).collect();
    let rows = matching_ndb(&keys);
    if rows.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![ndb_header_line()];
    for row in rows {
        lines.push(ndb_row_line(row));
    }
    lines
}

fn matching_ndb<'a>(keys: &[String]) -> Vec<&'a Ndb> {
    NDB.iter()
        .filter(|row| keys.iter().any(|name| name.contains(row.key)))
        .collect()
}

fn ndb_header_line() -> String {
    "|Airfield          | frq | cn | cd   |ltr1|ltr2|on map|".to_string()
}

fn ndb_row_line(row: &Ndb) -> String {
    format!(
        "|{name:<18}| {frq:<3} | {cn:<2} | {cd:<4} |{ltr1}|{ltr2}| {map} |",
        name = row.name,
        frq = row.frq,
        cn = row.cn,
        cd = row.cd,
        ltr1 = row.ltr1,
        ltr2 = row.ltr2,
        map = row.map,
    )
}

fn ndb_html(rows: &[&Ndb]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let mut out = format!(
        "<u>Airfield NDB List:</u><br><style style=\"Style.RichText.Mono\">{}",
        ndb_header_line()
    );
    for row in rows {
        out.push_str("<br>");
        out.push_str(&ndb_row_line(row));
    }
    out.push_str("</style>");
    out
}

/// `name` is the label in the mono row. `key` is that label with spaces and
/// punctuation removed, for matching `K-14_Kimpo_AF` and `K-47 Chuncheon`.
struct Ndb {
    key: &'static str,
    name: &'static str,
    frq: &'static str,
    cn: &'static str,
    /// Latin ident. Cyrillic pairs from the game chart are transliterated
    /// (ОЖ → OZh, Х → Kh, Я → Ya).
    cd: &'static str,
    ltr1: &'static str,
    ltr2: &'static str,
    map: &'static str,
}

/// Frequencies, channels, Morse, and map squares are the rows the game
/// stores. DPRK idents were Cyrillic there; here they are Latin.
const NDB: &[Ndb] = &[
    Ndb {
        key: "k17ongjin",
        name: "K-17_Ongjin",
        frq: "280",
        cn: "13",
        cd: "OZh",
        ltr1: "--- ",
        ltr2: "...-",
        map: "3312",
    },
    Ndb {
        key: "k19haeju",
        name: "K-19_Haeju",
        frq: "290",
        cn: "14",
        cd: "KhZh",
        ltr1: "....",
        ltr2: "...-",
        map: "3216",
    },
    Ndb {
        key: "k20sinmak",
        name: "K-20_Sinmak",
        frq: "300",
        cn: "15",
        cd: "SKh",
        ltr1: "... ",
        ltr2: "....",
        map: "2720",
    },
    Ndb {
        key: "k21pyonggang",
        name: "K-21_Pyonggang",
        frq: "310",
        cn: "16",
        cd: "PG",
        ltr1: ".--.",
        ltr2: "--. ",
        map: "2729",
    },
    Ndb {
        key: "k22onchon",
        name: "K-22_Onchon",
        frq: "320",
        cn: "17",
        cd: "OKh",
        ltr1: "--- ",
        ltr2: "....",
        map: "2211",
    },
    Ndb {
        key: "k23pyongyang",
        name: "K-23_Pyongyang",
        frq: "330",
        cn: "18",
        cd: "PYa",
        ltr1: ".--.",
        ltr2: ".-.-",
        map: "2015",
    },
    Ndb {
        key: "k24pyongyang",
        name: "K-24_Pyongyang",
        frq: "340",
        cn: "19",
        cd: "PN",
        ltr1: ".--.",
        ltr2: "-.  ",
        map: "2116",
    },
    Ndb {
        key: "k25wonsan",
        name: "K-25_Wonsan",
        frq: "350",
        cn: "20",
        cd: "VS",
        ltr1: ".-- ",
        ltr2: "... ",
        map: "1930",
    },
    Ndb {
        key: "k26sondok",
        name: "K-26_Sondok",
        frq: "360",
        cn: "21",
        cd: "SD",
        ltr1: "... ",
        ltr2: "-.. ",
        map: "1230",
    },
    Ndb {
        key: "k27yonpo",
        name: "K-27_Yonpo",
        frq: "370",
        cn: "22",
        cd: "YP",
        ltr1: ".---",
        ltr2: ".--.",
        map: "1231",
    },
    Ndb {
        key: "k28hamhungwest",
        name: "K-28_Hamhung West",
        frq: "380",
        cn: "23",
        cd: "KhKh",
        ltr1: "....",
        ltr2: "....",
        map: "1030",
    },
    Ndb {
        key: "k29sinanju",
        name: "K-29_Sinanju",
        frq: "390",
        cn: "24",
        cd: "SN",
        ltr1: "... ",
        ltr2: "-.  ",
        map: "1311",
    },
    Ndb {
        key: "k30sinuiju",
        name: "K-30_Sinuiju",
        frq: "400",
        cn: "25",
        cd: "SY",
        ltr1: "... ",
        ltr2: "-.--",
        map: "0904",
    },
    Ndb {
        key: "antung",
        name: "Antung",
        frq: "500",
        cn: "35",
        cd: "AN",
        ltr1: ".-  ",
        ltr2: "-.  ",
        map: "0903",
    },
    Ndb {
        key: "tatungkao",
        name: "Tatung-kao",
        frq: "510",
        cn: "36",
        cd: "MU",
        ltr1: "--  ",
        ltr2: "..- ",
        map: "1002",
    },
    Ndb {
        key: "dapu",
        name: "Dapu",
        frq: "520",
        cn: "37",
        cd: "DP",
        ltr1: "-.. ",
        ltr2: ".--.",
        map: "0402",
    },
    Ndb {
        key: "kuandian",
        name: "Kuandian",
        frq: "530",
        cn: "38",
        cd: "KD",
        ltr1: "-.- ",
        ltr2: "-.. ",
        map: "0206",
    },
    Ndb {
        key: "uiju",
        name: "Uiju",
        frq: "540",
        cn: "39",
        cd: "YD",
        ltr1: "-.--",
        ltr2: "-.. ",
        map: "0805",
    },
    Ndb {
        key: "sariwon",
        name: "Sariwon",
        frq: "550",
        cn: "40",
        cd: "SV",
        ltr1: "... ",
        ltr2: ".-- ",
        map: "2526",
    },
    Ndb {
        key: "iwon",
        name: "Iwon",
        frq: "560",
        cn: "41",
        cd: "IV",
        ltr1: "..  ",
        ltr2: ".-- ",
        map: "0540",
    },
    Ndb {
        key: "kangwon",
        name: "Kangwon",
        frq: "570",
        cn: "42",
        cd: "KV",
        ltr1: "-.- ",
        ltr2: ".-- ",
        map: "2532",
    },
    Ndb {
        key: "k55osan",
        name: "K-55_Osan",
        frq: "200",
        cn: "05",
        cd: "OS",
        ltr1: "--- ",
        ltr2: "... ",
        map: "4227",
    },
    Ndb {
        key: "k54chodo",
        name: "K-54_Cho-do",
        frq: "210",
        cn: "06",
        cd: "CD",
        ltr1: "-.-.",
        ltr2: "-.. ",
        map: "2607",
    },
    Ndb {
        key: "k53paengyongdo",
        name: "K-53_Paengyong-do",
        frq: "220",
        cn: "07",
        cd: "PD",
        ltr1: ".--.",
        ltr2: "-.. ",
        map: "3206",
    },
    Ndb {
        key: "k6pyongtaek",
        name: "K-6_Pyongtaek",
        frq: "230",
        cn: "08",
        cd: "PT",
        ltr1: ".--.",
        ltr2: "-   ",
        map: "4427",
    },
    Ndb {
        key: "k13suwon",
        name: "K-13_Suwon",
        frq: "240",
        cn: "09",
        cd: "SU",
        ltr1: "... ",
        ltr2: "..- ",
        map: "4026",
    },
    Ndb {
        key: "k14kimpo",
        name: "K-14_Kimpo",
        frq: "250",
        cn: "10",
        cd: "KP",
        ltr1: "-.- ",
        ltr2: ".--.",
        map: "3724",
    },
    Ndb {
        key: "k16seoul",
        name: "K-16_Seoul",
        frq: "260",
        cn: "11",
        cd: "SL",
        ltr1: "... ",
        ltr2: ".-..",
        map: "3726",
    },
    Ndb {
        key: "k18gangneung",
        name: "K-18_Gangneung",
        frq: "270",
        cn: "12",
        cd: "KN",
        ltr1: "-.- ",
        ltr2: "-.  ",
        map: "3443",
    },
    Ndb {
        key: "k41chungju",
        name: "K-41_Chungju",
        frq: "410",
        cn: "26",
        cd: "CG",
        ltr1: "-.-.",
        ltr2: "--. ",
        map: "4334",
    },
    Ndb {
        key: "k44changhowonni",
        name: "K-44_Changhowon-ni",
        frq: "420",
        cn: "27",
        cd: "CW",
        ltr1: "-.-.",
        ltr2: ".-- ",
        map: "4132",
    },
    Ndb {
        key: "k45yoju",
        name: "K-45_Yoju",
        frq: "430",
        cn: "28",
        cd: "YJ",
        ltr1: "-.--",
        ltr2: ".---",
        map: "4033",
    },
    Ndb {
        key: "k46hoengsong",
        name: "K-46_Hoengsong",
        frq: "440",
        cn: "29",
        cd: "HS",
        ltr1: "....",
        ltr2: "... ",
        map: "3835",
    },
    Ndb {
        key: "k47chuncheon",
        name: "K-47 Chuncheon",
        frq: "450",
        cn: "30",
        cd: "CH",
        ltr1: "-.-.",
        ltr2: "....",
        map: "3333",
    },
    Ndb {
        key: "k49yangsuri",
        name: "K-49_Yangsu-ri",
        frq: "460",
        cn: "31",
        cd: "YS",
        ltr1: "-.--",
        ltr2: "... ",
        map: "3729",
    },
    Ndb {
        key: "k50sokchori",
        name: "K-50_Sokcho-ri",
        frq: "470",
        cn: "32",
        cd: "SK",
        ltr1: "... ",
        ltr2: "-.- ",
        map: "3040",
    },
    Ndb {
        key: "k51inje",
        name: "K-51_Inje",
        frq: "480",
        cn: "33",
        cd: "IJ",
        ltr1: "..  ",
        ltr2: ".---",
        map: "3236",
    },
    Ndb {
        key: "k52yanggu",
        name: "K-52_Yanggu",
        frq: "490",
        cn: "34",
        cd: "YG",
        ltr1: "-.--",
        ltr2: "--. ",
        map: "3135",
    },
];

fn group_name_keys(group: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = group;
    while let Some(index) = rest.find("Name = \"") {
        rest = &rest[index + "Name = \"".len()..];
        let Some(end) = rest.find('"') else {
            break;
        };
        names.push(name_key(&rest[..end]));
        rest = &rest[end..];
    }
    names
}

fn name_key(name: &str) -> String {
    name.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

fn strip_ndb_chart(html: &str) -> &str {
    // The chart is the mono block that starts with the airfield header.
    // A mono span in the briefing does not. The label above it is not mono.
    let marker = "<style style=\"Style.RichText.Mono\">|Airfield";
    let Some(index) = html.find(marker) else {
        return html;
    };
    let mut cut = index;
    let label = "<u>Airfield NDB List:</u><br>";
    if html[..cut].ends_with(label) {
        cut -= label.len();
    }
    if html[..cut].ends_with("<br><br>") {
        cut -= "<br><br>".len();
    }
    &html[..cut]
}

/// Append title, description, and author past any group labels. Returns the
/// three LC indexes written into Options.
pub fn stamp_briefing(
    tables: &mut HashMap<String, LocaleTable>,
    title: &str,
    html: &str,
) -> (i32, i32, i32) {
    let title = one_line(title);
    let html = one_line(html);
    let author = UTILITY_AUTHOR;
    let max = tables
        .values()
        .filter_map(LocaleTable::max_id)
        .max()
        .unwrap_or(-1);
    let name_id = max + 1;
    let desc_id = max + 2;
    let author_id = max + 3;
    let eng = tables.entry("eng".to_string()).or_default();
    eng.insert(name_id, title.clone());
    eng.insert(desc_id, html.clone());
    eng.insert(author_id, author);
    let keys: Vec<String> = tables.keys().cloned().collect();
    for key in keys {
        if key == "eng" {
            continue;
        }
        let table = tables.get_mut(&key).expect("key just listed");
        table.insert(name_id, title.clone());
        table.insert(desc_id, html.clone());
        table.insert(author_id, author);
    }
    (name_id, desc_id, author_id)
}

/// The editor stops on "Found multiple objects pointing to the same
/// localization index". Index 0 means no string and stays shared. Every
/// later `LCName`, `LCDesc`, `LCAuthor`, or `LCText` that repeats an index gets a new
/// index and a copy of the string in each language table.
pub fn uniquify_locale(group_body: &str, tables: &mut HashMap<String, LocaleTable>) -> String {
    let mut seen = HashSet::new();
    let mut next = tables
        .values()
        .filter_map(LocaleTable::max_id)
        .max()
        .unwrap_or(-1);
    let mut out = String::with_capacity(group_body.len());
    for line in group_body.split_inclusive('\n') {
        let Some(id) = locale_assignment(line) else {
            out.push_str(line);
            continue;
        };
        if id <= 0 || seen.insert(id) {
            out.push_str(line);
            continue;
        }
        next += 1;
        copy_locale(tables, id, next);
        out.push_str(&line.replacen(&format!("= {id};"), &format!("= {next};"), 1));
    }
    out
}

fn locale_assignment(line: &str) -> Option<i32> {
    let trimmed = line.trim();
    let rest = trimmed
        .strip_prefix("LCName = ")
        .or_else(|| trimmed.strip_prefix("LCDesc = "))
        .or_else(|| trimmed.strip_prefix("LCAuthor = "))
        .or_else(|| trimmed.strip_prefix("LCText = "))?;
    rest.trim_end_matches(['\r', '\n'])
        .strip_suffix(';')?
        .trim()
        .parse()
        .ok()
}

fn copy_locale(tables: &mut HashMap<String, LocaleTable>, from: i32, to: i32) {
    let fallback = tables
        .get("eng")
        .and_then(|table| table.get(from))
        .unwrap_or("")
        .to_string();
    let keys: Vec<String> = tables.keys().cloned().collect();
    for key in keys {
        let text = tables
            .get(&key)
            .and_then(|table| table.get(from))
            .map(str::to_string)
            .unwrap_or_else(|| fallback.clone());
        tables
            .get_mut(&key)
            .expect("key just listed")
            .insert(to, text);
    }
}

fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], "")
}

/// The `.mission` text. `group_body` is the serialized base map after
/// duplicate localization indexes have been split.
pub fn render_mission(
    kind: MissionKind,
    package: &MissionPackage,
    scene: &MissionScene,
    name_id: i32,
    desc_id: i32,
    author_id: i32,
    group_body: &str,
) -> String {
    let prefix = scene.prefix();
    let sky = scene.sky_word();
    let base = package.cloud_base_m.round().max(0.0) as i32;
    let thick = package.clouds.file_height_m();
    let prec_level = if package.precip == Precip::None {
        0
    } else {
        package.prec_level.min(10)
    };
    let mut out = String::new();
    out.push_str("# Mission File Version = 1.0;");
    out.push_str(NEWLINE);
    out.push_str(NEWLINE);
    out.push_str("Options");
    out.push_str(NEWLINE);
    out.push('{');
    out.push_str(NEWLINE);
    for line in [
        format!("  LCName = {name_id};"),
        format!("  LCDesc = {desc_id};"),
        format!("  LCAuthor = {author_id};"),
        "  PlayerConfig = \"\";".to_string(),
        format!("  Time = {};", package.clock()),
        format!("  Date = {};", scene.date()),
        format!("  HMap = \"graphics/landscape_korea_{prefix}/height.hini\";"),
        format!("  Textures = \"graphics\\LANDSCAPE_Korea_{prefix}\\textures.tini\";"),
        format!("  Forests = \"graphics\\LANDSCAPE_Korea_{prefix}\\trees\\woods.wds\";"),
        "  Layers = \"\";".to_string(),
        format!("  GuiMap = \"landscape_korea_{prefix}\";"),
        format!("  SeasonPrefix = \"{prefix}\";"),
        format!("  MissionType = {};", kind.code()),
        "  AqmId = 0;".to_string(),
        format!("  CloudLevel = {base};"),
        format!("  CloudHeight = {thick};"),
        format!("  PrecLevel = {prec_level};"),
        format!("  PrecType = {};", package.precip.code()),
        format!(
            "  CloudConfig = \"{sky}\\{}\\sky.ini\";",
            package.clouds.config_folder()
        ),
        format!("  SeaState = {};", package.sea_state.min(6)),
        "  Turbulence = 0;".to_string(),
        "  TempPressLevel = 0;".to_string(),
        format!("  Temperature = {};", package.temperature_c),
        format!("  Pressure = {};", package.pressure_mmhg),
        format!("  Haze = {:.2};", package.haze),
        "  LayerFog = 0;".to_string(),
        "  CloudsShift = 0;".to_string(),
    ] {
        out.push_str(&line);
        out.push_str(NEWLINE);
    }
    out.push_str(&wind_layers(package));
    out.push_str("  Countries");
    out.push_str(NEWLINE);
    out.push_str("  {");
    out.push_str(NEWLINE);
    for line in [
        "    0 : 0;",
        "    501 : 1;",
        "    502 : 1;",
        "    503 : 1;",
        "    601 : 2;",
    ] {
        out.push_str(line);
        out.push_str(NEWLINE);
    }
    out.push_str("  }");
    out.push_str(NEWLINE);
    out.push('}');
    out.push_str(NEWLINE);
    out.push_str(NEWLINE);
    out.push_str(group_body);
    if !out.ends_with(NEWLINE) {
        out.push_str(NEWLINE);
    }
    // The editor stops reading without this trailer. Working missions end
    // with a blank line, then `# end of file` and no further newline.
    out.push_str(NEWLINE);
    out.push_str(NEWLINE);
    out.push_str("# end of file");
    out
}

/// A mission this utility wrote, restored to the package the Mission tab edits.
/// The date is reported so the Map strip can follow it. The group after
/// Options is [`embedded_group`].
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedMission {
    pub kind: MissionKind,
    pub package: MissionPackage,
    /// `d.m.yyyy`, as stored in Options.
    pub date: String,
}

/// Read Options and the English sidecar. A file whose author is not
/// [`UTILITY_AUTHOR`] is refused.
pub fn load_utility_mission(text: &str, english: &LocaleTable) -> Result<LoadedMission, String> {
    let fields = match options_header(text) {
        Ok((_, fields)) => fields,
        Err(_) => {
            return Err("This file does not have the mission header the utility writes.".into());
        }
    };
    let author_id = fields.integer("LCAuthor")?;
    let author = english.get(author_id).unwrap_or("");
    if author != UTILITY_AUTHOR {
        return Err(
            "This mission was not written by the utility. Loading other missions is not supported yet."
                .into(),
        );
    }
    let kind = fields
        .integer("MissionType")
        .ok()
        .and_then(MissionKind::from_code)
        .ok_or_else(|| "This mission type is not one the utility writes.".to_string())?;
    let title = one_line(english.get(fields.integer("LCName")?).unwrap_or(""));
    if title.is_empty() {
        return Err("This mission has no title.".into());
    }
    let desc = english.get(fields.integer("LCDesc")?).unwrap_or("");
    let (hour, minute) = clock_hm(fields.text("Time")?)?;
    let clouds = cloud_from_config(fields.text("CloudConfig")?)?;
    let (wind_to, speed) = fields.surface_wind()?;
    let prec_level = fields.integer("PrecLevel")?.max(0) as u32;
    let prec_type = fields.integer("PrecType")?;
    let precip = if prec_level == 0 {
        Precip::None
    } else if prec_type == 0 {
        Precip::Snow
    } else {
        Precip::Rain
    };
    let date = fields.text("Date")?.to_string();
    let (day, month, year) = parse_file_date(&date)
        .ok_or_else(|| "The mission date is not one this utility writes.".to_string())?;
    let mut package = MissionPackage {
        title,
        ..Default::default()
    };
    package.hour = hour;
    package.minute = minute;
    package.clouds = clouds;
    package.cloud_base_m = fields.integer("CloudLevel")? as f32;
    package.precip = precip;
    package.prec_level = if precip == Precip::None {
        0
    } else {
        prec_level
    };
    package.sea_state = fields.integer("SeaState")?.max(0) as u32;
    package.wind_from_deg = (wind_to + 180).rem_euclid(360);
    package.wind_speed_mps = speed.max(0) as u32;
    package.temperature_c = fields.integer("Temperature")?;
    package.pressure_mmhg = fields.integer("Pressure")?;
    package.haze = fields.number("Haze")? as f32;
    package.climate_custom = true;
    package.clamp_weather();
    let scene = MissionScene {
        season: Season::Summer,
        year,
        month,
        day,
    };
    let weather = weather_html(&package, &scene);
    let user_html = if let Some(rest) = desc.strip_prefix(&weather) {
        rest
    } else {
        desc.split_once("mmHg.<br><br>")
            .map(|(_, rest)| rest)
            .ok_or_else(|| "The description is not a briefing this utility wrote.".to_string())?
    };
    package.briefing = Briefing::from_html(strip_ndb_chart(user_html))?;
    Ok(LoadedMission {
        kind,
        package,
        date,
    })
}

/// The base-map group written after Options, without the `# end of file` trailer.
pub fn embedded_group(text: &str) -> Result<&str, String> {
    let rest = match options_header(text) {
        Ok((rest, _)) => rest,
        Err(_) => {
            return Err("This file does not have the mission header the utility writes.".into());
        }
    };
    let rest = rest.trim();
    let body = rest
        .strip_suffix("# end of file")
        .map(str::trim_end)
        .unwrap_or(rest);
    if body.is_empty() {
        return Err("This mission has no group after the header.".into());
    }
    Ok(body)
}

struct OptionFields {
    values: HashMap<String, String>,
    wind: Vec<(i32, i32, i32)>,
}

impl OptionFields {
    fn text(&self, key: &str) -> Result<&str, String> {
        self.values
            .get(key)
            .map(String::as_str)
            .ok_or_else(|| format!("The mission header is missing {key}."))
    }

    fn integer(&self, key: &str) -> Result<i32, String> {
        self.text(key)?
            .parse()
            .map_err(|_| format!("The mission header has a {key} this utility does not write."))
    }

    fn number(&self, key: &str) -> Result<f64, String> {
        self.text(key)?
            .parse()
            .map_err(|_| format!("The mission header has a {key} this utility does not write."))
    }

    fn surface_wind(&self) -> Result<(i32, i32), String> {
        self.wind
            .iter()
            .find(|(alt, _, _)| *alt == 0)
            .map(|(_, dir, speed)| (*dir, *speed))
            .ok_or_else(|| "The mission header is missing the surface wind.".to_string())
    }
}

fn options_header(input: &str) -> IResult<&str, OptionFields> {
    let (input, _) = tag("# Mission File Version = 1.0;").parse(input)?;
    let (input, _) = multispace0(input)?;
    let (input, _) = tag("Options").parse(input)?;
    let (input, _) = multispace0(input)?;
    let (input, _) = char('{').parse(input)?;
    let (input, _) = multispace0(input)?;
    let mut values = HashMap::new();
    let mut wind = Vec::new();
    let mut rest = input;
    loop {
        rest = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        if rest.starts_with('}') {
            rest = &rest[1..];
            break;
        }
        if rest.is_empty() {
            return Err(Err::Error(Error::new(rest, ErrorKind::Eof)));
        }
        if let Ok((next, rows)) = wind_block(rest) {
            wind = rows;
            rest = next;
            continue;
        }
        if let Ok((next, ())) = named_block(rest) {
            rest = next;
            continue;
        }
        let (next, (key, value)) = field(rest)?;
        values.insert(key, value);
        rest = next;
    }
    Ok((rest, OptionFields { values, wind }))
}

fn field(input: &str) -> IResult<&str, (String, String)> {
    let (input, key) = ident(input)?;
    let (input, _) = multispace0(input)?;
    let (input, _) = char('=').parse(input)?;
    let (input, _) = multispace0(input)?;
    let (input, value) = alt_value(input)?;
    let (input, _) = multispace0(input)?;
    let (input, _) = char(';').parse(input)?;
    Ok((input, (key, value)))
}

fn alt_value(input: &str) -> IResult<&str, String> {
    if input.starts_with('"') {
        let (input, inner) = quoted(input)?;
        return Ok((input, inner));
    }
    let (input, raw) = take_while(|c: char| c != ';' && c != '\n' && c != '\r').parse(input)?;
    Ok((input, raw.trim().to_string()))
}

fn quoted(input: &str) -> IResult<&str, String> {
    let (input, _) = char('"').parse(input)?;
    let (input, inner) = take_while(|c: char| c != '"').parse(input)?;
    let (input, _) = char('"').parse(input)?;
    Ok((input, inner.replace("\"\"", "\"")))
}

fn ident(input: &str) -> IResult<&str, String> {
    recognize(preceded(
        take_while1(|c: char| c.is_ascii_alphabetic() || c == '_'),
        take_while(|c: char| c.is_ascii_alphanumeric() || c == '_'),
    ))
    .parse(input)
    .map(|(rest, name)| (rest, name.to_string()))
}

fn wind_block(input: &str) -> IResult<&str, Vec<(i32, i32, i32)>> {
    let (input, _) = tag("WindLayers").parse(input)?;
    let (input, _) = multispace0(input)?;
    let (input, _) = char('{').parse(input)?;
    let (input, _) = multispace0(input)?;
    let mut rows = Vec::new();
    let mut rest = input;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        rest = trimmed;
        if rest.starts_with('}') {
            rest = &rest[1..];
            break;
        }
        let (next, row) = wind_row(rest)?;
        rows.push(row);
        rest = next;
    }
    Ok((rest, rows))
}

fn wind_row(input: &str) -> IResult<&str, (i32, i32, i32)> {
    let (input, alt) = signed(input)?;
    let (input, _) = (multispace0, char(':'), multispace0).parse(input)?;
    let (input, dir) = signed(input)?;
    let (input, _) = (multispace0, char(':'), multispace0).parse(input)?;
    let (input, speed) = signed(input)?;
    let (input, _) = multispace0(input)?;
    let (input, _) = char(';').parse(input)?;
    Ok((input, (alt, dir, speed)))
}

fn named_block(input: &str) -> IResult<&str, ()> {
    let (input, _) = ident(input)?;
    let (input, _) = multispace0(input)?;
    let (input, _) = char('{').parse(input)?;
    let mut depth = 1;
    let mut end = None;
    for (index, ch) in input.char_indices() {
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth -= 1;
            if depth == 0 {
                end = Some(index);
                break;
            }
        }
    }
    let Some(end) = end else {
        return Err(Err::Error(Error::new(input, ErrorKind::Eof)));
    };
    Ok((&input[end + 1..], ()))
}

fn signed(input: &str) -> IResult<&str, i32> {
    map_res(recognize((opt(char('-')), digit1)), |s: &str| {
        s.parse::<i32>()
    })
    .parse(input)
}

fn clock_hm(text: &str) -> Result<(u32, u32), String> {
    let mut parts = text.split(':');
    let hour = parts
        .next()
        .and_then(|part| part.parse().ok())
        .ok_or_else(|| "The mission clock is not one the utility writes.".to_string())?;
    let minute = parts
        .next()
        .and_then(|part| part.parse().ok())
        .ok_or_else(|| "The mission clock is not one the utility writes.".to_string())?;
    Ok((hour, minute))
}

fn cloud_from_config(path: &str) -> Result<CloudPreset, String> {
    let folder = path
        .rsplit(['\\', '/'])
        .nth(1)
        .ok_or_else(|| "The cloud path is not one the utility writes.".to_string())?;
    CloudPreset::from_folder(folder)
        .ok_or_else(|| format!("The cloud type {folder} is not in the utility's list."))
}

/// Safe file stem from the mission title.
pub fn file_stem(title: &str) -> String {
    let mut out = String::new();
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if ch.is_whitespace() && !out.ends_with('_') {
            out.push('_');
        }
        if out.len() >= 80 {
            break;
        }
    }
    let out = out.trim_matches('_');
    if out.is_empty() {
        "Mission".to_string()
    } else {
        out.to_string()
    }
}

/// A named summit. Tests check these against the height store. The Mission
/// page uses `KOREA_HIGHEST_GROUND_M` instead of drawing this cut.
#[allow(dead_code)]
struct Summit {
    name: &'static str,
    lat: f64,
    lon: f64,
}

#[allow(dead_code)]
const SUMMITS: &[Summit] = &[
    Summit {
        name: "Seoraksan",
        lat: 38.1193,
        lon: 128.4652,
    },
    Summit {
        name: "Kumgangsan",
        lat: 38.6567,
        lon: 128.1039,
    },
    Summit {
        name: "Odaesan",
        lat: 37.798,
        lon: 128.543,
    },
    Summit {
        name: "Myohyangsan",
        lat: 40.018,
        lon: 126.333,
    },
    Summit {
        name: "Taebaeksan",
        lat: 37.095,
        lon: 128.915,
    },
];

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub struct SliceSample {
    pub z: f64,
    pub y: f64,
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub struct SummitMark {
    pub name: &'static str,
    pub z: f64,
    pub y: f64,
}

/// West-east heights at one northing. `peak_y` is the highest sample.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainSlice {
    pub northing_m: f64,
    pub samples: Vec<SliceSample>,
    pub peak_z: f64,
    pub peak_y: f64,
    pub marks: Vec<SummitMark>,
}

#[allow(dead_code)]
const SLICE_STEP_M: f64 = 2_000.0;
/// A named summit is drawn when the cut passes within this of its northing.
#[allow(dead_code)]
const SUMMIT_NEAR_M: f64 = 30_000.0;

/// Sample the height store from the Yellow Sea to the East Sea.
#[allow(dead_code)]
pub fn sample_slice(store: &HeightStore, northing_m: f64) -> TerrainSlice {
    let x = northing_m.clamp(MAP_MIN, MAP_MAX);
    let mut samples = Vec::new();
    let mut z = MAP_MIN;
    let mut peak_z = 0.0;
    let mut peak_y = 0.0;
    while z <= MAP_MAX + 0.5 {
        let y = store.height_at(x, z).unwrap_or(0.0).max(0.0);
        if y >= peak_y {
            peak_y = y;
            peak_z = z;
        }
        samples.push(SliceSample { z, y });
        z += SLICE_STEP_M;
    }
    let mut marks = Vec::new();
    for summit in SUMMITS {
        let (sx, sz) = geo::latlon_to_xz(summit.lat, summit.lon);
        if !geo::on_map(sx, sz) || (sx - x).abs() > SUMMIT_NEAR_M {
            continue;
        }
        let Some(y) = store.height_at(sx, sz) else {
            continue;
        };
        marks.push(SummitMark {
            name: summit.name,
            z: sz,
            y: y.max(0.0),
        });
    }
    TerrainSlice {
        northing_m: x,
        samples,
        peak_z,
        peak_y,
        marks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::{HeightStore, KOREA_MAP_ID};

    fn scene() -> MissionScene {
        MissionScene {
            season: Season::Summer,
            year: 1952,
            month: 6,
            day: 8,
        }
    }

    #[test]
    fn briefing_html_is_basic_and_one_line() {
        let mut briefing = Briefing {
            text: "Hold <the> line\nat dawn".to_string(),
            marks: Vec::new(),
        };
        let hold = "Hold ".len();
        briefing.toggle(0, hold - 1, StyleBit::Bold);
        briefing.toggle(hold, hold + "<the>".len(), StyleBit::Italic);
        let html = briefing.to_html();
        assert!(html.starts_with("<b>Hold</b>"), "{html}");
        assert!(html.contains("<i>&lt;the&gt;</i>"), "{html}");
        assert!(html.contains("<br>"), "{html}");
        assert!(!html.contains('\n'), "{html}");
        briefing.toggle(0, hold - 1, StyleBit::Bold);
        assert!(
            !briefing.to_html().contains("<b>"),
            "{}",
            briefing.to_html()
        );
    }

    #[test]
    fn typing_inside_a_mark_keeps_the_style() {
        let mut briefing = Briefing {
            text: "abcd".to_string(),
            marks: Vec::new(),
        };
        briefing.toggle(0, 4, StyleBit::Underline);
        briefing.rebase("abXcd");
        assert_eq!(briefing.to_html(), "<u>abXcd</u>");
    }

    #[test]
    fn rain_matches_the_harvested_freeflight() {
        assert_eq!(Precip::None.code(), 0);
        assert_eq!(Precip::Rain.code(), 1);
        assert_eq!(Precip::Snow.code(), 0);
        let mut rain = MissionPackage {
            precip: Precip::Rain,
            ..Default::default()
        };
        rain.prec_level = 8;
        let text = render_mission(MissionKind::Single, &rain, &scene(), 0, 1, 2, "");
        assert!(text.contains("PrecType = 1;"), "{text}");
        assert!(text.contains("PrecLevel = 8;"), "{text}");
        assert_eq!(MissionKind::Single.code(), 0);
        assert_eq!(MissionKind::Coop.code(), 1);
        assert_eq!(MissionKind::Deathmatch.code(), 2);
    }

    #[test]
    fn mission_file_carries_korea_weather_and_the_group() {
        let package = MissionPackage::default();
        let body = "Group\r\n{\r\n}\r\n";
        let text = render_mission(MissionKind::Coop, &package, &scene(), 0, 1, 2, body);
        assert!(text.starts_with("# Mission File Version = 1.0;\r\n"));
        assert!(text.contains("MissionType = 1;"));
        assert!(text.contains("SeasonPrefix = \"su\";"));
        assert!(text.contains("GuiMap = \"landscape_korea_su\";"));
        assert!(text.contains("HMap = \"graphics/landscape_korea_su/height.hini\";"));
        assert!(text.contains("CloudConfig = \"summer\\01_Light_00\\sky.ini\";"));
        assert!(text.contains("CloudLevel = 700;"));
        assert!(text.contains("CloudHeight = 500;"));
        assert!(text.contains("Pressure = 752;"));
        assert!(text.contains("0 :     20 :     5;"));
        assert!(text.contains("Time = 8:0:0;"));
        assert!(text.contains("Date = 8.6.1952;"));
        assert!(text.contains("SeaState = 2;"));
        assert!(text.contains("PrecLevel = 0;"));
        assert!(text.contains("PrecType = 0;"));
        assert!(text.contains("Haze = 0.00;"));
        assert!(text.contains("Turbulence = 0;"));
        assert!(text.contains("501 : 1;"));
        assert!(text.contains("601 : 2;"));
        assert!(text.contains("Temperature = 24;"));
        assert!(text.contains(body));
        assert!(text.ends_with("\r\n\r\n# end of file"));
        assert!(!text.contains('\n') || text.contains("\r\n"));
    }

    #[test]
    fn description_is_html_and_does_not_clobber_group_labels() {
        let package = MissionPackage::default();
        let html = describe(&package, &scene());
        assert!(
            html.contains("<u>Date:</u> 8 June 1952<br><u>Weather:</u> Partly Cloudy at "),
            "{html}"
        );
        assert!(html.contains("slight sea state"), "{html}");
        assert!(
            html.contains("Wind at ground level, from 200 deg, <ms-mph-v>5</ms-mph-v><ms-mph-u/>"),
            "{html}"
        );
        assert!(!html.contains("sea state slight"), "{html}");
        assert!(!html.contains("<ul"), "{html}");
        assert!(!html.contains("&middot;"), "{html}");
        assert!(!html.contains("landscape_korea"), "{html}");
        assert!(!html.contains("01_light"), "{html}");
        assert!(html.contains("<m-ft-v>700</m-ft-v>"), "{html}");
        assert!(html.contains("Pressure 752 mmHg"), "{html}");
        assert!(html.contains("<ms-mph-v>"), "{html}");
        assert!(html.contains("<u>Weather balloon report:</u>"), "{html}");
        assert!(
            html.contains("Wind at ground level: From 200°, <ms-mph-v>5</ms-mph-v><ms-mph-u/>"),
            "{html}"
        );
        assert!(
            html.contains("Wind at <m-ft-v>500</m-ft-v> <m-ft-u/>: From 210°, <ms-mph-v>7</ms-mph-v><ms-mph-u/>"),
            "{html}"
        );
        assert!(html.contains("No turbulence<br><br>"), "{html}");
        assert!(html.contains("Primary objective"), "{html}");
        assert!(!html.contains('\n'));

        let mut tables = HashMap::new();
        let mut eng = LocaleTable::default();
        eng.insert(0, "Seoul");
        tables.insert("eng".to_string(), eng);
        let (name, desc, author) = stamp_briefing(&mut tables, "Dawn", &html);
        assert_eq!((name, desc, author), (1, 2, 3));
        assert_eq!(tables["eng"].get(0), Some("Seoul"));
        assert_eq!(tables["eng"].get(1), Some("Dawn"));
        assert!(
            tables["eng"]
                .get(2)
                .unwrap()
                .contains("<u>Weather:</u> Partly Cloudy")
        );
    }

    #[test]
    fn an_inserted_clip_keeps_its_styles_and_its_neighbours() {
        let mut briefing = Briefing::empty();
        briefing.rebase("abcd");
        briefing.toggle(0, 4, StyleBit::Underline);
        let mut clip = Briefing::empty();
        clip.rebase("X Y");
        clip.toggle(0, 1, StyleBit::Bold);
        briefing.insert(1, 3, &clip);
        assert_eq!(briefing.text, "aX Yd");
        assert_eq!(briefing.to_html(), "<u>a</u><b>X</b> Y<u>d</u>");
        assert_eq!(briefing.slice(1, 4), clip);
        assert!(!briefing.slice(2, 4).has_style());
    }

    #[test]
    fn choosing_a_preset_offers_that_familys_base() {
        assert_eq!(CloudPreset::new(0).suggested_base_m(), 500.0);
        assert_eq!(CloudPreset::new(0).cover_word(), "Clear");
        assert_eq!(CloudPreset::new(10).cover_word(), "Partly Cloudy");
        assert_eq!(CloudPreset::new(20).cover_word(), "Mostly Cloudy");
        assert_eq!(CloudPreset::new(30).cover_word(), "Overcast");
        assert_eq!(CloudPreset::new(40).cover_word(), "Overcast");
        assert_eq!(CloudPreset::new(10).name(), "01_light_00");
        assert_eq!(CloudPreset::new(30).suggested_base_m(), 800.0);
        assert_eq!(CloudPreset::new(49).name(), "04_overcast_09");
        assert_eq!(CloudPreset::new(80).index(), 49);
    }

    #[test]
    fn a_custom_climate_does_not_follow_the_season() {
        let mut package = MissionPackage::default();
        let summer = scene();
        package.follow_season(summer);
        assert_eq!(package.wind_from_deg, 200);
        package.wind_from_deg = 90;
        package.climate_custom = true;
        let winter = MissionScene {
            season: Season::Winter,
            year: 1951,
            month: 1,
            day: 12,
        };
        package.follow_season(winter);
        assert_eq!(package.wind_from_deg, 90);
        package.use_typical(winter);
        assert_eq!(package.temperature_c, -8);
        assert_eq!(package.pressure_mmhg, 768);
        assert_eq!(package.wind_from_deg, 330);
        assert_eq!(package.wind_speed_mps, 8);
        assert!(!package.climate_custom);
    }

    #[test]
    fn named_summits_sit_on_the_korea_map() {
        for summit in SUMMITS {
            let (x, z) = geo::latlon_to_xz(summit.lat, summit.lon);
            assert!(geo::on_map(x, z), "{}", summit.name);
        }
    }

    fn fill_cell(store: &mut HeightStore, x: f64, z: f64, y: f64) {
        let i = (x / 100.0).floor() as usize;
        let j = (z / 100.0).floor() as usize;
        for (di, dj) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            store.set_node(i + di, j + dj, y);
        }
    }

    #[test]
    fn slice_peak_is_the_highest_sample_and_a_nearby_summit_is_marked() {
        let mut store = HeightStore::new(KOREA_MAP_ID);
        let (sx, sz) = geo::latlon_to_xz(SUMMITS[0].lat, SUMMITS[0].lon);
        fill_cell(&mut store, sx, sz, 1_640.0);
        let on_step = (sz / SLICE_STEP_M).round() * SLICE_STEP_M;
        fill_cell(&mut store, sx, on_step, 1_700.0);
        let slice = sample_slice(&store, sx);
        assert!(slice.peak_y >= 1_640.0, "{}", slice.peak_y);
        assert!(
            slice.marks.iter().any(|mark| mark.name == "Seoraksan"),
            "{:?}",
            slice.marks
        );
        let far = sample_slice(&store, 0.0);
        assert!(
            far.marks.iter().all(|mark| mark.name != "Seoraksan"),
            "a cut at the south edge should not label Seoraksan"
        );
    }

    #[test]
    fn heavy_preset_matches_the_editor_list() {
        assert_eq!(CloudPreset::new(37).name(), "03_heavy_07");
        let winter = MissionScene {
            season: Season::Winter,
            year: 1951,
            month: 1,
            day: 12,
        };
        assert_eq!(winter.prefix(), "wi");
        assert_eq!(winter.sky_word(), "summer");
        let spring = MissionScene {
            season: Season::EarlySpring,
            year: 1951,
            month: 4,
            day: 22,
        };
        assert_eq!(spring.sky_word(), "summer");
        assert_eq!(spring.prefix(), "sp");
        assert_eq!(winter.typical().temperature_c, -8);
        assert_eq!(winter.typical().wind_speed_mps, 8);
        assert_eq!(CloudPreset::new(10).config_folder(), "01_Light_00");
        assert_eq!(KOREA_HIGHEST_GROUND_M, 2509.0);
    }

    #[test]
    fn a_repeated_locale_index_is_copied() {
        let body = "MCU\r\n{\r\n  LCText = 0;\r\n  LCText = 5;\r\n}\r\nMCU\r\n{\r\n  LCText = 0;\r\n  LCText = 5;\r\n}\r\n";
        let mut tables = HashMap::new();
        let mut eng = LocaleTable::default();
        eng.insert(5, "Runway");
        tables.insert("eng".to_string(), eng);
        let mut ger = LocaleTable::default();
        ger.insert(5, "Bahn");
        tables.insert("ger".to_string(), ger);
        let out = uniquify_locale(body, &mut tables);
        assert_eq!(out.matches("LCText = 0;").count(), 2);
        assert_eq!(out.matches("LCText = 5;").count(), 1);
        assert!(out.contains("LCText = 6;"));
        assert_eq!(tables["eng"].get(6), Some("Runway"));
        assert_eq!(tables["ger"].get(6), Some("Bahn"));
    }

    #[test]
    fn a_utility_mission_loads_its_package_and_another_author_is_refused() {
        let mut package = MissionPackage {
            title: "Dawn".into(),
            ..Default::default()
        };
        package.hour = 9;
        package.minute = 15;
        package.briefing.rebase("Hold <the> line");
        let hold = "Hold ".len();
        package.briefing.toggle(0, hold - 1, StyleBit::Bold);
        package
            .briefing
            .toggle(hold, hold + "<the>".len(), StyleBit::Italic);
        let html = describe(&package, &scene());
        let mut tables = HashMap::new();
        let (name, desc, author) = stamp_briefing(&mut tables, "Dawn", &html);
        let text = render_mission(
            MissionKind::Coop,
            &package,
            &scene(),
            name,
            desc,
            author,
            "Group\r\n{\r\n}\r\n",
        );
        let loaded = load_utility_mission(&text, &tables["eng"]).expect("load");
        assert_eq!(loaded.kind, MissionKind::Coop);
        assert_eq!(loaded.package.title, "Dawn");
        assert_eq!((loaded.package.hour, loaded.package.minute), (9, 15));
        assert_eq!(loaded.package.wind_from_deg, 200);
        assert_eq!(loaded.package.wind_speed_mps, 5);
        assert_eq!(loaded.package.clouds, CloudPreset::LIGHT);
        assert_eq!(loaded.package.temperature_c, 24);
        assert_eq!(loaded.package.pressure_mmhg, 752);
        assert!(loaded.package.climate_custom);
        assert_eq!(loaded.date, "8.6.1952");
        assert_eq!(embedded_group(&text).expect("group"), "Group\r\n{\r\n}");
        assert_eq!(
            loaded.package.briefing.to_html(),
            package.briefing.to_html()
        );

        tables
            .get_mut("eng")
            .unwrap()
            .insert(author, "Someone else");
        let err = load_utility_mission(&text, &tables["eng"]).unwrap_err();
        assert!(err.contains("not written by the utility"), "{err}");
    }

    #[test]
    fn ndb_chart_lists_only_fields_in_the_group_in_latin() {
        let group = "Group\r\n{\r\n  Name = \"K-14_Kimpo_AF\";\r\n  Name = \"K-17_Ongjin\";\r\n  Name = \"K-47_Chuncheon_AF\";\r\n}\r\n";
        let chart = ndb_chart(group);
        assert!(
            chart.starts_with("<u>Airfield NDB List:</u><br><style style=\"Style.RichText.Mono\">")
        );
        assert!(chart.ends_with("</style>"));
        assert!(chart.contains("|K-17_Ongjin       | 280 | 13 | OZh  |--- |...-| 3312 |"));
        assert!(chart.contains("|K-14_Kimpo        | 250 | 10 | KP   |-.- |.--.| 3724 |"));
        assert!(chart.contains("|K-47 Chuncheon    | 450 | 30 | CH   |-.-.|....| 3333 |"));
        assert!(!chart.contains("K-55_Osan"));
        assert!(chart.is_ascii());
        assert!(ndb_chart("Group\r\n{\r\n  Name = \"Block\";\r\n}\r\n").is_empty());

        let mut package = MissionPackage {
            title: "Dawn".into(),
            ..Default::default()
        };
        package.briefing.rebase("Hold the line");
        let html = with_ndb_chart(&describe(&package, &scene()), group);
        let mut tables = HashMap::new();
        let (name, desc, author) = stamp_briefing(&mut tables, "Dawn", &html);
        let text = render_mission(
            MissionKind::Single,
            &package,
            &scene(),
            name,
            desc,
            author,
            group,
        );
        let loaded = load_utility_mission(&text, &tables["eng"]).expect("load");
        assert_eq!(loaded.package.briefing.to_html(), "Hold the line");
        assert!(!loaded.package.briefing.to_html().contains("OZh"));
    }

    #[test]
    fn mono_round_trips_and_lists_are_dropped() {
        let mut briefing = Briefing::empty();
        briefing.rebase("Hold the line\nThen home");
        briefing.toggle(0, "Hold".len(), StyleBit::Bold);
        briefing.toggle("Hold ".len(), "Hold the".len(), StyleBit::Mono);
        let html = briefing.to_html();
        assert_eq!(
            html,
            "<b>Hold</b> <style style=\"Style.RichText.Mono\">the</style> line<br>Then home"
        );
        assert!(!html.contains("<ul"), "{html}");
        assert!(!html.contains('\n'), "{html}");
        let back = Briefing::from_html(&html).expect("parse");
        assert_eq!(back.to_html(), html);

        let listed = Briefing::from_html("<ul><li>• Hello</li><li>There</li></ul>").expect("parse");
        assert_eq!(listed.text, "Hello\nThere");
        assert_eq!(listed.to_html(), "Hello<br>There");
        let numbered = Briefing::from_html("<ol><li>One</li><li>Two</li></ol>").expect("parse");
        assert_eq!(numbered.text, "One\nTwo");
    }

    #[test]
    fn a_color_span_is_dropped() {
        let html = "Welcome to <span style=\"color:red;\"><b>Broken Props</b></span>";
        let briefing = Briefing::from_html(html).expect("parse");
        assert_eq!(briefing.text, "Welcome to Broken Props");
        assert_eq!(briefing.to_html(), "Welcome to <b>Broken Props</b>");
        assert!(!briefing.to_html().contains("span"));
    }

    #[test]
    fn the_balloon_report_is_not_part_of_the_editable_brief() {
        let mut package = MissionPackage {
            title: "Dawn".into(),
            ..Default::default()
        };
        package.haze = 0.8;
        package.briefing.rebase("Hold the line");
        let html = describe(&package, &scene());
        assert!(html.starts_with("<u>Date:</u> 8 June 1952"), "{html}");
        assert!(
            html.contains("<u>Temperature:</u> 24 C. Pressure 752 mmHg."),
            "{html}"
        );
        assert!(html.contains("Hold the line"), "{html}");
        assert!(!html.contains("Standing orders"), "{html}");

        let mut tables = HashMap::new();
        let (name, desc, author) = stamp_briefing(&mut tables, "Dawn", &html);
        let text = render_mission(
            MissionKind::Single,
            &package,
            &scene(),
            name,
            desc,
            author,
            "Group\r\n{\r\n}\r\n",
        );
        assert!(text.contains("Haze = 0.80;"));
        assert!(text.contains("PrecType = 0;"));
        let loaded = load_utility_mission(&text, &tables["eng"]).expect("load");
        assert_eq!(loaded.package.briefing.to_html(), "Hold the line");
        assert!((loaded.package.haze - 0.8).abs() < 0.001);
        assert_eq!(parse_file_date(&loaded.date), Some((8, 6, 1952)));
    }
}
