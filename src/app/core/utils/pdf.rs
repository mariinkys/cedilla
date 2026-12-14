// SPDX-License-Identifier: GPL-3.0

//! PDF export: Markdown -> Typst markup -> PDF, entirely in-process.
//!
//! Every piece of user text is emitted as a Typst *string literal* (`#"..."`), and
//! structure is expressed with function calls (`#heading`, `#strong`, `#list`, ...),
//! so nothing the user writes can ever be interpreted as Typst syntax.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// Same flavour as the preview (comrak with strikethrough, tasklist, table,
/// superscript and subscript), plus footnotes.
fn markdown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_SUPERSCRIPT
        | Options::ENABLE_SUBSCRIPT
}

/// Matches an HTML comment or a single tag.
static HTML_TOKEN_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?s)<!--.*?-->|<[^>]*>").unwrap());

static HTML_ATTR_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#"(?i)\b([a-z-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap()
});

/// Matches block-level HTML tags (opening or closing), which start a new
/// paragraph with its own text direction inside an HTML block.
static HTML_BLOCK_TAG_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)^</?(p|div|h[1-6]|li|ul|ol|blockquote|center|section|article|header|footer|table|tr|td|th|details|summary|pre|dl|dt|dd)\b",
    )
    .unwrap()
});

/// Placeholder for footnote references, swapped for `#footnote[...]` once all
/// definitions (usually at the end of the document) have been converted.
const FOOTNOTE_MARK: char = '\u{E000}';

pub async fn export_pdf(
    file_path: Option<PathBuf>,
    file_content: String,
    file_destination_path: String,
) -> Result<(), anywho::Error> {
    let (title, base_dir) = match &file_path {
        Some(path) => {
            let title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Document")
                .to_string();
            (title, path.parent().unwrap_or(Path::new(".")).to_path_buf())
        }
        None => ("Document".to_string(), PathBuf::from(".")),
    };

    // Load every referenced image up front (local files and http(s) URLs).
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| anywho::anywho!("{e}"))?;
    let mut images = HashMap::new();
    for url in collect_image_urls(&file_content) {
        if let Some(image) = load_image(&client, &url, &base_dir).await {
            images.insert(url, image);
        }
    }

    // Typst compilation
    let pdf_bytes = tokio::task::spawn_blocking(move || {
        let (body, files) = Converter::new(images).convert(&file_content);
        let source = format!("{}{body}", preamble(&title));
        frostmark::render_typst_pdf(source, files)
    })
    .await
    .map_err(|e| anywho::anywho!("{e}"))?
    .map_err(|e| anywho::anywho!("PDF export failed: {e}"))?;

    tokio::fs::write(file_destination_path, pdf_bytes)
        .await
        .map_err(|e| anywho::anywho!("{e}"))?;

    Ok(())
}

/// Document-wide styling
fn preamble(title: &str) -> String {
    format!(
        r##"#set document(title: {title})
            #set page(paper: "a4", margin: 2cm, numbering: "1")
            #set text(size: 11pt)
            #show link: set text(fill: rgb("#1a5fb4"))
            #show raw: set text(dir: ltr)
            #show raw.where(block: true): block.with(fill: luma(245), inset: 8pt, radius: 3pt, width: 100%)
            #show quote.where(block: true): it => context {{
                let side = if text.dir == rtl {{ "right" }} else {{ "left" }}
                block(stroke: ((side): 2pt + luma(180)), inset: ((side): 10pt, y: 4pt), it.body)
            }}
            #set table(stroke: 0.5pt + luma(180), inset: 6pt)
            #show table.cell.where(y: 0): strong
        "##,
        title = lit(title)
    )
}

struct LoadedImage {
    ext: &'static str,
    bytes: Vec<u8>,
}

/// Every image URL referenced by the document, from Markdown and from HTML `<img>` tags.
fn collect_image_urls(markdown: &str) -> HashSet<String> {
    let mut urls = HashSet::new();
    for event in Parser::new_ext(markdown, markdown_options()) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                urls.insert(dest_url.to_string());
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                for tag in HTML_TOKEN_RE.find_iter(&html) {
                    if let Some(src) = img_attrs(tag.as_str()).map(|(src, _)| src) {
                        urls.insert(src);
                    }
                }
            }
            _ => {}
        }
    }
    urls
}

async fn load_image(client: &reqwest::Client, url: &str, base_dir: &Path) -> Option<LoadedImage> {
    let bytes = if url.starts_with("http://") || url.starts_with("https://") {
        let response = client.get(url).send().await.ok()?.error_for_status().ok()?;
        response.bytes().await.ok()?.to_vec()
    } else {
        let path = if url.starts_with("file://") {
            url::Url::parse(url).ok()?.to_file_path().ok()?
        } else {
            let decoded = percent_encoding::percent_decode_str(url)
                .decode_utf8()
                .ok()?;
            let path = Path::new(decoded.as_ref());
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                base_dir.join(path)
            }
        };
        tokio::fs::read(path).await.ok()?
    };

    let ext = sniff_image_format(&bytes)?;
    Some(LoadedImage { ext, bytes })
}

/// Detects the format from the file contents (URLs often have no extension).
fn sniff_image_format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG") {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF8") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).contains("<svg") {
        Some("svg")
    } else {
        None
    }
}

/// `(src, alt)` if `tag` is an `<img>` tag with a `src`.
fn img_attrs(tag: &str) -> Option<(String, String)> {
    let lower = tag.to_ascii_lowercase();
    if !(lower.starts_with("<img ") || lower.starts_with("<img\n") || lower.starts_with("<img\t")) {
        return None;
    }
    let mut src = None;
    let mut alt = String::new();
    for cap in HTML_ATTR_RE.captures_iter(tag) {
        let value = cap
            .get(2)
            .or(cap.get(3))
            .or(cap.get(4))
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        match cap[1].to_ascii_lowercase().as_str() {
            "src" => src = Some(value),
            "alt" => alt = value,
            _ => {}
        }
    }
    src.map(|src| (src, alt))
}

/// The `dir` attribute of an HTML tag: `Some(Some(true))` for `rtl`,
/// `Some(Some(false))` for `ltr`, `Some(None)` for `auto` and `None` if the tag
/// has none.
fn html_dir_attr(tag: &str) -> Option<Option<bool>> {
    HTML_ATTR_RE.captures_iter(tag).find_map(|cap| {
        if !cap[1].eq_ignore_ascii_case("dir") {
            return None;
        }
        let value = cap.get(2).or(cap.get(3)).or(cap.get(4))?.as_str();
        match value.to_ascii_lowercase().as_str() {
            "rtl" => Some(Some(true)),
            "ltr" => Some(Some(false)),
            "auto" => Some(None),
            _ => None,
        }
    })
}

fn decode_entities(text: &str) -> String {
    text.replace("&nbsp;", "\u{A0}")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// A Typst string literal with everything escaped.
fn lit(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A fenced block whose text is being collected.
enum Block {
    Code(String),
    Typst,
    Mermaid,
}

/// A block whose text direction is worked out from its first strong
/// character, like HTML `dir="auto"` and the preview do.
struct DirFrame {
    /// Position in `out` where the block's markup starts
    start: usize,
    /// `Some(true)` once the block is known to be right-to-left
    rtl: Option<bool>,
    /// Unicode isolate nesting, carried across text events
    isolate_depth: usize,
}

struct Converter {
    out: String,
    /// Loaded images by URL; moved into `files` the first time they are used.
    images: HashMap<String, LoadedImage>,
    /// URL: virtual path of an image already added to `files`
    image_paths: HashMap<String, String>,
    /// Virtual path: bytes, handed to the Typst world
    files: HashMap<String, Vec<u8>>,
    /// Text of the current code block or image alt text
    buf: String,
    block: Option<Block>,
    /// URL of the image whose alt text is being collected
    image: Option<String>,
    footnote_ids: HashMap<String, usize>,
    footnote_bodies: Vec<Option<String>>,
    /// (footnote id, position in `out` where its definition starts)
    footnote_def: Option<(usize, usize)>,
    /// Blocks whose direction is being detected, innermost last
    dirs: Vec<DirFrame>,
    /// How many lists we are inside. A list takes one direction for all of
    /// its items (as in the preview), so nothing inside it is detected again.
    list_depth: usize,
    /// Whether the current HTML block has a direction frame
    html_frame: bool,
    /// `dir` attributes of the open block-level HTML tags (see
    /// [`html_dir_attr`]). Kept across HTML blocks, so Markdown between
    /// `<div dir="rtl">` and `</div>` gets that direction too.
    html_dirs: Vec<Option<Option<bool>>>,
}

impl Converter {
    fn new(images: HashMap<String, LoadedImage>) -> Self {
        Self {
            out: String::new(),
            images,
            image_paths: HashMap::new(),
            files: HashMap::new(),
            buf: String::new(),
            block: None,
            image: None,
            footnote_ids: HashMap::new(),
            footnote_bodies: Vec::new(),
            footnote_def: None,
            dirs: Vec::new(),
            list_depth: 0,
            html_frame: false,
            html_dirs: Vec::new(),
        }
    }

    fn convert(mut self, markdown: &str) -> (String, HashMap<String, Vec<u8>>) {
        for event in Parser::new_ext(markdown, markdown_options()) {
            self.event(event);
        }

        // Resolve footnote references now that every definition is known.
        let mut out = std::mem::take(&mut self.out);
        let ids: Vec<(String, usize)> = self.footnote_ids.drain().collect();
        for (label, id) in ids {
            let replacement = match self.footnote_bodies.get(id).cloned().flatten() {
                Some(body) => format!("#footnote[{body}];"),
                None => format!("#{};", lit(&format!("[^{label}]"))),
            };
            out = out.replace(&format!("{FOOTNOTE_MARK}{id}{FOOTNOTE_MARK}"), &replacement);
        }

        (out, self.files)
    }

    fn add_file(&mut self, ext: &str, bytes: Vec<u8>) -> String {
        let path = format!("/__assets/{}.{ext}", self.files.len());
        self.files.insert(path.clone(), bytes);
        path
    }

    /// Starts a block whose direction is detected from its text. Inside a
    /// list it does nothing: the list's direction applies.
    fn open_dir(&mut self) -> bool {
        if self.list_depth > 0 {
            return false;
        }
        // The nearest open HTML tag with a `dir` attribute sets the direction;
        // with none (or `dir="auto"`) it is detected from the text.
        let explicit = self.html_dirs.iter().rev().find_map(|d| *d).flatten();
        self.dirs.push(DirFrame {
            start: self.out.len(),
            rtl: explicit,
            isolate_depth: 0,
        });
        true
    }

    /// Ends the innermost block, wrapping it in `#text(dir: rtl)[...]` if its
    /// first strong character is right-to-left. Typst doesn't detect the
    /// direction itself: it takes it from `lang`, which defaults to English.
    fn close_dir(&mut self) {
        if let Some(frame) = self.dirs.pop()
            && frame.rtl == Some(true)
        {
            self.out.insert_str(frame.start, "#text(dir: rtl)[");
            self.out.push(']');
        }
    }

    /// Feeds text to the open blocks whose direction isn't known yet.
    fn observe_dir(&mut self, text: &str) {
        for frame in self.dirs.iter_mut().filter(|f| f.rtl.is_none()) {
            frame.rtl = frostmark::strong_direction(text, &mut frame.isolate_depth);
        }
    }

    fn text(&mut self, text: &str) {
        self.observe_dir(text);
        self.out.push('#');
        self.out.push_str(&lit(text));
        // Ends the expression, so following markup can't be parsed as part of it.
        self.out.push(';');
    }

    fn code_block(&mut self, lang: &str, code: &str) {
        let lang = if lang.is_empty() {
            "none".to_string()
        } else {
            lit(lang)
        };
        self.out.push_str(&format!(
            "\n#raw(block: true, lang: {lang}, {})\n",
            lit(code.trim_end_matches('\n'))
        ));
    }

    fn image(&mut self, url: &str, alt: &str) {
        let path = match self.image_paths.get(url) {
            Some(path) => Some(path.clone()),
            None => match self.images.remove(url) {
                Some(image) => {
                    let path = self.add_file(image.ext, image.bytes);
                    self.image_paths.insert(url.to_string(), path.clone());
                    Some(path)
                }
                None => None,
            },
        };

        match path {
            // Typst shrinks images wider than the page on its own.
            Some(path) => {
                self.out
                    .push_str(&format!("#box(image({}, alt: {}));", lit(&path), lit(alt)))
            }
            None => self.text(alt),
        }
    }

    /// Raw HTML: `<img>`, `<br>` and `<hr>` are kept, other tags dropped (their text is kept).
    /// In HTML blocks, block-level tags also start a new paragraph, with the
    /// direction from their `dir` attribute or else from their text.
    fn html(&mut self, html: &str, block: bool) {
        let mut last = 0;
        for token in HTML_TOKEN_RE.find_iter(html) {
            self.html_text(&html[last..token.start()]);
            last = token.end();

            let tag = token.as_str();
            let lower = tag.to_ascii_lowercase();
            if let Some((src, alt)) = img_attrs(tag) {
                self.image(&src, &alt);
            } else if lower.starts_with("<br") {
                self.out.push_str("#linebreak();");
            } else if lower.starts_with("<hr") {
                self.out
                    .push_str("\n#line(length: 100%, stroke: 0.5pt + luma(180))\n");
            } else if block && HTML_BLOCK_TAG_RE.is_match(tag) {
                self.html_block_tag(tag);
            }
        }
        self.html_text(&html[last..]);
    }

    /// A block-level tag inside an HTML block: ends the current paragraph and
    /// starts a new one, whose direction `open_dir` works out.
    fn html_block_tag(&mut self, tag: &str) {
        if tag.starts_with("</") {
            self.html_dirs.pop();
        } else {
            self.html_dirs.push(html_dir_attr(tag));
        }

        if !self.html_frame {
            self.out.push_str("\n\n");
            return;
        }

        self.close_dir();
        self.out.push_str("\n\n");
        self.open_dir();
    }

    fn html_text(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.text(&decode_entities(&collapsed));
    }

    fn footnote_id(&mut self, label: &str) -> usize {
        let next = self.footnote_ids.len();
        let id = *self.footnote_ids.entry(label.to_string()).or_insert(next);
        if self.footnote_bodies.len() <= id {
            self.footnote_bodies.resize(id + 1, None);
        }
        id
    }

    fn event(&mut self, event: Event) {
        // Inside a code block or an image, only collect text.
        if self.block.is_some() || self.image.is_some() {
            match event {
                Event::Text(text) | Event::Code(text) => return self.buf.push_str(&text),
                Event::SoftBreak | Event::HardBreak if self.image.is_some() => {
                    return self.buf.push(' ');
                }
                Event::End(TagEnd::CodeBlock) | Event::End(TagEnd::Image) => {}
                _ => return,
            }
        }

        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => self.text(&text),
            Event::Code(code) => {
                self.observe_dir(&code);
                self.out.push_str(&format!("#raw({});", lit(&code)));
            }
            Event::SoftBreak => self.out.push_str("#\" \";"),
            Event::HardBreak => self.out.push_str("#linebreak();"),
            Event::Rule => self
                .out
                .push_str("\n#line(length: 100%, stroke: 0.5pt + luma(180))\n"),
            Event::TaskListMarker(checked) => self.text(if checked { "☑ " } else { "☐ " }),
            Event::FootnoteReference(label) => {
                let id = self.footnote_id(&label);
                self.out
                    .push_str(&format!("{FOOTNOTE_MARK}{id}{FOOTNOTE_MARK}"));
            }
            Event::Html(html) => self.html(&html, true),
            Event::InlineHtml(html) => self.html(&html, false),
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Heading { level, .. } => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                self.open_dir();
                self.out.push_str(&format!("\n#heading(level: {level})["));
            }
            Tag::BlockQuote(_) => {
                self.open_dir();
                self.out.push_str("\n#quote(block: true)[");
            }
            Tag::Paragraph => {
                self.open_dir();
            }
            Tag::HtmlBlock => {
                self.html_frame = self.open_dir();
            }
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_string()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                self.buf.clear();
                self.block = Some(match lang.as_str() {
                    "typst" | "typ" => Block::Typst,
                    "mermaid" | "mmd" => Block::Mermaid,
                    _ => Block::Code(lang),
                });
            }
            Tag::List(start) => {
                // The whole list (nested lists included) gets the direction
                // of its first strong character.
                self.open_dir();
                self.list_depth += 1;
                match start {
                    Some(start) => self.out.push_str(&format!("\n#enum(start: {start}, ")),
                    None => self.out.push_str("\n#list("),
                }
            }
            Tag::Item => self.out.push('['),
            Tag::Table(alignments) => {
                let align: Vec<&str> = alignments
                    .iter()
                    .map(|a| match a {
                        Alignment::Center => "center",
                        Alignment::Right => "right",
                        Alignment::Left => "left",
                        // `start` follows each cell's own direction.
                        Alignment::None => "start",
                    })
                    .collect();
                self.out.push_str(&format!(
                    "\n#table(columns: {}, align: ({},), ",
                    align.len(),
                    align.join(", ")
                ));
            }
            Tag::TableHead => self.out.push_str("table.header("),
            Tag::TableCell => {
                // Columns keep their left-to-right order, as in the preview;
                // each cell gets its own direction.
                self.out.push('[');
                self.open_dir();
            }
            Tag::Emphasis => self.out.push_str("#emph["),
            Tag::Strong => self.out.push_str("#strong["),
            Tag::Strikethrough => self.out.push_str("#strike["),
            Tag::Superscript => self.out.push_str("#super["),
            Tag::Subscript => self.out.push_str("#sub["),
            Tag::Link { dest_url, .. } => {
                self.out.push_str(&format!("#link({})[", lit(&dest_url)));
            }
            Tag::Image { dest_url, .. } => {
                self.buf.clear();
                self.image = Some(dest_url.to_string());
            }
            Tag::FootnoteDefinition(label) => {
                let id = self.footnote_id(&label);
                self.footnote_def = Some((id, self.out.len()));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                if self.list_depth == 0 {
                    self.close_dir();
                }
                self.out.push_str("\n\n");
            }
            TagEnd::HtmlBlock => {
                if self.html_frame {
                    self.close_dir();
                }
                self.html_frame = false;
                self.out.push_str("\n\n");
            }
            TagEnd::Heading(_) | TagEnd::BlockQuote(_) => {
                self.out.push_str("]\n");
                if self.list_depth == 0 {
                    self.close_dir();
                }
            }
            TagEnd::CodeBlock => {
                let source = std::mem::take(&mut self.buf);
                match self.block.take() {
                    Some(Block::Code(lang)) => self.code_block(&lang, &source),
                    Some(Block::Typst) => self.typst_block(source.trim()),
                    Some(Block::Mermaid) => self.mermaid_block(source.trim()),
                    None => {}
                }
            }
            TagEnd::List(_) => {
                self.out.push_str(")\n");
                self.list_depth -= 1;
                if self.list_depth == 0 {
                    self.close_dir();
                }
            }
            TagEnd::Table => self.out.push_str(")\n"),
            TagEnd::Item => self.out.push_str("],"),
            TagEnd::TableCell => {
                if self.list_depth == 0 {
                    self.close_dir();
                }
                self.out.push_str("],");
            }
            TagEnd::TableHead => self.out.push_str("),"),
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::Link => self.out.push(']'),
            TagEnd::Image => {
                let alt = std::mem::take(&mut self.buf);
                if let Some(url) = self.image.take() {
                    self.image(&url, &alt);
                }
            }
            TagEnd::FootnoteDefinition => {
                if let Some((id, start)) = self.footnote_def.take() {
                    let body = self.out.split_off(start);
                    self.footnote_bodies[id] = Some(body.trim().to_string());
                }
            }
            _ => {}
        }
    }

    /// typst blocks: spliced in as real Typst (vector, same fonts) when they work
    /// inside the document; otherwise rendered on their own as before (PNG); if even
    /// that fails, shown as code. A broken block never breaks the whole export.
    fn typst_block(&mut self, source: &str) {
        let inline = format!("#align(center, box[\n{source}\n])");
        if frostmark::typst_compiles(&inline) {
            self.out.push_str(&format!("\n{inline}\n"));
        } else if let Some((png, width_pt)) = frostmark::render_typst_png(source, 11.0, 6.0) {
            let path = self.add_file("png", png);
            self.out.push_str(&format!(
                "\n#align(center, image({}, width: {width_pt:.1}pt))\n",
                lit(&path)
            ));
        } else {
            self.code_block("typst", source);
        }
    }

    /// mermaid blocks: embedded as a vector SVG (labels outlined), or shown as code.
    fn mermaid_block(&mut self, source: &str) {
        match frostmark::render_mermaid_svg(source) {
            Ok(svg) => {
                let path = self.add_file("svg", svg.into_bytes());
                self.out
                    .push_str(&format!("\n#align(center, image({}))\n", lit(&path)));
            }
            Err(_) => self.code_block("mermaid", source),
        }
    }
}
