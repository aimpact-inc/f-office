//! Read queries, search, word count, and clipboard fragment export/import for [`super::EditableDoc`].

use f_office_xml::escaped;

use super::nodes::{
    BlockNode, BreakKind, ClipboardPayload, DocPosition, DocRange, EditRefusal, FindMatch,
    FindQuery, InlineNode, ParagraphNode, RunNode, RunProps, SelectionFormat, StoryId, TriState,
    VerticalAlign, WordCount,
};
use super::ops::{OrderedSpan, normalize_inlines, props_at_offset, split_inlines_at};
use super::parse::parse_ooxml_fragment;
use super::serialize::serialize_ooxml_fragment;
use super::{EditableDoc, ResolvedParaFormat, ResolvedRunFormat};

impl EditableDoc {
    /// Computes the resolved formatting snapshot across `range` (or at the caret when collapsed).
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or spans multiple stories.
    pub fn selection_format(&self, range: DocRange) -> Result<SelectionFormat, EditRefusal> {
        let span = self.validate_ordered_span(range)?;
        let mut resolved_runs = Vec::new();
        let mut resolved_paras = Vec::new();
        let mut active_link = None;

        for loc in self.span_paragraph_locs(span)? {
            let Ok(para) = self.paragraph_at_loc(span.story, loc) else {
                continue;
            };
            resolved_paras.push(self.style_context.resolve_para(&para.props));
            let from = if loc == span.start_loc {
                span.start_offset
            } else {
                0
            };
            let to = if loc == span.end_loc {
                span.end_offset
            } else {
                para.text_len()
            };
            let mut raw_samples = Vec::new();
            if range.is_collapsed() {
                raw_samples.push(props_at_offset(para, from));
                active_link = link_at_offset(para, from);
            } else {
                collect_run_samples(para, from, to, &mut raw_samples, &mut active_link);
                // The selection holds the mark of each paragraph that it crosses, as in Word.
                if loc.order_key() < span.end_loc.order_key() {
                    raw_samples.push(mark_run_props(para));
                }
            }
            for sample in &raw_samples {
                resolved_runs.push(self.style_context.resolve_run(&para.props, sample));
            }
        }

        Ok(build_selection_format(
            &resolved_runs,
            &resolved_paras,
            active_link,
        ))
    }

    /// Searches all editable paragraphs in `story` for `query`.
    #[must_use]
    pub fn find_all(&self, story: StoryId, query: &FindQuery) -> Vec<FindMatch> {
        if query.needle.is_empty() {
            return Vec::new();
        }
        let Some(tree) = self.stories.get(&story) else {
            return Vec::new();
        };
        let mut matches = Vec::new();
        for block in &tree.blocks {
            match block {
                BlockNode::Paragraph(para) => {
                    collect_para_matches(story, para, query, &mut matches);
                }
                BlockNode::Table(table) => {
                    for para in table.paragraphs() {
                        collect_para_matches(story, para, query, &mut matches);
                    }
                }
                BlockNode::Opaque(_) => {}
            }
        }
        matches
    }

    /// Computes word, character, paragraph, and line counts for the body (or `selection` if given).
    #[must_use]
    pub fn word_count(&self, selection: Option<DocRange>) -> WordCount {
        if let Some(range) = selection
            && !range.is_collapsed()
            && let Ok(payload) = self.export_clipboard(range)
        {
            return count_plain_text(&payload.plain_text);
        }
        let Some(body) = self.stories.get(&StoryId::Body) else {
            return WordCount::default();
        };
        let mut counts = WordCount {
            pages: 1,
            ..WordCount::default()
        };
        for block in &body.blocks {
            match block {
                BlockNode::Paragraph(para) => {
                    counts.paragraphs += 1;
                    let text = para.plain_text();
                    accumulate_text_counts(&text, &mut counts);
                }
                BlockNode::Table(table) => {
                    for para in table.paragraphs() {
                        counts.paragraphs += 1;
                        let text = para.plain_text();
                        accumulate_text_counts(&text, &mut counts);
                    }
                }
                BlockNode::Opaque(_) => {}
            }
        }
        counts
    }

    /// Exports `range` to a multi-format [`ClipboardPayload`] (OOXML fragment, HTML, plain text).
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or crosses stories.
    pub fn export_clipboard(&self, range: DocRange) -> Result<ClipboardPayload, EditRefusal> {
        let span = self.validate_ordered_span(range)?;
        let sliced = self.slice_paragraphs(span)?;
        let plain_lines: Vec<String> = sliced.iter().map(ParagraphNode::plain_text).collect();
        let plain_text = plain_lines.join("\r\n");
        let ooxml_fragment = (!sliced.is_empty()).then(|| serialize_ooxml_fragment(&sliced));
        let html = (!sliced.is_empty()).then(|| render_sanitized_html(&sliced));
        Ok(ClipboardPayload {
            ooxml_fragment,
            html,
            plain_text,
        })
    }

    /// Imports a [`ClipboardPayload`] at `range`, choosing OOXML fragment, then sanitized HTML,
    /// then plain text (or plain text directly when `plain_only` is true).
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal`] if `range` is invalid or targets an opaque/locked construct.
    pub fn import_clipboard(
        &mut self,
        range: DocRange,
        payload: &ClipboardPayload,
        plain_only: bool,
    ) -> Result<DocPosition, EditRefusal> {
        let initial_props = self.run_props_at_range_start(range);
        let caret = self.delete_range(range)?;
        if !plain_only {
            if let Some(xml) = &payload.ooxml_fragment {
                let parsed = parse_ooxml_fragment(xml);
                if !parsed.is_empty() {
                    return self.insert_parsed_paragraphs(caret, &parsed);
                }
            }
            if let Some(html) = &payload.html {
                let parsed = parse_sanitized_html(html);
                if !parsed.is_empty() {
                    return self.insert_parsed_paragraphs(caret, &parsed);
                }
            }
        }
        self.insert_multiline_plain(caret, &payload.plain_text, initial_props.as_ref())
    }

    /// Captures non-empty [`RunProps`] at the start of `range` before deletion so plain-text
    /// paste over a selection preserves the destination character formatting across every line.
    fn run_props_at_range_start(&self, range: DocRange) -> Option<RunProps> {
        let span = self.validate_ordered_span(range).ok()?;
        let para = self.paragraph_at_loc(span.story, span.start_loc).ok()?;
        let mut props = props_at_offset(para, span.start_offset);
        props.rpr_change = None;
        (!props.is_empty()).then_some(props)
    }

    /// Inserts plain text containing `\r\n` or `\n` paragraph breaks at `caret`, keeping
    /// `initial_props` on every pasted line (E48).
    fn insert_multiline_plain(
        &mut self,
        mut caret: DocPosition,
        text: &str,
        initial_props: Option<&RunProps>,
    ) -> Result<DocPosition, EditRefusal> {
        let normalized = text.replace("\r\n", "\n");
        let mut first = true;
        for line in normalized.split('\n') {
            if !first {
                caret = self.split_paragraph(caret)?;
            }
            first = false;
            if !line.is_empty() {
                caret = self.insert_text(caret, line, initial_props)?;
            }
        }
        Ok(caret)
    }

    /// Inserts rich parsed paragraphs at `caret`.
    fn insert_parsed_paragraphs(
        &mut self,
        mut caret: DocPosition,
        paras: &[ParagraphNode],
    ) -> Result<DocPosition, EditRefusal> {
        for (i, para) in paras.iter().enumerate() {
            if i > 0 {
                caret = self.split_paragraph(caret)?;
            }
            let loc = self.validate_editable_pos(caret)?;
            let added_len = para.text_len();
            let target = self.paragraph_mut_at_loc(caret.story, loc)?;
            let (left, right) = split_inlines_at(&target.children, caret.offset)?;
            let mut merged = left;
            merged.extend(para.children.iter().cloned());
            merged.extend(right);
            target.children = normalize_inlines(merged);
            if i > 0 && !para.props.is_empty() {
                target.props = para.props.clone();
            }
            target.dirty = true;
            self.mark_story_dirty(caret.story);
            caret = DocPosition::new(caret.story, caret.node_id, caret.offset + added_len);
        }
        Ok(caret)
    }

    /// Extracts sliced paragraphs covering `span` for clipboard export.
    fn slice_paragraphs(&self, span: OrderedSpan) -> Result<Vec<ParagraphNode>, EditRefusal> {
        let mut out = Vec::new();
        for loc in self.span_paragraph_locs(span)? {
            let Ok(para) = self.paragraph_at_loc(span.story, loc) else {
                continue;
            };
            let from = if loc == span.start_loc {
                span.start_offset
            } else {
                0
            };
            let to = if loc == span.end_loc {
                span.end_offset
            } else {
                para.text_len()
            };
            let (_, rest) = split_inlines_at(&para.children, from)?;
            let (mid, _) = split_inlines_at(&rest, to.saturating_sub(from))?;
            out.push(ParagraphNode {
                id: para.id,
                props: para.props.clone(),
                children: normalize_inlines(mid),
                raw_xml: None,
                dirty: true,
            });
        }
        Ok(out)
    }
}

fn collect_para_matches(
    story: StoryId,
    para: &ParagraphNode,
    query: &FindQuery,
    matches: &mut Vec<FindMatch>,
) {
    let text = para.plain_text();
    for (start, end) in find_in_text(&text, query) {
        matches.push(FindMatch {
            range: DocRange::new(
                DocPosition::new(story, para.id, start),
                DocPosition::new(story, para.id, end),
            ),
        });
    }
}

/// Collects the formatting of each run of `para` that holds a character of `[from, to)`, and the
/// first hyperlink `(url, tooltip)` among them. A run outside the range, and an empty run, holds
/// none of its characters, also inside a hyperlink or a tracked insertion that the range
/// splits, as a character format of the range splits it.
fn collect_run_samples(
    para: &ParagraphNode,
    from: usize,
    to: usize,
    samples: &mut Vec<RunProps>,
    active_link: &mut Option<(String, Option<String>)>,
) {
    let mut pos = 0usize;
    for node in &para.children {
        let start = pos;
        pos += node.text_len();
        if start >= to || pos <= from {
            continue;
        }
        match node {
            InlineNode::Run(r) => samples.push(r.props.clone()),
            InlineNode::Break { props, .. } => samples.push(props.clone()),
            InlineNode::Hyperlink(h) => {
                if active_link.is_none() {
                    *active_link = Some((h.url.clone(), h.tooltip.clone()));
                }
                push_selected_runs(&h.runs, start, (from, to), samples);
            }
            InlineNode::TrackedInsert(tr) => {
                push_selected_runs(&tr.runs, start, (from, to), samples);
            }
            InlineNode::TrackedDelete(_) | InlineNode::Opaque(_) => {}
        }
    }
}

/// Pushes the formatting of each of `runs`, which start at `start` in their paragraph, that holds
/// a character of `[from, to)`.
fn push_selected_runs(
    runs: &[RunNode],
    start: usize,
    (from, to): (usize, usize),
    samples: &mut Vec<RunProps>,
) {
    let mut pos = start;
    for run in runs {
        let run_start = pos;
        pos += run.text.len();
        if run_start < to && pos > from {
            samples.push(run.props.clone());
        }
    }
}

/// The character formatting of the paragraph mark of `para` (`w:pPr/w:rPr`).
fn mark_run_props(para: &ParagraphNode) -> RunProps {
    para.props
        .mark_run_props
        .as_deref()
        .cloned()
        .unwrap_or_default()
}

/// Returns the `(url, tooltip)` of a hyperlink covering `offset`, if any.
fn link_at_offset(para: &ParagraphNode, offset: usize) -> Option<(String, Option<String>)> {
    let mut pos = 0usize;
    for node in &para.children {
        let len = node.text_len();
        if let InlineNode::Hyperlink(link) = node
            && offset >= pos
            && offset <= pos + len
        {
            return Some((link.url.clone(), link.tooltip.clone()));
        }
        pos += len;
    }
    None
}

/// Aggregates style-resolved run and paragraph properties into a [`SelectionFormat`].
fn build_selection_format(
    runs: &[ResolvedRunFormat],
    paras: &[ResolvedParaFormat],
    active_link: Option<(String, Option<String>)>,
) -> SelectionFormat {
    let (active_link_url, link_tooltip) = match active_link {
        Some((url, tooltip)) => (Some(url), tooltip),
        None => (None, None),
    };
    let first_para = paras.first();
    SelectionFormat {
        bold: tri_bool(runs, |r| r.bold),
        italic: tri_bool(runs, |r| r.italic),
        underline: tri_bool(runs, |r| r.underline),
        strike: tri_bool(runs, |r| r.strike),
        superscript: tri_bool(runs, |r| r.vertical_align == VerticalAlign::Superscript),
        subscript: tri_bool(runs, |r| r.vertical_align == VerticalAlign::Subscript),
        font_family: uniform_opt(runs, |r| r.font_family.clone()),
        font_size_half_pt: uniform_opt(runs, |r| r.font_size_half_pt),
        text_color_hex: uniform_opt(runs, |r| r.color_hex.clone()),
        highlight: uniform_opt(runs, |r| r.highlight),
        style: uniform_opt(paras, |p| p.style),
        alignment: uniform_opt(paras, |p| Some(p.alignment)),
        line_spacing: uniform_opt(paras, |p| Some(p.line_spacing)),
        has_space_before: first_para.is_some_and(|p| p.space_before_twips > 0),
        has_space_after: first_para.is_some_and(|p| p.space_after_twips > 0),
        space_before_twips: uniform_opt(paras, |p| Some(p.space_before_twips)),
        space_after_twips: uniform_opt(paras, |p| Some(p.space_after_twips)),
        list_kind: uniform_opt(paras, |p| p.list_kind),
        list_level: uniform_opt(paras, |p| p.list_level),
        indent_left_twips: uniform_opt(paras, |p| Some(p.indent_left_twips)),
        indent_right_twips: uniform_opt(paras, |p| Some(p.indent_right_twips)),
        indent_first_line_twips: uniform_opt(paras, |p| Some(p.indent_first_line_twips)),
        tab_stops: uniform_opt(paras, |p| Some(p.tab_stops.clone())).unwrap_or_default(),
        active_link_url,
        link_tooltip,
        keep_with_next: first_para.is_some_and(|p| p.keep_with_next),
        keep_lines_together: first_para.is_some_and(|p| p.keep_lines_together),
        widow_control: first_para.is_none_or(|p| p.widow_control),
        page_break_before: first_para.is_some_and(|p| p.page_break_before),
    }
}

/// Computes a tri-state toggle across sampled items.
fn tri_bool<T>(items: &[T], f: impl Fn(&T) -> bool) -> TriState {
    let mut any_on = false;
    let mut any_off = false;
    for item in items {
        if f(item) {
            any_on = true;
        } else {
            any_off = true;
        }
    }
    match (any_on, any_off) {
        (true, false) => TriState::On,
        (true, true) => TriState::Mixed,
        (false, _) => TriState::Off,
    }
}

/// Returns `Some(val)` when all sampled items share the same `Some(val)`, else `None`.
fn uniform_opt<T, V: PartialEq>(items: &[T], f: impl Fn(&T) -> Option<V>) -> Option<V> {
    let mut iter = items.iter();
    let first = f(iter.next()?)?;
    for item in iter {
        if f(item).as_ref() != Some(&first) {
            return None;
        }
    }
    Some(first)
}

/// Finds all byte-offset `(start, end)` matches of `query` inside `text`.
fn find_in_text(text: &str, query: &FindQuery) -> Vec<(usize, usize)> {
    let mut results = Vec::new();
    if query.match_case {
        let mut cursor = 0usize;
        while let Some(slice) = text.get(cursor..) {
            let Some(rel) = slice.find(&query.needle) else {
                break;
            };
            let start = cursor + rel;
            let end = start + query.needle.len();
            if !query.whole_word || is_word_boundary(text, start, end) {
                results.push((start, end));
            }
            cursor = end.max(start + 1);
        }
    } else {
        find_case_insensitive(text, &query.needle, query.whole_word, &mut results);
    }
    results
}

/// Case-insensitive UTF-8 search preserving exact original byte offsets.
fn find_case_insensitive(
    text: &str,
    needle: &str,
    whole_word: bool,
    out: &mut Vec<(usize, usize)>,
) {
    let needle_chars: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle_chars.is_empty() {
        return;
    }
    let char_starts: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0usize;
    while i < char_starts.len() {
        if let Some(end_byte) = match_ci_at(&char_starts, i, text.len(), &needle_chars) {
            let start_byte = char_starts.get(i).map_or(0, |&(b, _)| b);
            if !whole_word || is_word_boundary(text, start_byte, end_byte) {
                out.push((start_byte, end_byte));
                while char_starts.get(i).is_some_and(|&(b, _)| b < end_byte) {
                    i += 1;
                }
                continue;
            }
        }
        i += 1;
    }
}

/// Checks whether lowercase `needle_chars` matches `char_starts` beginning at index `start_idx`.
fn match_ci_at(
    char_starts: &[(usize, char)],
    start_idx: usize,
    total_len: usize,
    needle_chars: &[char],
) -> Option<usize> {
    let mut idx = start_idx;
    let mut matched = 0usize;
    while matched < needle_chars.len() {
        let &(_, ch) = char_starts.get(idx)?;
        for lower in ch.to_lowercase() {
            if needle_chars.get(matched) != Some(&lower) {
                return None;
            }
            matched += 1;
        }
        idx += 1;
    }
    Some(char_starts.get(idx).map_or(total_len, |&(b, _)| b))
}

/// Checks whether `[start, end)` aligns to alphanumeric word boundaries.
fn is_word_boundary(text: &str, start: usize, end: usize) -> bool {
    let left_ok = text
        .get(..start)
        .and_then(|s| s.chars().next_back())
        .is_none_or(|c| !c.is_alphanumeric());
    let right_ok = text
        .get(end..)
        .and_then(|s| s.chars().next())
        .is_none_or(|c| !c.is_alphanumeric());
    left_ok && right_ok
}

/// Counts words, chars, paragraphs, and lines in plain text.
fn count_plain_text(text: &str) -> WordCount {
    let mut counts = WordCount {
        pages: 1,
        ..WordCount::default()
    };
    let normalized = text.replace("\r\n", "\n");
    for para in normalized.split('\n') {
        counts.paragraphs += 1;
        accumulate_text_counts(para, &mut counts);
    }
    counts
}

/// Accumulates word, char, and line counts from one paragraph's text.
fn accumulate_text_counts(text: &str, counts: &mut WordCount) {
    counts.words += text.split_whitespace().count();
    counts.chars_with_spaces += text.chars().count();
    counts.chars_no_spaces += text.chars().filter(|c| !c.is_whitespace()).count();
    counts.lines += text.chars().filter(|&c| c == '\n').count() + 1;
}

/// Renders sliced paragraphs into sanitized HTML for external clipboard compatibility.
fn render_sanitized_html(paragraphs: &[ParagraphNode]) -> String {
    let mut out = String::new();
    for para in paragraphs {
        out.push_str("<p>");
        for child in &para.children {
            render_inline_html(child, &mut out);
        }
        out.push_str("</p>");
    }
    out
}

/// Renders one inline node to sanitized HTML.
fn render_inline_html(node: &InlineNode, out: &mut String) {
    match node {
        InlineNode::Run(run) => render_run_html(run, out),
        InlineNode::Break { kind, .. } => match kind {
            BreakKind::Line | BreakKind::Page => out.push_str("<br>"),
            BreakKind::Tab => out.push('\t'),
        },
        InlineNode::Hyperlink(link) => {
            out.push_str(r#"<a href=""#);
            out.push_str(&escaped(&link.url));
            out.push_str(r#"">"#);
            for run in &link.runs {
                render_run_html(run, out);
            }
            out.push_str("</a>");
        }
        InlineNode::TrackedInsert(tr) => {
            for run in &tr.runs {
                render_run_html(run, out);
            }
        }
        InlineNode::TrackedDelete(_) | InlineNode::Opaque(_) => {}
    }
}

/// Renders one styled run to semantic HTML tags (`strong`, `em`, `u`, `s`, `sup`, `sub`).
fn render_run_html(run: &RunNode, out: &mut String) {
    let tags = html_run_tags(&run.props);
    for tag in &tags {
        out.push('<');
        out.push_str(tag);
        out.push('>');
    }
    out.push_str(&escaped(&run.text));
    for tag in tags.iter().rev() {
        out.push_str("</");
        out.push_str(tag);
        out.push('>');
    }
}

/// Collects active semantic HTML inline tags for `props`.
fn html_run_tags(props: &RunProps) -> Vec<&'static str> {
    let mut tags = Vec::new();
    let pairs = [
        (props.bold == Some(true), "strong"),
        (props.italic == Some(true), "em"),
        (props.underline == Some(true), "u"),
        (props.strike == Some(true), "s"),
        (
            props.vertical_align == Some(VerticalAlign::Superscript),
            "sup",
        ),
        (
            props.vertical_align == Some(VerticalAlign::Subscript),
            "sub",
        ),
    ];
    for (enabled, tag) in pairs {
        if enabled {
            tags.push(tag);
        }
    }
    tags
}

/// Minimal safe HTML sanitizer/importer supporting `<p>`, `<br>`, `<b>`/`<strong>`, `<i>`/`<em>`,
/// `<u>`, `<s>`/`<del>`, `<sup>`, and `<sub>`. Drops scripts, styles, and unknown tags cleanly.
fn parse_sanitized_html(html: &str) -> Vec<ParagraphNode> {
    let mut state = HtmlImportState::new();
    let mut cursor = 0usize;
    while let Some(rest) = html.get(cursor..) {
        let Some(lt) = rest.find('<') else {
            state.push_text(rest);
            break;
        };
        if lt > 0
            && let Some(text) = rest.get(..lt)
        {
            state.push_text(text);
        }
        let after_lt = cursor + lt + 1;
        let Some(tag_rest) = html.get(after_lt..) else {
            break;
        };
        let Some(gt) = tag_rest.find('>') else {
            break;
        };
        if let Some(tag_body) = tag_rest.get(..gt) {
            state.handle_tag(tag_body);
        }
        cursor = after_lt + gt + 1;
    }
    state.finish()
}

struct HtmlImportState {
    paragraphs: Vec<ParagraphNode>,
    current: Vec<InlineNode>,
    props: RunProps,
    skip_depth: usize,
    next_id: u64,
}

impl HtmlImportState {
    fn new() -> Self {
        Self {
            paragraphs: Vec::new(),
            current: Vec::new(),
            props: RunProps::default(),
            skip_depth: 0,
            next_id: 1,
        }
    }

    fn push_text(&mut self, raw: &str) {
        if self.skip_depth > 0 {
            return;
        }
        let decoded = decode_basic_entities(raw);
        if decoded.is_empty() {
            return;
        }
        self.current.push(InlineNode::Run(RunNode {
            text: decoded,
            props: self.props.clone(),
        }));
    }

    fn handle_tag(&mut self, raw_tag: &str) {
        let trimmed = raw_tag.trim();
        let closing = trimmed.starts_with('/');
        let name = trimmed
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(name.as_str(), "script" | "style") {
            if closing {
                self.skip_depth = self.skip_depth.saturating_sub(1);
            } else {
                self.skip_depth += 1;
            }
            return;
        }
        if self.skip_depth > 0 {
            return;
        }
        self.apply_html_tag(&name, closing);
    }

    fn apply_html_tag(&mut self, name: &str, closing: bool) {
        match name {
            "b" | "strong" => self.props.bold = (!closing).then_some(true),
            "i" | "em" => self.props.italic = (!closing).then_some(true),
            "u" => self.props.underline = (!closing).then_some(true),
            "s" | "del" | "strike" => self.props.strike = (!closing).then_some(true),
            "sup" => {
                self.props.vertical_align = (!closing).then_some(VerticalAlign::Superscript);
            }
            "sub" => {
                self.props.vertical_align = (!closing).then_some(VerticalAlign::Subscript);
            }
            "br" if !closing => self.current.push(InlineNode::Break {
                kind: BreakKind::Line,
                props: self.props.clone(),
            }),
            "p" | "div" | "li" if closing => self.flush_paragraph(),
            _ => {}
        }
    }

    fn flush_paragraph(&mut self) {
        let children = normalize_inlines(std::mem::take(&mut self.current));
        let id = super::nodes::NodeId(self.next_id);
        self.next_id += 1;
        self.paragraphs.push(ParagraphNode {
            id,
            props: super::nodes::ParagraphProps::default(),
            children,
            raw_xml: None,
            dirty: true,
        });
    }

    fn finish(mut self) -> Vec<ParagraphNode> {
        if !self.current.is_empty() {
            self.flush_paragraph();
        }
        self.paragraphs
    }
}

/// Counts the story paragraphs emitted by an opaque block in `Document::story_text` reading order
/// (e.g., table cell paragraphs inside `<w:tbl>`, skipping nested text-box stories).
pub(super) fn count_opaque_story_paragraphs(opaque: &super::nodes::OpaqueBlockNode) -> usize {
    let wrapped = format!(
        "<w:body xmlns:w=\"{}\" xmlns:r=\"{}\" xmlns:m=\"{}\" xmlns:v=\"{}\">{}</w:body>",
        crate::ns::W,
        crate::ns::R,
        crate::ns::M,
        crate::ns::V,
        opaque.raw_xml,
    );
    let Ok(doc) =
        f_office_xml::Document::parse(wrapped.as_bytes(), &f_office_xml::Limits::default())
    else {
        return 0;
    };
    let Ok(root) = doc.root() else {
        return 0;
    };
    count_story_p_descendants(&doc, root)
}

fn count_story_p_descendants(doc: &f_office_xml::Document, node: f_office_xml::NodeId) -> usize {
    let mut total = 0usize;
    for child in doc.child_elements(node) {
        if doc.is(child, crate::ns::W, "txbxContent") || doc.is(child, crate::ns::V, "textbox") {
            continue;
        }
        if doc.is(child, crate::ns::W, "p") {
            total += 1;
        } else {
            total += count_story_p_descendants(doc, child);
        }
    }
    total
}

/// Decodes common HTML entities without external dependencies.
fn decode_basic_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", "\u{00A0}")
}

impl EditableDoc {
    /// Returns the UTF-8 byte length of the rendered list label prefix (e.g. `"•\t"` = 4 bytes,
    /// `"1.\t"` = 3 bytes) that `TextMap` / `Viewer` prepends to the paragraph text of a list
    /// item, or `0` for non-list paragraphs.
    #[must_use]
    pub fn list_label_prefix_bytes(&self, story: StoryId, node_id: super::NodeId) -> usize {
        let Some(target) = self.paragraph(story, node_id) else {
            return 0;
        };
        if target
            .props
            .num_id
            .and_then(std::num::NonZeroU32::new)
            .is_none()
        {
            return 0;
        }
        let Some(tree) = self.stories.get(&story) else {
            return 0;
        };
        let mut numbering = self.load_numbering();
        for block in &tree.blocks {
            match block {
                BlockNode::Paragraph(p) => {
                    if let Some(bytes) = check_list_label(p, node_id, &mut numbering) {
                        return bytes;
                    }
                }
                BlockNode::Table(t) => {
                    for p in t.paragraphs() {
                        if let Some(bytes) = check_list_label(p, node_id, &mut numbering) {
                            return bytes;
                        }
                    }
                }
                BlockNode::Opaque(_) => {}
            }
        }
        0
    }

    fn load_numbering(&self) -> crate::numbering::Numbering {
        let Ok(profile) = crate::Options::default().profile() else {
            return crate::numbering::Numbering::default();
        };
        let settings = profile.reader_settings();
        let Some(bytes) = self.numbering_part.xml.as_deref() else {
            return crate::numbering::Numbering::without_part(settings);
        };
        let Ok(doc) = f_office_xml::Document::parse_with_aliases(
            bytes,
            &f_office_xml::Limits::default(),
            crate::ns::STRICT_ALIASES,
        ) else {
            return crate::numbering::Numbering::without_part(settings);
        };
        let Ok(root) = doc.root() else {
            return crate::numbering::Numbering::without_part(settings);
        };
        let ids = crate::body::ParagraphIds::default();
        let mut warnings = f_office_warnings::Warnings::new();
        let mut reading = crate::parts::Reading::new(&mut warnings, &ids, settings);
        crate::parts::read_with(&doc, ("word/numbering.xml", root), &mut reading, |r, n| {
            crate::numbering::Numbering::read(r, n, settings)
        })
    }
}

/// Advances `numbering` for `para` and returns its rendered list-label byte length if `para.id == target`.
fn check_list_label(
    para: &ParagraphNode,
    target: super::NodeId,
    numbering: &mut crate::numbering::Numbering,
) -> Option<usize> {
    let label = para
        .props
        .num_id
        .and_then(std::num::NonZeroU32::new)
        .and_then(|num_id| {
            let level = usize::from(para.props.num_level.unwrap_or(0));
            numbering.next_label(Some((num_id, level)), None)
        });
    if para.id == target {
        let has_first_indent = para.props.indent_first_line_twips.is_some_and(|v| v != 0);
        return Some(
            label
                .as_ref()
                .map_or(0, |lbl| label_prefix_byte_len(lbl, has_first_indent)),
        );
    }
    None
}

/// Exact UTF-8 byte length that `layout/measure.rs` + `layout/line_text.rs` prepend for `label`.
fn label_prefix_byte_len(label: &crate::numbering::Label, has_first_indent: bool) -> usize {
    const OBJECT_LEN: usize = '\u{FFFC}'.len_utf8();
    let label_bytes = if label.picture {
        OBJECT_LEN
    } else {
        label
            .text
            .chars()
            .filter_map(crate::text::public_text_char)
            .map(char::len_utf8)
            .sum()
    };
    let suffix_bytes = match label.suffix {
        crate::numbering::Suffix::Tab => {
            usize::from(label.picture || !label.text.is_empty() || has_first_indent)
        }
        crate::numbering::Suffix::Space | crate::numbering::Suffix::Legacy { .. } => OBJECT_LEN,
        crate::numbering::Suffix::Nothing => 0,
    };
    label_bytes + suffix_bytes
}
