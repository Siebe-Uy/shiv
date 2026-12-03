//! Mod descriptions to readable plain text.
//!
//! The catalog's descriptions are `GameBanana` HTML (`<br>`, lists, links,
//! spans, headings, embedded videos), a few are plain text with newlines and
//! a handful carry `BBCode`. The detail page shows text only: tags are dropped,
//! block elements become line breaks or paragraphs, list items get a bullet,
//! entities are decoded, and scripts, styles, embeds and images disappear with
//! their content. Link targets are never shown; the link text stays.

/// Longest description shown, in characters. The longest in the live catalog
/// is about 40,000 bytes of markup; a cap keeps the wrapped text cheap to lay
/// out on the software renderer.
pub const MAX_CHARS: usize = 12_000;

/// Elements whose content is dropped along with the tags.
const SKIP_CONTENT: [&str; 9] = [
    "script", "style", "iframe", "noscript", "template", "head", "title", "object", "svg",
];
/// Elements that end the current line.
const LINE_BREAK: [&str; 11] = [
    "div", "tr", "dd", "dt", "pre", "table", "section", "article", "ul", "ol", "dl",
];
/// Elements that stand as their own paragraph.
const PARAGRAPH: [&str; 9] = ["p", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "hr"];
/// Longest `BBCode` `=` value looked for (`[url=...]`, `[color=...]`). Values
/// beyond this (very long URLs) are dropped up to their `]` or first space.
const BB_VALUE_MAX: usize = 256;
/// Bytes searched for a `BBCode` tag's `]`: `[`, `/`, a name, `=`, the value, `]`.
const BB_WINDOW: usize = 1 + 1 + 8 + 1 + BB_VALUE_MAX + 1;
/// Bytes searched for an entity's `;` (`&thinsp;`, `&#x10FFFF;`).
const ENTITY_WINDOW: usize = 12;
/// `BBCode` tags that are recognised (others, like `[WIP]`, stay as text).
const BBCODE: [&str; 17] = [
    "b", "i", "u", "s", "url", "img", "list", "*", "quote", "size", "color", "center", "left",
    "right", "spoiler", "code", "font",
];

/// `BBCode` tags that end the current line in multi-line output.
const BBCODE_LINE_BREAK: [&str; 6] = ["list", "quote", "center", "left", "right", "code"];

fn contains_ascii_ci(list: &[&str], needle: &str) -> bool {
    list.iter().any(|entry| needle.eq_ignore_ascii_case(entry))
}

fn find_ascii_ci(haystack: &str, needle_lower: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    let first = *n.first()?;
    if h.len() < n.len() {
        return None;
    }
    let first_upper = first.to_ascii_uppercase();
    let mut i = 0;
    let limit = h.len() - n.len();
    while i <= limit {
        let b = h[i];
        if (b == first || b == first_upper) && h[i..i + n.len()].eq_ignore_ascii_case(n) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Plain text for a description: never contains markup, at most
/// [`MAX_CHARS`] characters (plus an ellipsis when cut).
#[must_use]
pub fn to_plain_text(raw: &str) -> String {
    parse_plain(raw, MAX_CHARS, false)
}

/// Plain text bounded to at most `max_chars` characters (plus an ellipsis when cut).
#[must_use]
pub fn to_plain_text_limited(raw: &str, max_chars: usize) -> String {
    parse_plain(raw, max_chars, false)
}

/// Single-line whitespace-collapsed blurb capped at `max_chars` visible characters,
/// returning `None` when the markup carries no visible text.
#[must_use]
pub fn compact_blurb(raw: &str, max_chars: usize) -> Option<String> {
    let text = parse_plain(raw, max_chars, true);
    (!text.is_empty()).then_some(text)
}

fn parse_plain(raw: &str, max_chars: usize, single_line: bool) -> String {
    if raw.is_empty() || max_chars == 0 {
        return String::new();
    }
    let html = !single_line && looks_like_html(raw);
    let mut out = Out::new(max_chars, raw.len(), single_line);
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() && out.chars <= max_chars {
        let b = bytes[i];
        if b.is_ascii_graphic() && !matches!(b, b'<' | b'[' | b'&') {
            let max_take = (max_chars + 1).saturating_sub(out.chars);
            let mut run = 1usize;
            while run < max_take
                && i + run < bytes.len()
                && bytes[i + run].is_ascii_graphic()
                && !matches!(bytes[i + run], b'<' | b'[' | b'&')
            {
                run += 1;
            }
            out.push_str_run(&raw[i..i + run], run);
            i += run;
            continue;
        }
        let rest = &raw[i..];
        let Some(c) = rest.chars().next() else { break };
        match c {
            '<' => {
                if let Some(next) = html_tag(raw, i, &mut out) {
                    i = next;
                    continue;
                }
                out.push('<');
            }
            '[' => {
                if let Some(next) = bbcode_tag(raw, i, &mut out) {
                    i = next;
                    continue;
                }
                out.push('[');
            }
            '&' => {
                if let Some((decoded, len)) = entity(rest) {
                    if let Some(d) = decoded {
                        out.text_char(d, html);
                    }
                    i += len;
                    continue;
                }
                out.push('&');
            }
            _ => out.text_char(c, html),
        }
        i += c.len_utf8();
    }
    out.finish()
}

/// True when the text uses HTML: then raw newlines are just whitespace.
fn looks_like_html(raw: &str) -> bool {
    let b = raw.as_bytes();
    b.windows(2).enumerate().any(|(i, w)| {
        w[0] == b'<'
            && (w[1].is_ascii_alphabetic()
                || (w[1] == b'/' && b.get(i + 2).is_some_and(u8::is_ascii_alphabetic)))
    })
}

struct Out {
    s: String,
    chars: usize,
    max_chars: usize,
    pending_space: bool,
    single_line: bool,
}

impl Out {
    fn new(max_chars: usize, raw_len: usize, single_line: bool) -> Self {
        Self {
            s: String::with_capacity(raw_len.min(max_chars).min(256)),
            chars: 0,
            max_chars,
            pending_space: false,
            single_line,
        }
    }

    fn flush_space(&mut self) {
        if self.pending_space && !self.s.is_empty() && !self.s.ends_with('\n') {
            self.s.push(' ');
            self.chars += 1;
        }
        self.pending_space = false;
    }

    fn push_str_run(&mut self, run: &str, char_count: usize) {
        self.flush_space();
        self.s.push_str(run);
        self.chars += char_count;
    }

    fn trailing_newlines(&self) -> usize {
        self.s.bytes().rev().take_while(|b| *b == b'\n').count()
    }

    /// A visible character; a pending space is written first, except at the
    /// start of a line.
    fn push(&mut self, c: char) {
        self.flush_space();
        self.s.push(c);
        self.chars += 1;
    }

    fn text_char(&mut self, c: char, html: bool) {
        match c {
            '\n' if !html && !self.single_line => self.line_break(),
            ' ' | '\t' | '\n' | '\r' | '\u{a0}' | '\u{2007}' | '\u{202f}' => {
                self.pending_space = true;
            }
            c if c.is_control() || is_format_char(c) => {}
            c => self.push(c),
        }
    }

    /// `<br>`: one more newline, at most a blank line in a row.
    fn line_break(&mut self) {
        if self.single_line {
            self.pending_space = true;
            return;
        }
        self.pending_space = false;
        if !self.s.is_empty() && self.trailing_newlines() < 2 {
            self.s.push('\n');
            self.chars += 1;
        }
    }

    /// End the line unless it already ended.
    fn end_line(&mut self) {
        if self.single_line {
            self.pending_space = true;
            return;
        }
        if self.trailing_newlines() == 0 {
            self.line_break();
        }
        self.pending_space = false;
    }

    /// A blank line before what follows.
    fn paragraph(&mut self) {
        if self.single_line {
            self.pending_space = true;
            return;
        }
        while !self.s.is_empty() && self.trailing_newlines() < 2 {
            self.line_break();
        }
        self.pending_space = false;
    }

    fn bullet(&mut self) {
        if self.single_line {
            self.pending_space = true;
        } else {
            self.end_line();
        }
        self.push('\u{2022}');
        self.pending_space = true;
    }

    fn finish(mut self) -> String {
        let end = self.s.trim_end().len();
        self.s.truncate(end);
        if self.chars <= self.max_chars {
            return self.s;
        }
        let cut = self
            .s
            .char_indices()
            .nth(self.max_chars)
            .map_or(self.s.len(), |(i, _)| i);
        let head = &self.s[..cut];
        let window = if self.single_line {
            (self.max_chars / 3).clamp(16, 200)
        } else {
            200
        };
        let new_end = match head.rfind(char::is_whitespace) {
            Some(ws) if ws > 0 && cut - ws < window => head[..ws].trim_end().len(),
            _ => head.trim_end().len(),
        };
        self.s.truncate(new_end);
        self.s.push('\u{2026}');
        self.s
    }
}

/// Handle an HTML tag, comment or declaration at `i` (a `<`). Returns the
/// index after it, or `None` when the `<` is plain text (`a < b`).
fn html_tag(raw: &str, i: usize, out: &mut Out) -> Option<usize> {
    let rest = &raw[i..];
    if rest.starts_with("<!--") {
        return Some(rest.find("-->").map_or(raw.len(), |e| i + e + 3));
    }
    let b = rest.as_bytes();
    let (closing, name_at) = match b.get(1) {
        Some(b'/') => (true, 2),
        Some(b'!' | b'?') => {
            return Some(rest.find('>').map_or(raw.len(), |e| i + e + 1));
        }
        _ => (false, 1),
    };
    if !b.get(name_at).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    // A tag cut off at the end of the text is dropped with what follows.
    let Some(len) = tag_end(rest) else {
        return Some(raw.len());
    };
    let end = i + len;
    let name_len = b[name_at..]
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric())
        .count();
    let name = &rest[name_at..name_at + name_len];
    if !closing && contains_ascii_ci(&SKIP_CONTENT, name) {
        let mut close_buf = [0u8; 16];
        close_buf[0] = b'<';
        close_buf[1] = b'/';
        for (dst, src) in close_buf[2..].iter_mut().zip(name.bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        let close_len = 2 + name.len().min(close_buf.len() - 2);
        let close = std::str::from_utf8(&close_buf[..close_len]).unwrap_or("");
        return Some(match find_ascii_ci(&raw[end..], close) {
            Some(at) => tag_end(&raw[end + at..]).map_or(raw.len(), |e| end + at + e),
            None => raw.len(),
        });
    }
    if name.eq_ignore_ascii_case("br") {
        out.line_break();
    } else if name.eq_ignore_ascii_case("li") {
        if closing {
            out.end_line();
        } else {
            out.bullet();
        }
    } else if contains_ascii_ci(&PARAGRAPH, name) {
        out.paragraph();
    } else if contains_ascii_ci(&LINE_BREAK, name) {
        out.end_line();
    } else if closing && (name.eq_ignore_ascii_case("td") || name.eq_ignore_ascii_case("th")) {
        out.pending_space = true;
    }
    Some(end)
}

/// Unicode format characters (category Cf) that are removed: bidi overrides
/// and isolates, zero-width spaces and joiners other than ZWNJ/ZWJ, soft
/// hyphen, BOM. Invisible, but able to reorder or hide the text around them.
/// Kept because real text needs them: ZWNJ and ZWJ (Persian, Indic scripts,
/// emoji sequences), LRM and RLM (they only mark direction and cannot
/// reorder a run like an override), and tag characters U+E0020..U+E007F
/// (subdivision flags such as England's).
fn is_format_char(c: char) -> bool {
    matches!(c,
        '\u{ad}'
        | '\u{600}'..='\u{605}'
        | '\u{61c}'
        | '\u{6dd}'
        | '\u{70f}'
        | '\u{180e}'
        | '\u{200b}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206f}'
        | '\u{feff}'
        | '\u{fff9}'..='\u{fffb}'
        | '\u{110bd}'
        | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0001}')
}

/// Length of a tag up to and including its `>`, skipping `>` inside quoted
/// attribute values. A quote only opens a value right after `=` (spaces
/// allowed), so an apostrophe in `<a title=it's>` or in text after a stray
/// `<b` does not swallow what follows. `None` when the tag never closes.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    let mut after_eq = false;
    let bytes = tag.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            match (quote, b) {
                (None, b'"' | b'\'') if after_eq => quote = Some(b),
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, b'>') => return Some(i + 1),
                (None, b'=') => after_eq = true,
                (None, c) if c.is_ascii_whitespace() => {}
                (None, _) => after_eq = false,
            }
            i += 1;
        } else if let Some(ch) = tag[i..].chars().next() {
            if quote.is_none() && !ch.is_whitespace() {
                after_eq = false;
            }
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    None
}

/// Handle a known `BBCode` tag at `i` (a `[`). `[img]...[/img]` drops its URL.
/// Every search is bounded or consumes what it scanned, so the whole
/// conversion stays linear however many `[` the text has.
fn bbcode_tag(raw: &str, i: usize, out: &mut Out) -> Option<usize> {
    let rest = &raw[i..];
    let b = rest.as_bytes();
    let window = &b[..b.len().min(BB_WINDOW)];
    let (name, closing, end) = if let Some(close) = window.iter().position(|c| *c == b']') {
        // `]` is ASCII, so `close` is a character boundary.
        let inner = &rest[1..close];
        let (closing, inner) = match inner.strip_prefix('/') {
            Some(s) => (true, s),
            None => (false, inner),
        };
        let name = inner.split('=').next().unwrap_or(inner);
        if !contains_ascii_ci(&BBCODE, name) || (closing && inner.contains('=')) {
            return None;
        }
        (name, closing, i + close + 1)
    } else {
        // No `]` close by: a known `[name=` with an overlong value (a long
        // URL) is dropped up to its `]`, or up to the first whitespace when
        // it never closes. A short value is not a tag.
        let name_len = b[1..]
            .iter()
            .take_while(|c| c.is_ascii_alphabetic())
            .count();
        let name = &rest[1..=name_len];
        if !contains_ascii_ci(&BBCODE, name) || b.get(1 + name_len) != Some(&b'=') {
            return None;
        }
        let value = &b[2 + name_len..];
        let stop = value
            .iter()
            .position(|c| *c == b']' || c.is_ascii_whitespace())
            .unwrap_or(value.len());
        if stop <= BB_VALUE_MAX {
            return None;
        }
        let closed = usize::from(value.get(stop) == Some(&b']'));
        (name, false, i + 2 + name_len + stop + closed)
    };
    if name.eq_ignore_ascii_case("img") && !closing {
        return Some(find_ascii_ci(&raw[end..], "[/img]").map_or(raw.len(), |at| end + at + 6));
    }
    if name == "*" {
        out.bullet();
    } else if contains_ascii_ci(&BBCODE_LINE_BREAK, name) {
        out.end_line();
    }
    Some(end)
}

/// Decode an entity at the start of `s`: `(Some(char), len)` for a known one,
/// `(None, len)` for one that decodes to nothing usable, `None` for text that
/// is not an entity (a lone `&`).
fn entity(s: &str) -> Option<(Option<char>, usize)> {
    let b = s.as_bytes();
    // A byte search: `;` is ASCII, so the index is a character boundary.
    let semi = b[..b.len().min(ENTITY_WINDOW)]
        .iter()
        .position(|c| *c == b';')?;
    let body = &s[1..semi];
    let len = semi + 1;
    if let Some(num) = body.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse::<u32>().ok()?,
        };
        let c = char::from_u32(code).filter(|c| *c != '\0');
        return Some((c, len));
    }
    let c = match body {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" | "ensp" | "emsp" | "thinsp" => ' ',
        "middot" => '\u{b7}',
        "bull" => '\u{2022}',
        "hellip" => '\u{2026}',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        "laquo" => '\u{ab}',
        "raquo" => '\u{bb}',
        "rarr" => '\u{2192}',
        "larr" => '\u{2190}',
        "copy" => '\u{a9}',
        "reg" => '\u{ae}',
        "trade" => '\u{2122}',
        "deg" => '\u{b0}',
        "times" => '\u{d7}',
        _ => return None,
    };
    Some((Some(c), len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaks_paragraphs_and_lists() {
        let raw = "Old money. New drip.<br><br>Mod includes:<br>- Outfits;<br>\n- Effects<br><br>";
        assert_eq!(
            to_plain_text(raw),
            "Old money. New drip.\n\nMod includes:\n- Outfits;\n- Effects"
        );
        let list = "Changed:<br><ul data-spread=\"false\"><li>Hero mode<br></li><li>Icons</li></ul><br>Done";
        assert_eq!(
            to_plain_text(list),
            "Changed:\n\u{2022} Hero mode\n\u{2022} Icons\n\nDone"
        );
        assert_eq!(
            to_plain_text("<h1>Title</h1><p>One</p><p>Two</p><hr>End"),
            "Title\n\nOne\n\nTwo\n\nEnd"
        );
        // No more than one blank line in a row.
        assert_eq!(to_plain_text("a<br><br><br><br>b"), "a\n\nb");
    }

    #[test]
    fn strips_tags_and_keeps_link_text() {
        let raw = r#"By <a class="MemberLink" href="https://gamebanana.com/members/1">ruineii</a>. <span class="RedColor">Do not </span>combine. <b>Bold</b> <font color="red">red</font><img src="x.png" alt="pic">"#;
        let text = to_plain_text(raw);
        assert_eq!(text, "By ruineii. Do not combine. Bold red");
        assert!(!text.contains("href") && !text.contains("gamebanana.com"));
        // A `>` inside an attribute does not end the tag.
        assert_eq!(to_plain_text(r#"<a title="a>b" href="x">Link</a>"#), "Link");
    }

    #[test]
    fn drops_scripts_styles_and_embeds() {
        let raw = r#"<h1><iframe width="560" src="https://www.youtube.com/embed/x"></iframe></h1><br><i>Ported voices</i><script>alert("<b>hi</b>")</script><STYLE>p{color:red}</STYLE> done<!-- note <b> -->!"#;
        let text = to_plain_text(raw);
        assert_eq!(text, "Ported voices done!");
        // An unclosed script swallows the rest rather than showing code.
        assert_eq!(to_plain_text("Keep<script>var a = 1;"), "Keep");
    }

    #[test]
    fn decodes_entities() {
        assert_eq!(
            to_plain_text(
                "Tom &amp; Jerry&nbsp;&lt;3 &quot;x&quot; &#39;y&#39; &#x2014; &middot; &rarr;"
            ),
            "Tom & Jerry <3 \"x\" 'y' \u{2014} \u{b7} \u{2192}"
        );
        // Unknown or broken entities stay as text; a decoded `<` is not a tag.
        assert_eq!(to_plain_text("a &bogus; b & c &#0; d"), "a &bogus; b & c d");
        assert_eq!(to_plain_text("&lt;b&gt;bold&lt;/b&gt;"), "<b>bold</b>");
    }

    #[test]
    fn plain_text_keeps_its_newlines() {
        assert_eq!(
            to_plain_text("Line one\r\nLine two\n\n\n\nLast  word\t!"),
            "Line one\nLine two\n\nLast word !"
        );
        assert_eq!(to_plain_text("a < b and c > d"), "a < b and c > d");
        assert_eq!(to_plain_text("   "), "");
        assert_eq!(to_plain_text(""), "");
    }

    #[test]
    fn bbcode_is_stripped_but_brackets_stay() {
        let raw = "[b]Bold[/b] [url=https://x.test]site[/url] [img]https://x.test/a.png[/img][list][*]one[*]two[/list] [WIP]";
        assert_eq!(
            to_plain_text(raw),
            "Bold site\n\u{2022} one\n\u{2022} two\n[WIP]"
        );
    }

    #[test]
    fn very_long_text_is_cut_at_a_word() {
        let raw = "word ".repeat(10_000) + "<br>tail";
        let text = to_plain_text(&raw);
        assert!(text.ends_with('\u{2026}'));
        assert!(text.chars().count() <= MAX_CHARS + 1);
        assert!(text.chars().count() > MAX_CHARS - 200);
        assert!(!text.contains("tail"));
        assert!(text.trim_end_matches('\u{2026}').ends_with("word"));
        // Huge input without spaces: cut at the limit, still bounded.
        let blob = "x".repeat(MAX_CHARS * 50);
        assert_eq!(to_plain_text(&blob).chars().count(), MAX_CHARS + 1);
        // Multi-byte characters are cut on a character boundary.
        let wide = "\u{e9}".repeat(MAX_CHARS + 10);
        assert_eq!(to_plain_text(&wide).chars().count(), MAX_CHARS + 1);
    }

    #[test]
    fn multibyte_text_near_brackets_and_ampersands() {
        // The search windows end inside a multi-byte character.
        let e = "\u{e9}".repeat(40);
        assert_eq!(to_plain_text(&format!("a &{e};")), format!("a &{e};"));
        assert_eq!(to_plain_text(&format!("a [{e}]")), format!("a [{e}]"));
        assert_eq!(
            to_plain_text("&amp;\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}"),
            "&\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}"
        );
        let pad = "x".repeat(super::BB_WINDOW - 4);
        assert_eq!(
            to_plain_text(&format!("[b{pad}\u{e9}\u{e9}]z")),
            format!("[b{pad}\u{e9}\u{e9}]z")
        );
    }

    #[test]
    fn long_bbcode_values() {
        let url = format!("https://x.test/{}", "a".repeat(150));
        assert_eq!(
            to_plain_text(&format!("[url={url}]site[/url] end")),
            "site end"
        );
        // Longer than the window: dropped up to its `]`.
        let long = format!("https://x.test/{}", "b".repeat(1000));
        assert_eq!(
            to_plain_text(&format!("go [url={long}]site[/url] now")),
            "go site now"
        );
        // Never closed: dropped up to the first space, the rest stays.
        assert_eq!(to_plain_text(&format!("go [url={long} now")), "go now");
        // A short unclosed value and unknown names are plain text.
        assert_eq!(to_plain_text("[size=3 big"), "[size=3 big");
        assert_eq!(
            to_plain_text(&format!("[note={long}]")),
            format!("[note={long}]")
        );
    }

    #[test]
    fn apostrophes_do_not_swallow_text() {
        assert_eq!(to_plain_text("<a title=it's>Link</a> after"), "Link after");
        assert_eq!(
            to_plain_text("I <3 it's <b>fine</b>, isn't it"),
            "I <3 it's fine, isn't it"
        );
        assert_eq!(to_plain_text("<a href = 'x>y'>ok</a>"), "ok");
    }

    #[test]
    fn format_characters_are_removed() {
        let raw =
            "safe\u{202e}txt.exe\u{202c} a\u{200b}b \u{2066}x\u{2069} &#x202E;y \u{feff}z\u{ad}";
        assert_eq!(to_plain_text(raw), "safetxt.exe ab x y z");
        // Isolates, other overrides and invisible operators go too.
        assert_eq!(
            to_plain_text("a\u{202a}b\u{202b}c\u{202d}d\u{2067}e\u{2068}f\u{2060}g\u{2062}h"),
            "abcdefgh"
        );
        // Kept: ZWNJ (Persian), ZWJ (emoji sequence), LRM/RLM, and the tag
        // characters of a subdivision flag.
        let persian = "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}";
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        let marks = "a\u{200e}b\u{200f}c";
        let england = "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}";
        for kept in [persian, family, marks, england] {
            assert_eq!(to_plain_text(kept), kept);
        }
    }

    /// Best of five conversions (load spikes only ever add time).
    fn best_time(raw: &str) -> std::time::Duration {
        (0..5)
            .map(|_| {
                let start = std::time::Instant::now();
                let text = to_plain_text(raw);
                let took = start.elapsed();
                assert!(text.chars().count() <= MAX_CHARS + 1);
                took
            })
            .min()
            .unwrap_or_default()
    }

    /// `slow < limit * base`, ignoring times too small to compare.
    fn within(slow: std::time::Duration, base: std::time::Duration, limit: u32) -> bool {
        let floor = std::time::Duration::from_millis(5);
        slow <= floor || slow < base.max(floor / limit) * limit
    }

    /// Many `[` and `&` with multi-byte text around them stay linear. With
    /// the old fixed windows, a window ending mid-character made every `&`
    /// or `[` scan the rest of the text (up to 12,000 times over 2 MB:
    /// seconds). Wall-clock bounds flaked under parallel load, so each input
    /// is timed against its ASCII twin, which never hit that fallback: the
    /// about the same time when linear (measured 1.0x in a debug build),
    /// over 8x with the old windows; the check fails above 3x.
    #[test]
    fn multibyte_markup_costs_the_same_as_ascii() {
        let pairs = [
            // Five-byte units, so the old fixed windows ended mid-character.
            ("&\u{e9}\u{e9}", "&eeee", 400_000),
            ("[\u{e9}\u{e9}", "[eeee", 400_000),
            ("[url=\u{e9}", "[url=ee", 300_000),
        ];
        for (unit, ascii, n) in pairs {
            let (raw, twin) = (unit.repeat(n), ascii.repeat(n));
            assert!(raw.len() >= 1_900_000 && raw.len() == twin.len());
            let (t, base) = (best_time(&raw), best_time(&twin));
            assert!(within(t, base, 3), "{t:?} vs ASCII {base:?} for {unit:?}");
        }
    }

    /// Inputs that are processed to the end (every byte is markup, nothing
    /// reaches the output cap) scale linearly: 4x the input within 8x the
    /// time (quadratic would be 16x).
    #[test]
    fn all_markup_inputs_scale_linearly() {
        let url = format!("[url=https://x.test/{}]", "c".repeat(300));
        let inputs: [(&str, usize); 2] = [(&url, 1_500), ("&#0;[b][/b]<i></i>", 27_500)];
        for (unit, n) in inputs {
            let (small, large) = (unit.repeat(n), unit.repeat(4 * n));
            assert!(large.len() >= 1_900_000, "{}", large.len());
            let (t1, t4) = (best_time(&small), best_time(&large));
            assert!(
                within(t4, t1, 8),
                "{t1:?} at 1x vs {t4:?} at 4x for {:?}...",
                &unit[..12]
            );
        }
    }

    #[test]
    fn never_shows_markup() {
        let raw = "<div><table><tr><td>a</td><td>b</td></tr></table></div><input type=checkbox><code>c</code><unclosed";
        let text = to_plain_text(raw);
        assert_eq!(text, "a b\nc");
    }

    #[test]
    fn compact_blurb_collapses_whitespace_and_stops_early() {
        assert_eq!(
            compact_blurb(
                "<h1>Title</h1><p>First line.</p><ul><li>One</li><li>Two</li></ul><SCRIPT>bad()</SCRIPT>",
                200
            )
            .as_deref(),
            Some("Title First line. \u{2022} One \u{2022} Two")
        );
        assert_eq!(compact_blurb("<img src=x.png>   <br> ", 200), None);
        let huge = format!(
            "<p>Hello world from Deadlock</p>{}",
            "<p>tail </p>".repeat(50_000)
        );
        let clipped = compact_blurb(&huge, 24).expect("non-empty");
        assert!(clipped.ends_with('\u{2026}'));
        assert!(clipped.chars().count() <= 25);
        assert!(clipped.starts_with("Hello world"));

        let limited = to_plain_text_limited("Line one<br>Line two<br>Line three", 12);
        assert_eq!(limited, "Line one\u{2026}");
        assert_eq!(to_plain_text_limited("anything", 0), "");
    }
}
