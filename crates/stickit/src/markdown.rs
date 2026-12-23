//! Lightweight, source-preserving markdown styling.
//!
//! Notes are edited as plain markdown: we never hide characters, we only style them
//! (markers dimmed, headings larger, etc.). Styling is computed per byte as bit flags and
//! then merged into runs for the text shaper. Lines are styled independently except for
//! fenced code blocks, which is all a sticky note needs and keeps re-styling trivially cheap.

use std::ops::Range;

pub type Flags = u32;

pub const BOLD: Flags = 1;
pub const ITALIC: Flags = 1 << 1;
pub const CODE: Flags = 1 << 2;
pub const STRIKE: Flags = 1 << 3;
pub const LINK: Flags = 1 << 4;
pub const MARKER: Flags = 1 << 5;
pub const QUOTE: Flags = 1 << 6;
pub const DONE: Flags = 1 << 7;
pub const BULLET: Flags = 1 << 8;
pub const REMINDER: Flags = 1 << 9;
pub const PREEDIT: Flags = 1 << 10;
/// Laid out but not painted (list syntax replaced by drawn checkboxes and bullets).
pub const HIDDEN: Flags = 1 << 14;
/// Shaped at near-zero width: markdown syntax hidden in live preview.
pub const COLLAPSED: Flags = 1 << 15;
/// The title of a `[[note link]]`: drawn as a chip, unlike a web link.
pub const NOTE_LINK: Flags = 1 << 16;
const HEADING_SHIFT: u32 = 11;
const HEADING_MASK: Flags = 0b111 << HEADING_SHIFT;

pub fn heading_level(f: Flags) -> u8 {
    ((f & HEADING_MASK) >> HEADING_SHIFT) as u8
}

/// Structure of a single line, shared by styling and editing commands.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LineInfo {
    pub indent: usize,
    /// Length of the list marker including indent and trailing space ("  - " → 4).
    pub marker_end: usize,
    /// Byte offset of `[` within the line, and whether the box is checked.
    pub checkbox: Option<(usize, bool)>,
    /// Number of an ordered list item.
    pub ordered: Option<u64>,
}

impl LineInfo {
    pub fn is_list(&self) -> bool {
        self.marker_end > 0
    }

    /// Byte offset where the item's content starts (after marker and checkbox).
    pub fn content_start(&self, line: &str) -> usize {
        match self.checkbox {
            Some((at, _)) => (at + 4).min(line.len()),
            None => self.marker_end,
        }
    }
}

/// A table row (`| a | b |`): the byte offsets of its column dividers. A `|` inside inline
/// code or escaped as `\|` is text, not a divider.
pub fn table_pipes(line: &str) -> Option<Vec<usize>> {
    if !line.trim_start().starts_with('|') {
        return None;
    }
    let b = line.as_bytes();
    let mut pipes = Vec::new();
    let mut code = false;
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'`' => code = !code,
            b'|' if !code && (i == 0 || b[i - 1] != b'\\') => pipes.push(i),
            _ => {}
        }
    }
    (pipes.len() >= 2).then_some(pipes)
}

/// The line under a table's header: `| --- | :---: |`.
pub fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.contains('-') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// A row's cells: the text between dividers (and after the last one, if any), trimmed.
pub fn table_cells(line: &str, pipes: &[usize]) -> Vec<Range<usize>> {
    let mut cells = Vec::new();
    let trim = |r: Range<usize>| {
        let s = &line[r.clone()];
        let start = r.start + (s.len() - s.trim_start().len());
        let end = r.end - (s.len() - s.trim_end().len());
        start..end.max(start)
    };
    for w in pipes.windows(2) {
        cells.push(trim(w[0] + 1..w[1]));
    }
    let last = *pipes.last().unwrap_or(&0) + 1;
    if last < line.len() && !line[last..].trim().is_empty() {
        cells.push(trim(last..line.len()));
    }
    cells
}

pub fn line_info(line: &str) -> LineInfo {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - trimmed.len();
    let b = trimmed.as_bytes();
    let mut info = LineInfo { indent, ..LineInfo::default() };

    let marker_len = if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        2
    } else {
        let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
        if (1..=9).contains(&digits)
            && b.len() > digits + 1
            && matches!(b[digits], b'.' | b')')
            && b[digits + 1] == b' '
        {
            info.ordered = trimmed[..digits].parse().ok();
            digits + 2
        } else {
            0
        }
    };
    if marker_len == 0 {
        return info;
    }
    info.marker_end = indent + marker_len;

    let rest = &line.as_bytes()[info.marker_end..];
    if rest.len() >= 3
        && rest[0] == b'['
        && rest[2] == b']'
        && matches!(rest[1], b' ' | b'x' | b'X')
        && (rest.len() == 3 || rest[3] == b' ')
    {
        info.checkbox = Some((info.marker_end, rest[1] != b' '));
    }
    info
}

/// Colours a highlight can name, as in `==red:text==` (plain `==text==` is the first).
pub const HIGHLIGHTS: [&str; 9] = ["yellow", "gray", "brown", "orange", "green", "blue", "purple", "pink", "red"];

/// A `==text==` or `==red:text==` highlight: where its text and its syntax are (byte ranges of
/// the whole text), and its colour (an index into `HIGHLIGHTS`).
#[derive(Debug, PartialEq, Eq)]
pub struct Highlight {
    pub text: Range<usize>,
    pub open: Range<usize>,
    pub close: Range<usize>,
    pub color: usize,
}

/// Every highlight in `text`; each stays within one line.
pub fn highlights(text: &str) -> Vec<Highlight> {
    let mut out = Vec::new();
    let mut base = 0;
    for line in text.split('\n') {
        let mut i = 0;
        while let Some(at) = line[i..].find("==").map(|k| i + k) {
            let from = at + 2;
            let Some(len) = line[from..].find("==") else { break };
            let to = from + len;
            let inner = &line[from..to];
            if inner.trim().is_empty() || inner.starts_with(' ') || inner.ends_with(' ') {
                i = from;
                continue;
            }
            // An optional colour: `red:`, then the text.
            let (color, skip) = match inner.split_once(':') {
                Some((name, rest)) if !rest.trim().is_empty() => {
                    match HIGHLIGHTS.iter().position(|h| h.eq_ignore_ascii_case(name)) {
                        Some(c) => (c, name.len() + 1 + (rest.len() - rest.trim_start().len())),
                        None => (0, 0),
                    }
                }
                _ => (0, 0),
            };
            out.push(Highlight {
                text: base + from + skip..base + to,
                open: base + at..base + from + skip,
                close: base + to..base + to + 2,
                color,
            });
            i = to + 2;
        }
        base += line.len() + 1;
    }
    out
}

/// Every `{red: text}` text colour in `text` (colours as in `HIGHLIGHTS`); each stays in a line.
pub fn text_colors(text: &str) -> Vec<Highlight> {
    let mut out = Vec::new();
    let mut base = 0;
    for line in text.split('\n') {
        let mut i = 0;
        while let Some(at) = line[i..].find('{').map(|k| i + k) {
            let Some(colon) = line[at..].find(':').map(|k| at + k) else { break };
            let name = &line[at + 1..colon];
            let Some(color) = HIGHLIGHTS.iter().position(|h| h.eq_ignore_ascii_case(name)) else {
                i = at + 1;
                continue;
            };
            let body = colon + 1 + (line[colon + 1..].len() - line[colon + 1..].trim_start().len());
            let Some(close) = line[body..].find('}').map(|k| body + k) else { break };
            if close > body {
                out.push(Highlight {
                    text: base + body..base + close,
                    open: base + at..base + body,
                    close: base + close..base + close + 1,
                    color,
                });
            }
            i = close + 1;
        }
        base += line.len() + 1;
    }
    out
}

/// An inline image, `![alt](url)`: its whole syntax, its alt text and its address.
#[derive(Debug, PartialEq, Eq)]
pub struct ImageSpan<'a> {
    pub start: usize,
    pub end: usize,
    pub alt: Range<usize>,
    pub url: &'a str,
}

/// Every `![alt](url)` in `line`. The alt text may contain nested brackets; the address runs to
/// the matching `)`, so Windows paths with spaces work. `\![` is literal text.
pub fn images(line: &str) -> Vec<ImageSpan<'_>> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'!' && b[i + 1] == b'[' && !escaped(b, i) {
            if let Some(span) = image_at(line, i) {
                i = span.end;
                out.push(span);
                continue;
            }
        }
        i += 1;
    }
    out
}

fn image_at(line: &str, at: usize) -> Option<ImageSpan<'_>> {
    let b = line.as_bytes();
    if b.get(at) != Some(&b'!') || b.get(at + 1) != Some(&b'[') {
        return None;
    }
    let alt_start = at + 2;
    let mut depth = 0usize;
    let mut close = None;
    let mut j = alt_start;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 1,
            b'[' => depth += 1,
            b']' if depth == 0 => {
                close = Some(j);
                break;
            }
            b']' => depth -= 1,
            _ => {}
        }
        j += 1;
    }
    let close = close?;
    if b.get(close + 1) != Some(&b'(') {
        return None;
    }
    let url_start = close + 2;
    let mut paren = 0usize;
    let mut end = None;
    let mut j = url_start;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 1,
            b'(' => paren += 1,
            b')' if paren == 0 => {
                end = Some(j);
                break;
            }
            b')' => paren -= 1,
            _ => {}
        }
        j += 1;
    }
    let end = end?;
    let url = line[url_start..end].trim();
    if url.is_empty() {
        return None;
    }
    Some(ImageSpan { start: at, end: end + 1, alt: alt_start..close, url })
}

fn escaped(b: &[u8], at: usize) -> bool {
    let mut backslashes = 0;
    let mut i = at;
    while i > 0 && b[i - 1] == b'\\' {
        backslashes += 1;
        i -= 1;
    }
    backslashes % 2 == 1
}

/// Whether an image's address is one the app can load: a web or file address (not mailto).
pub fn image_url_ok(url: &str) -> bool {
    ["https://", "http://", "file://"].iter().any(|p| url.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
}

/// The audio extension of `url`, lowercased: `wav`, `ogg`, `flac` or `mp3`. Query strings and
/// fragments are ignored, so `song.mp3?download=1` still counts. Other media (and a `.png`
/// whose name merely ends in `mp3`) do not.
pub fn audio_ext(url: &str) -> Option<&'static str> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let ext = path.rsplit_once('.')?.1;
    match ext.to_ascii_lowercase().as_str() {
        "wav" => Some("wav"),
        "ogg" => Some("ogg"),
        "flac" => Some("flac"),
        "mp3" => Some("mp3"),
        _ => None,
    }
}

/// Whether an embed address names an audio file the player handles.
pub fn is_audio_url(url: &str) -> bool {
    audio_ext(url).is_some()
}

/// The alt text of a line made only of embeds, or `None` when the line has anything else on it.
fn embed_line_text(line: &str, spans: &[ImageSpan<'_>], empty: &str) -> Option<String> {
    let mut at = 0;
    let mut alts = Vec::new();
    for span in spans {
        if !line[at..span.start].trim().is_empty() {
            return None;
        }
        let alt = line[span.alt.clone()].trim();
        if !alt.is_empty() {
            alts.push(alt.to_string());
        }
        at = span.end;
    }
    if !line[at..].trim().is_empty() {
        return None;
    }
    Some(if alts.is_empty() { empty.to_string() } else { alts.join(" · ") })
}

/// A line made only of images: the alt text to show in titles and summaries, or `None` when
/// the line has anything else on it.
pub fn image_line_text(line: &str) -> Option<String> {
    let t = line.trim();
    let spans = images(t);
    if spans.is_empty() {
        return None;
    }
    embed_line_text(t, &spans, "Image")
}

/// A line made only of audio embeds (`![alt](song.mp3)`): the alt text to show in titles and
/// summaries. Audio shares the image syntax; the address's extension picks the player.
pub fn audio_line_text(line: &str) -> Option<String> {
    let t = line.trim();
    let spans = images(t);
    if spans.is_empty() || !spans.iter().all(|span| is_audio_url(span.url)) {
        return None;
    }
    embed_line_text(t, &spans, "Audio")
}

/// A callout: a quote whose text starts with an emoji (`> 💡 Remember the demo`).
pub fn is_callout(line: &str) -> bool {
    let rest = line.trim_start().strip_prefix('>').map(str::trim_start);
    rest.and_then(|r| r.chars().next()).is_some_and(|c| {
        let c = c as u32;
        (0x1F300..=0x1FAFF).contains(&c) || (0x2600..=0x27BF).contains(&c) || (0x2B00..=0x2BFF).contains(&c)
    })
}

const URL_SCHEMES: [&str; 4] = ["https://", "http://", "mailto:", "file://"];

/// A web, mail or file address, the kinds a note links to: scripts and other schemes are not.
fn safe_url(u: &str) -> bool {
    URL_SCHEMES.iter().any(|p| u.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
}

/// The markdown link a paste over `selection` makes: `[selection](url)` when the clipboard
/// holds one web, mail or file address. A selection that spans lines, or that contains brackets,
/// cannot sit inside `[...]`, so it is pasted as-is instead.
pub fn paste_link(selection: &str, clipboard: &str) -> Option<String> {
    let url = clipboard.trim();
    if !safe_url(url) || url.contains(char::is_whitespace) {
        return None;
    }
    if selection.is_empty() || selection.contains(['\n', '\r', '[', ']']) {
        return None;
    }
    Some(format!("[{selection}]({url})"))
}

/// What a paste inserts: `clipboard` as a link when it is one, and, with `paths`, a plain
/// file or folder path as its clickable `file://` address. Either way a selection becomes the
/// link's text. With no selection, an address stays bare, which is already shown as a link.
pub fn paste_text(selection: Option<&str>, clipboard: String, paths: bool) -> String {
    let text = if paths { path_file_url(&clipboard).unwrap_or(clipboard) } else { clipboard };
    match selection {
        Some(sel) => paste_link(sel, &text).unwrap_or(text),
        None => text,
    }
}

/// The `file://` address for `text` when it is one plain file or folder path: a Windows drive
/// path (`C:\a\b`, also with forward slashes or quoted by Explorer's "Copy as path"), a
/// network share (`\\server\share`) or a Unix path (`/home/me/a`). Spaces and other unsafe
/// characters are percent-encoded. Anything else is `None`, so pasting prose stays prose.
pub fn path_file_url(text: &str) -> Option<String> {
    let text = text.trim();
    let path = text
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| text.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(text);
    if path.is_empty() || path.contains(['\n', '\r']) || path.contains("://") {
        return None;
    }
    let b = path.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
    let share = path.starts_with(r"\\") || path.starts_with("//");
    if !drive && !share && !path.starts_with('/') {
        return None;
    }
    let url = if drive {
        format!("file:///{}:{}", &path[..1], encode_path(&path[2..]))
    } else if share {
        format!("file://{}", encode_path(path.trim_start_matches(['/', '\\'])))
    } else {
        format!("file://{}", encode_path(path))
    };
    Some(url)
}

/// `path` with `\` as `/` and every byte outside a URL path's safe set percent-encoded. Encoding
/// `(`, `)`, `#` and `?` also keeps a pasted link's Markdown delimiters intact.
fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for &b in path.as_bytes() {
        match b {
            b'\\' => out.push('/'),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The web, mail or file address of the link at byte `col` of `line`, with the bytes it covers:
/// a `[text](url)` or a bare `https://…` / `file://…`. Anything else (scripts, other schemes)
/// is not a link to open.
pub fn link_span(line: &str, col: usize) -> Option<(Range<usize>, &str)> {
    let bytes = line.as_bytes();
    // An image's `[alt](url)` is not a link to open; clicking the picture edits the note.
    let pictures = images(line);
    if pictures.iter().any(|p| (p.start..p.end).contains(&col)) {
        return None;
    }
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        if let Some(picture) = pictures.iter().find(|p| p.alt.start == i) {
            i = picture.end;
            continue;
        }
        // The `]` that closes this `[` (nested brackets in the text are allowed), which must
        // be followed by `(`. A box like a to-do's `[ ]` is not a link: it has no matching
        // `](`.
        let mut depth = 0usize;
        let mut close = None;
        for (j, &b) in bytes.iter().enumerate().skip(i) {
            match b {
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(j);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            i += 1;
            continue;
        };
        if bytes.get(close + 1) == Some(&b'(') {
            if let Some(end) = line[close + 2..].find(')').map(|k| close + 2 + k) {
                if (i..=end).contains(&col) {
                    let url = line[close + 2..end].trim();
                    return safe_url(url).then_some((i..end + 1, url));
                }
                i = end + 1;
                continue;
            }
        }
        i = close + 1;
    }
    let limit = col.min(line.len());
    let start = line[..limit].rfind(char::is_whitespace).map_or(0, |k| k + 1);
    let end = line[start..].find(char::is_whitespace).map_or(line.len(), |k| start + k);
    let word = line[start..end].trim_end_matches(['.', ',', ')', ';']);
    let span = start..start + word.len();
    (span.contains(&col) && safe_url(word)).then_some((span, word))
}

/// The note title of the `[[note link]]` at byte `col` of `line`.
pub fn note_link_at(line: &str, col: usize) -> Option<&str> {
    note_link_span(line, col).map(|(_, title)| title)
}

/// `note_link_at`, with the bytes of `line` the link covers (its brackets included).
pub fn note_link_span(line: &str, col: usize) -> Option<(Range<usize>, &str)> {
    let mut i = 0;
    while let Some(open) = line[i..].find("[[").map(|k| i + k) {
        let Some(close) = line[open + 2..].find("]]").map(|k| open + 2 + k) else { break };
        if (open..close + 2).contains(&col) {
            let title = line[open + 2..close].trim();
            return (!title.is_empty()).then_some((open..close + 2, title));
        }
        i = close + 2;
    }
    None
}

/// `line` without badge and text colour syntax: `==green:Won==` reads `Won` (for summaries).
pub fn strip_marks(line: &str) -> String {
    let mut cut: Vec<std::ops::Range<usize>> =
        highlights(line).into_iter().chain(text_colors(line)).flat_map(|h| [h.open, h.close]).collect();
    cut.sort_by_key(|r| r.start);
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    for r in cut {
        if r.start >= at {
            out.push_str(&line[at..r.start]);
            at = r.end;
        }
    }
    out.push_str(&line[at..]);
    out
}

/// Per-byte style flags for `text`.
pub fn style(text: &str) -> Vec<Flags> {
    let mut st = vec![0; text.len()];
    let mut in_fence = false;
    let mut start = 0;
    for line in text.split('\n') {
        let end = start + line.len();
        style_line(text, start, end, &mut st, &mut in_fence);
        start = end + 1;
    }
    st
}

/// Merges per-byte flags into contiguous runs.
pub fn runs(st: &[Flags]) -> Vec<(Range<usize>, Flags)> {
    let mut out: Vec<(Range<usize>, Flags)> = Vec::new();
    for (i, &f) in st.iter().enumerate() {
        match out.last_mut() {
            Some((r, last)) if *last == f => r.end = i + 1,
            _ => out.push((i..i + 1, f)),
        }
    }
    out
}

pub fn mark(st: &mut [Flags], r: Range<usize>, f: Flags) {
    for s in &mut st[r] {
        *s |= f;
    }
}

fn style_line(text: &str, s: usize, e: usize, st: &mut [Flags], in_fence: &mut bool) {
    let line = &text[s..e];
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") {
        mark(st, s..e, CODE | MARKER);
        *in_fence = !*in_fence;
        return;
    }
    if *in_fence {
        mark(st, s..e, CODE);
        return;
    }
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() >= 3
        && (compact.bytes().all(|c| c == b'-')
            || compact.bytes().all(|c| c == b'*')
            || compact.bytes().all(|c| c == b'_'))
    {
        mark(st, s..e, MARKER);
        return;
    }

    let mut body = s;
    let hashes = line.bytes().take_while(|&c| c == b'#').count();
    if (1..=6).contains(&hashes) && (line.len() == hashes || line.as_bytes()[hashes] == b' ') {
        let m = (hashes + 1).min(line.len());
        mark(st, s..e, (hashes as Flags) << HEADING_SHIFT);
        mark(st, s..s + m, MARKER);
        body = s + m;
    } else if let Some(rest) = trimmed.strip_prefix('>') {
        let m = line.len() - rest.len() + usize::from(rest.starts_with(' '));
        mark(st, s..s + m, MARKER);
        mark(st, s + m..e, QUOTE);
        body = s + m;
    } else {
        let info = line_info(line);
        if info.is_list() {
            mark(st, s + info.indent..s + info.marker_end, BULLET);
            body = s + info.marker_end;
            if let Some((at, checked)) = info.checkbox {
                mark(st, s + at..s + at + 3, BULLET);
                body = s + info.content_start(line);
                if checked {
                    mark(st, body..e, DONE);
                }
            }
        }
    }
    inline(text, body, e, st);
}

fn inline(text: &str, s: usize, e: usize, st: &mut [Flags]) {
    let b = text.as_bytes();
    let mut i = s;
    while i < e {
        match b[i] {
            b'`' => {
                if let Some(j) = find_byte(b, i + 1, e, b'`') {
                    mark(st, i..j + 1, CODE);
                    mark(st, i..i + 1, MARKER);
                    mark(st, j..j + 1, MARKER);
                    i = j + 1;
                    continue;
                }
            }
            c @ (b'*' | b'_' | b'~') => {
                let double = i + 1 < e && b[i + 1] == c;
                let dl = if double { 2 } else { 1 };
                let opens = i + dl < e
                    && !b[i + dl].is_ascii_whitespace()
                    && (c != b'~' || double)
                    && !(c == b'_' && i > s && b[i - 1].is_ascii_alphanumeric());
                if opens {
                    if let Some(j) = find_closer(b, i + dl, e, c, dl) {
                        let flag = match (c, dl) {
                            (b'~', _) => STRIKE,
                            (_, 2) => BOLD,
                            _ => ITALIC,
                        };
                        mark(st, i + dl..j, flag);
                        mark(st, i..i + dl, MARKER);
                        mark(st, j..j + dl, MARKER);
                        inline(text, i + dl, j, st);
                        i = j + dl;
                        continue;
                    }
                }
                i += dl;
                continue;
            }
            b'!' if i + 1 < e && b[i + 1] == b'[' => {
                if let Some(span) = image_at(text, i).filter(|span| span.end <= e) {
                    mark(st, i..i + 2, MARKER);
                    mark(st, span.alt.end..span.end, MARKER);
                    inline(text, span.alt.start, span.alt.end, st);
                    i = span.end;
                    continue;
                }
            }
            b'[' => {
                // A [[note link]]: the title is the link, its brackets are syntax.
                if i + 1 < e && b[i + 1] == b'[' {
                    if let Some(close) = text[i + 2..e].find("]]").map(|k| i + 2 + k) {
                        if close > i + 2 && !text[i + 2..close].contains('[') {
                            mark(st, i + 2..close, NOTE_LINK);
                            mark(st, i..i + 2, MARKER);
                            mark(st, close..close + 2, MARKER);
                            i = close + 2;
                            continue;
                        }
                    }
                }
                if let Some(close) = find_byte(b, i + 1, e, b']') {
                    if close + 1 < e && b[close + 1] == b'(' {
                        if let Some(paren) = find_byte(b, close + 2, e, b')') {
                            mark(st, i + 1..close, LINK);
                            mark(st, i..i + 1, MARKER);
                            mark(st, close..paren + 1, MARKER);
                            i = paren + 1;
                            continue;
                        }
                    }
                }
            }
            b'h' | b'f'
                if (i == s || b[i - 1].is_ascii_whitespace() || b[i - 1] == b'(')
                    && (text[i..e].starts_with("https://")
                        || text[i..e].starts_with("http://")
                        || text[i..e].starts_with("file://")) =>
            {
                let end = (i..e).find(|&j| b[j].is_ascii_whitespace()).unwrap_or(e);
                mark(st, i..end, LINK);
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
}

fn find_byte(b: &[u8], from: usize, to: usize, needle: u8) -> Option<usize> {
    (from..to).find(|&j| b[j] == needle)
}

fn find_closer(b: &[u8], from: usize, to: usize, c: u8, dl: usize) -> Option<usize> {
    let mut j = from + 1;
    while j + dl <= to {
        let matches = b[j..j + dl].iter().all(|&x| x == c);
        let single_ok = dl == 2 || j + 1 >= to || b[j + 1] != c;
        if matches && single_ok && !b[j - 1].is_ascii_whitespace() {
            return Some(j);
        }
        j += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link_at(line: &str, col: usize) -> Option<&str> {
        link_span(line, col).map(|(_, url)| url)
    }

    #[test]
    fn note_links() {
        let t = "see [[Release v2.4]] and [docs](https://x.dev)";
        let st = style(t);
        let title = t.find("Release").unwrap();
        assert!(st[title] & NOTE_LINK != 0, "the title reads as a note link");
        assert_eq!(st[title] & LINK, 0, "not as a web link");
        assert!(st[t.find("docs").unwrap()] & LINK != 0 && st[t.find("docs").unwrap()] & NOTE_LINK == 0);
        assert!(st[t.find("[[").unwrap()] & MARKER != 0, "the brackets are syntax");
        assert_eq!(note_link_at(t, title + 3), Some("Release v2.4"));
        assert_eq!(note_link_at(t, t.find("[[").unwrap()), Some("Release v2.4"));
        assert_eq!(note_link_at(t, 1), None);
        assert_eq!(link_at(t, t.find("docs").unwrap()), Some("https://x.dev"), "web links still work beside them");
        assert_eq!(note_link_at("[[]] [[ ]]", 1), None, "an empty link goes nowhere");
        assert_eq!(note_link_at("[[open", 2), None);
        assert_eq!(note_link_span(t, title).map(|(r, _)| &t[r]), Some("[[Release v2.4]]"));
        assert_eq!(link_span(t, t.find("docs").unwrap()).map(|(r, _)| &t[r]), Some("[docs](https://x.dev)"));
        let bare = "see https://x.dev/a. ok";
        assert_eq!(link_span(bare, 6).map(|(r, _)| &bare[r]), Some("https://x.dev/a"));
        assert_eq!(link_at(bare, bare.rfind('.').unwrap()), None, "trailing punctuation is not the link");
        assert_eq!(link_at(bare, bare.len()), None, "the end of the line is not the link");
        assert_eq!(link_at("https://x.dev", 13), None, "empty space past a bare link is not the link");
        assert_eq!(style("[[open")[2] & (LINK | NOTE_LINK), 0, "an unclosed link is plain text");
    }

    #[test]
    fn text_colours_callouts_links() {
        let t = "a {red: late} and {blue:ok} but {nope: x} {red: }";
        let found: Vec<(&str, &str)> =
            text_colors(t).iter().map(|h| (&t[h.text.clone()], &t[h.open.clone()])).collect();
        assert_eq!(found, [("late", "{red: "), ("ok", "{blue:")]);
        assert!(is_callout("> 💡 Tip"));
        assert!(!is_callout("> just a quote"));
        let line = "see [docs](https://x.dev/a) or https://y.dev, and [f](file:///etc)";
        assert_eq!(link_at(line, 6), Some("https://x.dev/a"));
        assert_eq!(link_at(line, line.find("y.dev").unwrap()), Some("https://y.dev"));
        assert_eq!(link_at(line, line.find("[f]").unwrap() + 1), Some("file:///etc"), "file links");
        assert_eq!(link_at(line, 1), None);
        let file = "clip at file:///C:/videos/a.mp4";
        assert_eq!(link_at(file, file.find("file").unwrap()), Some("file:///C:/videos/a.mp4"));
        assert!(style(file)[file.find("file").unwrap()] & LINK != 0, "a bare file link is styled");
        let win = "open file:///C:\\path\\to\\file.mp4";
        assert_eq!(link_at(win, win.find("C:").unwrap()), Some("file:///C:\\path\\to\\file.mp4"));
        // A to-do's box is not the start of a link, even with one later on the line.
        let todo = "- [ ] buy [milk](https://shop.dev)";
        assert_eq!(link_at(todo, todo.find("buy").unwrap()), None);
        assert_eq!(link_at(todo, todo.find("milk").unwrap()), Some("https://shop.dev"));
        assert_eq!(link_at("[a [b] c](https://x.dev)", 2), Some("https://x.dev"), "nested text");
        assert_eq!(strip_marks("==green:Won== and {red: late}"), "Won and late");
    }

    #[test]
    fn images_do_not_conflict_with_links() {
        let line = "![shot](https://x.dev/a.png) then [docs](https://y.dev)";
        let found = images(line);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].url, "https://x.dev/a.png");
        assert_eq!(&line[found[0].alt.clone()], "shot");
        assert_eq!(link_at(line, line.find("shot").unwrap()), None, "an image is not an openable link");
        assert_eq!(link_at(line, found[0].end), None);
        assert_eq!(link_at(line, line.find("docs").unwrap()), Some("https://y.dev"), "links still work");
        let st = style(line);
        assert_eq!(st[line.find("shot").unwrap()] & LINK, 0, "alt text is not link coloured");
        assert_ne!(st[line.find('!').unwrap()] & MARKER, 0, "syntax is a dimmed marker");

        let local = "![pic](file:///C:\\Users\\me\\Pictures\\Gatcha System.png)";
        assert_eq!(images(local)[0].url, "file:///C:\\Users\\me\\Pictures\\Gatcha System.png");
        assert_eq!(image_line_text(local).as_deref(), Some("pic"));
        assert_eq!(image_line_text("![a](u.png) ![b](v.png)").as_deref(), Some("a · b"));
        assert_eq!(image_line_text("see ![a](u.png)"), None);
        assert_eq!(image_line_text("![a] (u.png)"), None, "no image without ](");
        assert!(images("\\![a](u.png)").is_empty(), "escaped image syntax stays text");

        let svg = "![placeholder](https://placehold.co/600x400/EEE/31343C)";
        assert_eq!(image_line_text(svg).as_deref(), Some("placeholder"));
        assert!(image_url_ok("https://placehold.co/600x400/EEE/31343C"));
        assert!(!image_url_ok("ftp://x.dev/a.png"));
    }

    #[test]
    fn audio_embeds_share_image_syntax() {
        assert_eq!(audio_ext("https://x.dev/a.MP3?download=1"), Some("mp3"));
        assert_eq!(audio_ext("file:///C:/Music/a.flac"), Some("flac"));
        assert!(is_audio_url("https://x.dev/a.ogg#t=10") && is_audio_url("https://x.dev/a.wav"));
        assert!(!is_audio_url("https://x.dev/a.png"));
        assert!(!is_audio_url("https://x.dev/a.mp3.png"));
        assert!(!is_audio_url("https://x.dev/a.mp3/"));
        assert_eq!(audio_line_text("![Episode](https://x.dev/a.mp3)").as_deref(), Some("Episode"));
        assert_eq!(audio_line_text("![a](https://x.dev/a.ogg) ![b](c.flac)").as_deref(), Some("a · b"));
        assert_eq!(audio_line_text("listen ![a](https://x.dev/a.mp3)"), None);
        assert_eq!(audio_line_text("[a](https://x.dev/a.mp3)"), None, "a normal link stays a link");
        assert_eq!(audio_line_text("![a](https://x.dev/a.png)"), None, "pictures are not audio");
    }

    #[test]
    fn paste_turns_a_selection_into_a_link() {
        assert_eq!(
            paste_link("docs", "https://x.dev/a").as_deref(),
            Some("[docs](https://x.dev/a)"),
            "the selection becomes the link text"
        );
        assert_eq!(paste_link("mail", "  mailto:a@b.c\n").as_deref(), Some("[mail](mailto:a@b.c)"), "trimmed");
        assert_eq!(paste_link("docs", "two words"), None, "not one address");
        assert_eq!(paste_link("clip", "file:///C:/videos/a.mp4").as_deref(), Some("[clip](file:///C:/videos/a.mp4)"));
        assert_eq!(paste_link("docs", "ftp://x.dev"), None, "only web, mail and file links");
        assert_eq!(paste_link("docs", "https://"), None, "an address needs a host");
        assert_eq!(paste_link("two\nlines", "https://x.dev"), None, "a label cannot span lines");
        assert_eq!(paste_link("a [b]", "https://x.dev"), None, "brackets break the label");
        assert_eq!(paste_link("", "https://x.dev"), None, "nothing selected");
    }

    #[test]
    fn plain_paths_become_file_links() {
        assert_eq!(
            path_file_url(r"C:\path\to\file.mp4").as_deref(),
            Some("file:///C:/path/to/file.mp4"),
            "a Windows drive path"
        );
        assert_eq!(path_file_url("C:/path/to/folder").as_deref(), Some("file:///C:/path/to/folder"));
        assert_eq!(
            path_file_url("\"C:\\path\\to\\file.mp4\"").as_deref(),
            Some("file:///C:/path/to/file.mp4"),
            "Explorer's Copy as path quotes it"
        );
        assert_eq!(
            path_file_url(r"\\server\share\a b.mp4").as_deref(),
            Some("file://server/share/a%20b.mp4"),
            "a network share, with its space encoded"
        );
        assert_eq!(path_file_url("/home/me/a b.md").as_deref(), Some("file:///home/me/a%20b.md"));
        assert_eq!(
            path_file_url(r"C:\a\#b?.mp4").as_deref(),
            Some("file:///C:/a/%23b%3F.mp4"),
            "URL syntax in a name is encoded"
        );
        assert_eq!(path_file_url("not a path"), None);
        assert_eq!(path_file_url("C:relative"), None, "a drive path needs its separator");
        assert_eq!(path_file_url("https://x.dev/a"), None);
        assert_eq!(path_file_url("   "), None);
    }

    #[test]
    fn pasting_paths_respects_selection_and_setting() {
        assert_eq!(paste_text(None, r"C:\a\b.mp4".into(), true), "file:///C:/a/b.mp4");
        assert_eq!(
            paste_text(Some("the clip"), r"C:\a\b.mp4".into(), true),
            "[the clip](file:///C:/a/b.mp4)",
            "the selection becomes the link text, as with any other address"
        );
        assert_eq!(paste_text(None, r"C:\a\b.mp4".into(), false), r"C:\a\b.mp4", "turn the feature off");
        assert_eq!(paste_text(Some("docs"), "https://x.dev".into(), true), "[docs](https://x.dev)");
        assert_eq!(
            paste_text(Some("a [b]"), r"C:\a\b.mp4".into(), true),
            "file:///C:/a/b.mp4",
            "a label with brackets cannot be a link, so the address is pasted"
        );
    }

    #[test]
    fn highlights_with_and_without_colour() {
        let text = "a ==big== and ==red:urgent== but == not == or ==blue:==\nx ==sky:y==";
        let found: Vec<(&str, &str, usize)> =
            highlights(text).iter().map(|h| (&text[h.text.clone()], &text[h.open.clone()], h.color)).collect();
        assert_eq!(found, [("big", "==", 0), ("urgent", "==red:", 8), ("blue:", "==", 0), ("sky:y", "==", 0)]);
    }

    #[test]
    fn tables() {
        let row = "| Deal | Stage | `a|b` |";
        let pipes = table_pipes(row).unwrap();
        assert_eq!(pipes.len(), 4, "the pipe inside code is text");
        let cells: Vec<&str> = table_cells(row, &pipes).into_iter().map(|r| &row[r]).collect();
        assert_eq!(cells, ["Deal", "Stage", "`a|b`"]);
        // No trailing divider: the last cell runs to the end of the line.
        let row = "| a |  b";
        let cells: Vec<&str> = table_cells(row, &table_pipes(row).unwrap()).into_iter().map(|r| &row[r]).collect();
        assert_eq!(cells, ["a", "b"]);
        assert!(table_pipes("no | table").is_none());
        assert!(table_pipes("| lonely").is_none());
        assert!(is_table_separator("| --- | :--: |"));
        assert!(!is_table_separator("| a | b |"));
    }

    #[test]
    fn checklist_line() {
        let info = line_info("  - [x] done");
        assert_eq!(info.marker_end, 4);
        assert_eq!(info.checkbox, Some((4, true)));
        assert_eq!(info.content_start("  - [x] done"), 8);
    }

    #[test]
    fn ordered_line() {
        let info = line_info("12. item");
        assert_eq!(info.ordered, Some(12));
        assert_eq!(info.marker_end, 4);
    }

    #[test]
    fn inline_styles() {
        let t = "a **b** *c* `d` ~~e~~";
        let st = style(t);
        assert!(st[4] & BOLD != 0 && st[2] & MARKER != 0);
        assert!(st[9] & ITALIC != 0);
        assert!(st[13] & CODE != 0);
        assert!(st[18] & STRIKE != 0);
    }

    #[test]
    fn snake_case_is_not_italic() {
        let st = style("my_var_name");
        assert!(st.iter().all(|f| f & ITALIC == 0));
    }

    #[test]
    fn fence_spans_lines() {
        let st = style("```\n*x*\n```\n*y*");
        assert!(st[4] & CODE != 0 && st[5] & ITALIC == 0);
        assert!(st[13] & ITALIC != 0);
    }

    #[test]
    fn runs_tile_the_text() {
        let text = "# Title\nplain **b**";
        let flags = style(text);
        assert_eq!(flags.len(), text.len());
        let runs = runs(&flags);
        assert_eq!(runs.first().map(|r| r.0.start), Some(0));
        assert_eq!(runs.last().map(|r| r.0.end), Some(text.len()));
        assert!(runs.windows(2).all(|w| w[0].0.end == w[1].0.start && w[0].1 != w[1].1));
        assert_eq!(heading_level(flags[2]), 1);
        assert_eq!(heading_level(flags[9]), 0);
    }
}
