//! richpaste.rs — formatted text pasted into the briefing
//!
//! The clipboard can hold the briefing's styles in two ways, and both become
//! a styled [`Briefing`] the editor inserts at the cursor:
//! * **Tags in the text.** `<b>bold</b>`, `<u>underlined</u>`, `<br>` and the
//!   rest of basic HTML, copied as source. `<ul>words</ul>` with no `<li>` in
//!   it is read as underline; with items it is a list, one line each. A `<`
//!   that is not a known tag, or a style tag that is never closed, stays text.
//! * **Formatting beside the text.** Word, a browser, and mail programs put an
//!   `HTML Format` entry on the clipboard. Its bold, italic, underline, and
//!   code styles go onto the plain text, so the line breaks are the ones a
//!   plain paste gives.
//!
//! Colors, fonts, sizes, links, and bullets are left out: the game does not
//! show them (see `Briefing`).
//!
//! ## Public API
//! * `fn from_tags` — text that carries tags; None when it has none
//! * `fn from_clipboard` — plain text plus the clipboard's HTML; None when the
//!   HTML has no style
//! * `fn clipboard_html` — the clipboard's HTML fragment (Windows)
//!
//! ## Used by
//! * ui/mission.rs — paste in the Briefing editor

use crate::mission::{Briefing, Style};

type Styled = Vec<(char, Style)>;

/// Pasted text that has HTML tags written in it.
pub fn from_tags(text: &str) -> Option<Briefing> {
    if !text.contains('<') {
        return None;
    }
    let mut reader = Reader::new(text, true);
    reader.run();
    reader
        .used
        .then(|| Briefing::from_styled_chars(&reader.out))
}

/// Pasted text whose formatting sits beside it on the clipboard as HTML.
pub fn from_clipboard(plain: &str, html: &str) -> Option<Briefing> {
    let mut reader = Reader::new(html, false);
    reader.run();
    let styled = onto_plain(plain, &reader.out).unwrap_or(reader.out);
    styled
        .iter()
        .any(|(ch, style)| !is_blank(*ch) && style.any())
        .then(|| Briefing::from_styled_chars(&styled))
}

/// The `HTML Format` entry of the Windows clipboard, when there is one.
#[cfg(not(test))]
pub fn clipboard_html() -> Option<String> {
    #[cfg(windows)]
    {
        let format = clipboard_win::register_format("HTML Format")?.get();
        let _open = clipboard_win::Clipboard::new_attempts(10).ok()?;
        let mut data = Vec::new();
        clipboard_win::raw::get_vec(format, &mut data).ok()?;
        fragment(&data)
    }
    #[cfg(not(windows))]
    None
}

/// The copied part of a `HTML Format` entry. Its header gives the byte offsets.
/// Offsets that do not fit fall back to everything from the first tag.
#[cfg(any(windows, test))]
fn fragment(data: &[u8]) -> Option<String> {
    let html_at = data.iter().position(|b| *b == b'<')?;
    let header = String::from_utf8_lossy(&data[..html_at]);
    let offset = |key: &str| -> Option<usize> {
        header
            .lines()
            .find_map(|line| line.strip_prefix(key)?.trim().parse().ok())
    };
    let part = offset("StartFragment:")
        .zip(offset("EndFragment:"))
        .filter(|(start, end)| *start >= html_at && start < end)
        .and_then(|(start, end)| data.get(start..end))
        .unwrap_or(&data[html_at..]);
    let text = String::from_utf8_lossy(part);
    Some(text.trim_end_matches('\0').to_string())
}

fn is_blank(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '\u{200b}' | '\u{feff}' | '\u{ad}')
}

/// The styles of `styled` on the characters of `plain`. The two differ only in
/// white space, and in a bullet or number a program puts before a list line.
/// None when they differ in anything else.
fn onto_plain(plain: &str, styled: &Styled) -> Option<Styled> {
    let mut ink = styled.iter().filter(|(ch, _)| !is_blank(*ch)).peekable();
    let mut out: Styled = Vec::with_capacity(plain.len());
    let mut line_start = true;
    let mut in_marker = false;
    for ch in plain.chars() {
        if is_blank(ch) {
            in_marker = false;
            if ch == '\n' {
                line_start = true;
            }
            out.push((ch, Style::default()));
            continue;
        }
        if in_marker {
            out.push((ch, Style::default()));
            continue;
        }
        match ink.next_if(|(want, _)| *want == ch) {
            Some((_, style)) => out.push((ch, *style)),
            None if line_start => {
                in_marker = true;
                out.push((ch, Style::default()));
            }
            None => return None,
        }
        line_start = false;
    }
    if ink.next().is_some() {
        return None;
    }
    // A gap between two words takes the styles both sides share.
    let mut at = 0;
    while at < out.len() {
        if !is_blank(out[at].0) {
            at += 1;
            continue;
        }
        let end = out[at..]
            .iter()
            .position(|(ch, _)| !is_blank(*ch))
            .map_or(out.len(), |len| at + len);
        let gap = &out[at..end];
        if at > 0 && end < out.len() && gap.iter().all(|(ch, _)| *ch != '\n') {
            let style = out[at - 1].1.shared(out[end].1);
            for slot in &mut out[at..end] {
                slot.1 = style;
            }
        }
        at = end;
    }
    Some(out)
}

/// What an open tag sets. None leaves the style around it as it is.
#[derive(Clone, Debug, Default)]
struct Open {
    tag: String,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    mono: Option<bool>,
    /// A `<ul>` that stands for underline, so it does not break the line.
    inline: bool,
}

struct Reader<'a> {
    src: &'a str,
    /// `src` in lower case, with the same byte offsets.
    lower: String,
    /// Tags typed in the text: white space is kept, and what is not a known
    /// tag stays as text. Otherwise `src` is a program's HTML.
    typed: bool,
    open: Vec<Open>,
    out: Styled,
    /// Line breaks due before the next character.
    breaks: usize,
    /// Line breaks of the source met while `breaks` waits.
    source_breaks: usize,
    after_br: bool,
    /// A tag was read as a tag.
    used: bool,
}

impl<'a> Reader<'a> {
    fn new(src: &'a str, typed: bool) -> Self {
        Self {
            src,
            lower: src.to_ascii_lowercase(),
            typed,
            open: Vec::new(),
            out: Vec::new(),
            breaks: 0,
            source_breaks: 0,
            after_br: false,
            used: false,
        }
    }

    fn run(&mut self) {
        let src = self.src;
        let mut at = 0;
        while let Some(ch) = src[at..].chars().next() {
            let next = match ch {
                '<' => self.tag(at),
                '&' => entity(&src[at..]).map(|(ch, len)| {
                    self.text(ch, true);
                    at + len
                }),
                _ => None,
            };
            at = next.unwrap_or_else(|| {
                self.text(ch, false);
                at + ch.len_utf8()
            });
        }
    }

    fn style(&self) -> Style {
        let mut style = Style::default();
        for open in &self.open {
            style.bold = open.bold.unwrap_or(style.bold);
            style.italic = open.italic.unwrap_or(style.italic);
            style.underline = open.underline.unwrap_or(style.underline);
            style.mono = open.mono.unwrap_or(style.mono);
        }
        style
    }

    fn text(&mut self, ch: char, from_entity: bool) {
        let after_br = std::mem::take(&mut self.after_br);
        let ch = if ch == '\u{a0}' { ' ' } else { ch };
        if ch == '\r' {
            self.after_br = after_br;
            return;
        }
        let source_space = ch.is_whitespace() && !from_entity;
        if source_space {
            if self.breaks > 0 {
                if self.typed && ch == '\n' {
                    self.source_breaks += 1;
                    self.breaks = self.breaks.max(self.source_breaks);
                }
                return;
            }
            if self.typed {
                // `<br>` at the end of a source line is one break, not two.
                if !(after_br && ch == '\n') {
                    self.out.push((ch, self.style()));
                }
                return;
            }
            if self.out.last().is_some_and(|(last, _)| !last.is_whitespace()) {
                self.out.push((' ', self.style()));
            }
            return;
        }
        self.flush_breaks();
        self.out.push((ch, self.style()));
    }

    fn flush_breaks(&mut self) {
        let due = std::mem::take(&mut self.breaks);
        self.source_breaks = 0;
        if due == 0 || self.out.is_empty() {
            return;
        }
        self.trim_line_end();
        let have = self
            .out
            .iter()
            .rev()
            .take_while(|(ch, _)| *ch == '\n')
            .count();
        for _ in have..due {
            self.out.push(('\n', Style::default()));
        }
    }

    fn trim_line_end(&mut self) {
        while self.out.last().is_some_and(|(ch, _)| *ch == ' ') {
            self.out.pop();
        }
    }

    fn block_break(&mut self, lines: usize) {
        self.breaks = self.breaks.max(lines);
        self.source_breaks = 0;
    }

    /// Read the tag at `at` and return where it ends, or None to keep the `<`
    /// as text.
    fn tag(&mut self, at: usize) -> Option<usize> {
        let src = self.src;
        let rest = &src[at + 1..];
        if rest.starts_with("!--") {
            let end = rest.find("-->").map(|len| at + 1 + len + 3);
            return if self.typed { end } else { end.or(Some(src.len())) };
        }
        if !self.typed && rest.starts_with(['!', '?']) {
            return Some(rest.find('>').map_or(src.len(), |len| at + 1 + len + 1));
        }
        let closing = rest.starts_with('/');
        let name_at = at + 1 + usize::from(closing);
        let name_len = src[name_at..]
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == ':' || ch == '-'))
            .unwrap_or(src.len() - name_at);
        let name = self.lower[name_at..name_at + name_len].to_string();
        if !name.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
            return None;
        }
        let attrs_at = name_at + name_len;
        let end = attrs_at + tag_end(&src[attrs_at..])?;
        let attrs = &src[attrs_at..end];
        let next = end + 1;
        if self.typed && !known(&name) {
            return None;
        }
        if closing {
            let found = self.open.iter().rposition(|open| open.tag == name);
            if self.typed && found.is_none() && !closes_itself(&name) {
                return None;
            }
            let inline = found.is_some_and(|index| self.open.remove(index).inline);
            match name.as_str() {
                "br" => return Some(next),
                "td" | "th" => self.text(' ', false),
                _ => {}
            }
            if !inline && let Some(lines) = self.lines_around(&name) {
                self.block_break(lines);
            }
            self.used = true;
            return Some(next);
        }
        // Before the search for a closing tag: `<br>` has none, and looking
        // for it to the end of the text at every line took seconds on a long
        // paste.
        if name == "br" {
            self.flush_breaks();
            self.trim_line_end();
            self.out.push(('\n', Style::default()));
            self.after_br = true;
            self.used = true;
            return Some(next);
        }
        let close = format!("</{name}");
        let inner_len = self.lower[next..].find(&close);
        match name.as_str() {
            "style" if attrs.contains("Style.RichText.Mono") => {}
            // Not text: style sheets, scripts, the page title.
            "style" | "script" | "title" | "xml" => {
                let Some(len) = inner_len else {
                    return if self.typed { None } else { Some(src.len()) };
                };
                let close_at = next + len;
                return Some(
                    src[close_at..]
                        .find('>')
                        .map_or(src.len(), |len| close_at + len + 1),
                );
            }
            _ => {}
        }
        if self.typed && inner_len.is_none() && !closes_itself(&name) {
            return None;
        }
        self.used = true;
        let mut open = opened(&name, attrs);
        // `<ul>` around plain words is meant as underline. Around items it is
        // a list, which the game does not show as one.
        let underline_list = self.typed
            && name == "ul"
            && inner_len.is_some_and(|len| !self.lower[next..next + len].contains("<li"));
        if underline_list {
            open.underline = Some(true);
            open.inline = true;
        } else if let Some(lines) = self.lines_around(&name) {
            self.block_break(lines);
        }
        if !is_void(&name) && !attrs.ends_with('/') {
            // A second `<p>` or `<li>` ends the one before it.
            if closes_itself(&name)
                && self.open.last().is_some_and(|last| last.tag == name)
            {
                self.open.pop();
            }
            open.tag = name;
            self.open.push(open);
        }
        Some(next)
    }

    /// Breaks a block tag puts before and after its text. None for a tag
    /// inside a line.
    fn lines_around(&self, name: &str) -> Option<usize> {
        match name {
            "p" if self.typed => Some(2),
            "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "li" | "tr"
            | "table" | "blockquote" | "pre" | "hr" => Some(1),
            _ => None,
        }
    }
}

/// Tags read in typed text. Anything else in angle brackets stays as typed.
fn known(name: &str) -> bool {
    matches!(
        name,
        "b" | "strong" | "i" | "em" | "u" | "ins" | "ul" | "ol" | "li" | "br" | "p" | "div"
            | "span" | "font" | "style" | "code" | "pre" | "tt" | "h1" | "h2" | "h3" | "h4"
            | "h5" | "h6" | "html" | "body" | "a" | "table" | "tbody" | "tr" | "td" | "th"
            | "blockquote" | "hr"
    )
}

/// Tags that are often left without their closing tag.
fn closes_itself(name: &str) -> bool {
    matches!(name, "p" | "li" | "br" | "hr")
}

fn is_void(name: &str) -> bool {
    matches!(
        name,
        "br" | "hr" | "img" | "meta" | "link" | "input" | "col" | "wbr" | "base"
    )
}

fn opened(name: &str, attrs: &str) -> Open {
    let mut open = Open::default();
    match name {
        "b" | "strong" | "th" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => open.bold = Some(true),
        "i" | "em" | "cite" | "dfn" | "var" => open.italic = Some(true),
        "u" | "ins" => open.underline = Some(true),
        "code" | "pre" | "tt" | "kbd" | "samp" => open.mono = Some(true),
        // The game's own mono tag, `<style style="Style.RichText.Mono">`.
        "style" => {
            open.mono = Some(true);
            return open;
        }
        _ => {}
    }
    let css = style_attr(attrs).to_ascii_lowercase();
    for rule in css.split(';') {
        let Some((key, value)) = rule.split_once(':') else {
            continue;
        };
        let value = value.trim().trim_end_matches("!important").trim();
        match key.trim() {
            "font-weight" => {
                open.bold = match value {
                    "bold" | "bolder" => Some(true),
                    "normal" | "lighter" => Some(false),
                    _ => value.parse::<f32>().ok().map(|w| w >= 600.0).or(open.bold),
                }
            }
            "font-style" => match value {
                "normal" => open.italic = Some(false),
                _ if value.starts_with("italic") || value.starts_with("oblique") => {
                    open.italic = Some(true);
                }
                _ => {}
            },
            // A line under the words around a tag also runs under the tag's
            // own words, so `none` only takes back the tag's own underline.
            "text-decoration" | "text-decoration-line" => {
                if value.split_whitespace().any(|word| word == "underline") {
                    open.underline = Some(true);
                } else if value.split_whitespace().any(|word| word == "none") {
                    open.underline = None;
                }
            }
            _ => {}
        }
    }
    open
}

/// The value of the `style` attribute, or nothing.
fn style_attr(attrs: &str) -> &str {
    let lower = attrs.to_ascii_lowercase();
    for (at, _) in lower.match_indices("style") {
        if !lower[..at].ends_with(|ch: char| ch.is_whitespace()) {
            continue;
        }
        let Some(value) = attrs[at + "style".len()..].trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        return match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or(""),
            _ => value.split_whitespace().next().unwrap_or(""),
        };
    }
    ""
}

/// Where the `>` of a tag is. One inside a quoted attribute does not count.
fn tag_end(attrs: &str) -> Option<usize> {
    let mut quote = None;
    for (at, ch) in attrs.char_indices() {
        match (quote, ch) {
            (None, '>') => return Some(at),
            (None, '<') => return None,
            (None, '"' | '\'') => quote = Some(ch),
            (Some(open), _) if open == ch => quote = None,
            _ => {}
        }
    }
    None
}

/// The character of a code such as `&amp;` or `&#8211;`, and the code's length.
fn entity(input: &str) -> Option<(char, usize)> {
    let end = input.find(';').filter(|end| *end <= 10)?;
    let code = &input[1..end];
    let ch = match code {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "ndash" => '\u{2013}',
        "mdash" => '\u{2014}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        "bull" => '\u{2022}',
        "middot" => '\u{b7}',
        "deg" => '\u{b0}',
        _ => {
            let number = code.strip_prefix('#')?;
            let value = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(value).filter(|ch| *ch != '\0')?
        }
    };
    Some((ch, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(text: &str) -> String {
        from_tags(text).expect("tags").to_html()
    }

    #[test]
    fn typed_tags_become_styles() {
        assert_eq!(tags("<b>bold words</b>"), "<b>bold words</b>");
        assert_eq!(from_tags("<b>bold words</b>").unwrap().text, "bold words");
        assert_eq!(tags("a <STRONG>b</STRONG> <em>c</em>"), "a <b>b</b> <i>c</i>");
        assert_eq!(tags("<u>one</u> <code>two</code>"), tags(
            "<u>one</u> <style style=\"Style.RichText.Mono\">two</style>"
        ));
        assert_eq!(tags("<b>a <i>b</b> c</i>"), "<b>a </b><i><b>b</b></i><i> c</i>");
        assert_eq!(
            tags("<span style=\"font-weight: 700; color: red\">x</span> y"),
            "<b>x</b> y"
        );
    }

    #[test]
    fn ul_around_words_is_underline_and_around_items_is_a_list() {
        assert_eq!(tags("<ul>underlined words</ul>"), "<u>underlined words</u>");
        assert_eq!(tags("Go <ul>now</ul> home"), "Go <u>now</u> home");
        assert_eq!(
            from_tags("Intro\n<ul>\n  <li>One</li>\n  <li><b>Two</b></li>\n</ul>\nEnd")
                .unwrap()
                .text,
            "Intro\nOne\nTwo\nEnd"
        );
        // Both meanings in one paste.
        let mixed = from_tags("a <ul>b</ul> c <ul><li>d</li></ul>").unwrap();
        assert_eq!(mixed.to_html(), "a <u>b</u> c<br>d");
    }

    #[test]
    fn breaks_and_paragraphs_keep_their_lines() {
        assert_eq!(from_tags("a<br>b").unwrap().text, "a\nb");
        assert_eq!(from_tags("a<br/>\nb").unwrap().text, "a\nb");
        assert_eq!(from_tags("a<br><br>b").unwrap().text, "a\n\nb");
        assert_eq!(from_tags("<p>a</p>\n<p>b</p>").unwrap().text, "a\n\nb");
        assert_eq!(from_tags("<b>a</b>\n\nb\n").unwrap().text, "a\n\nb\n");
        assert_eq!(from_tags(" <b>a</b> ").unwrap().text, " a ");
        assert_eq!(from_tags("<b>R&amp;D</b> &lt;x&gt; A&B").unwrap().text, "R&D <x> A&B");
    }

    #[test]
    fn text_without_tags_is_left_alone() {
        for text in [
            "plain",
            "a < b and c > d",
            "alt <500 m",
            "<target> at <b",
            "<b>never closed",
            "</b> alone",
            "AT&amp;T",
        ] {
            assert!(from_tags(text).is_none(), "{text}");
        }
        // Next to real tags, the unknown one stays as text.
        assert_eq!(from_tags("<b>Hit</b> <the> bridge").unwrap().text, "Hit <the> bridge");
    }

    #[test]
    fn word_and_browser_html_style_the_plain_text() {
        let word = "<p class=MsoNormal><b style='mso-bidi-font-weight:normal'>Primary\r\nobjective</b><o:p></o:p></p>\r\n\r\n<p class=MsoNormal>Hit <u>the bridge</u> &amp; <i>go</i><o:p></o:p></p>";
        let brief = from_clipboard("Primary objective\nHit the bridge & go\n", word).unwrap();
        assert_eq!(brief.text, "Primary objective\nHit the bridge & go\n");
        assert_eq!(
            brief.to_html(),
            "<b>Primary objective</b><br>Hit <u>the bridge</u> &amp; <i>go</i><br>"
        );
        let chrome = "<meta charset='utf-8'><span style=\"font-weight: 400; text-decoration-style: solid; font-style: normal;\">Fly </span><strong style=\"font-weight: 600;\">low</strong>";
        assert_eq!(from_clipboard("Fly low", chrome).unwrap().to_html(), "Fly <b>low</b>");
        // Google Docs wraps everything in a <b> that is not bold.
        let docs = "<b style=\"font-weight:normal;\" id=\"docs-internal-guid-1\"><p dir=\"ltr\"><span style=\"font-weight:700;text-decoration:none;\">One</span><span style=\"font-weight:400;text-decoration:underline;\"> two</span></p></b>";
        assert_eq!(
            from_clipboard("One two", docs).unwrap().to_html(),
            "<b>One</b> <u>two</u>"
        );
    }

    #[test]
    fn unstyled_html_is_a_plain_paste_and_a_mismatch_uses_the_html_text() {
        assert!(from_clipboard("Fly low", "<p>Fly low</p>").is_none());
        // A list marker only in the plain text.
        let list = "<ul><li><b>One</b></li><li>Two</li></ul>";
        let brief = from_clipboard("1. One\n2. Two", list).unwrap();
        assert_eq!(brief.to_html(), "1. <b>One</b><br>2. Two");
        let brief = from_clipboard("something else", "<p>A\n <b>b</b> </p><p>c</p>").unwrap();
        assert_eq!(brief.text, "A b\nc");
        assert_eq!(brief.to_html(), "A <b>b</b><br>c");
    }

    #[test]
    fn the_copied_fragment_is_cut_by_its_offsets() {
        let body = "<html><body>\r\n<!--StartFragment--><b>Küste</b><!--EndFragment-->\r\n</body></html>";
        let head = |s: usize, e: usize| {
            format!("Version:0.9\r\nStartHTML:0000000105\r\nEndHTML:0000000999\r\nStartFragment:{s:010}\r\nEndFragment:{e:010}\r\nSourceURL:https://example.com/a\r\n")
        };
        let base = head(0, 0).len();
        let start = base + body.find("<b>").unwrap();
        let end = base + body.find("<!--End").unwrap();
        let mut data = (head(start, end) + body).into_bytes();
        // The memory block is rounded up, and what follows is not text.
        data.extend([0, 0xff, 0xfe]);
        assert_eq!(fragment(&data).as_deref(), Some("<b>Küste</b>"));
        let wrong = (head(90_000, 90_010) + body).into_bytes();
        let all = fragment(&wrong).unwrap();
        assert_eq!(from_clipboard("Küste", &all).unwrap().to_html(), "<b>Küste</b>");
        assert_eq!(fragment(b"no markup"), None);
    }

    #[test]
    fn a_long_paste_of_line_breaks_is_quick() {
        let text = "a<br>".repeat(40_000);
        let start = std::time::Instant::now();
        let clip = from_tags(&text).unwrap();
        assert!(clip.text.starts_with("a\na\na"));
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }
}
