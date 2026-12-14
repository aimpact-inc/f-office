//! Comments (`word/comments.xml`), which Word prints in balloons beside the page.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use f_office_opc::Package;
use f_office_xml::{Document, Limits as XmlLimits, NodeId};

use crate::body::{Block, read_story};
use crate::ns::{self, W, W14, W15};
use crate::params::MAX_COLLECTED_COMMENTS;
use crate::parts::PartTrees;
use crate::reader::PartReader;
use crate::revisions::PageBox;
use crate::text_blocks::{Address, TextBlock};
use crate::text_map::TextMap;

/// One comment exposed through the public review inspection API (`Document::comments()`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CommentInfo {
    /// The comment's `w:id` attribute.
    pub id: String,
    /// The parent comment's `w:id` when this comment is a reply (`commentsExtended.xml`).
    pub parent_id: Option<String>,
    /// The comment author (`w:author`).
    pub author: String,
    /// Optional author initials (`w:initials`).
    pub initials: Option<String>,
    /// Optional ISO 8601 timestamp (`w:date`).
    pub date: Option<String>,
    /// Plain text of the comment's paragraphs, joined by `\n`.
    pub text: String,
    /// Whether the comment thread is marked resolved (`w15:done="1"` in `commentsExtended.xml`).
    pub resolved: bool,
    /// Body address of the anchored paragraph, when anchored in the main body.
    pub anchor_address: Option<Address>,
    /// Plain text inside the comment range (`w:commentRangeStart`..`w:commentRangeEnd`), if any.
    pub anchor_text: Option<String>,
    /// Bounding boxes on laid-out pages covering the anchored text.
    pub boxes: Vec<PageBox>,
}

/// Extended metadata of one comment from `word/commentsExtended.xml` (`w15:commentEx`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommentExEntry {
    /// The comment's `w14:paraId` of its last paragraph.
    pub para_id: String,
    /// The parent comment's `w14:paraId` (`w15:paraIdParent`), when this comment is a reply.
    pub parent_para_id: Option<String>,
    /// Whether the comment is marked resolved (`w15:done="1"` or `"true"`).
    pub resolved: bool,
}

/// Pre-layout comment record collected from `comments.xml`, `commentsExtended.xml`, and
/// `document.xml` anchors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawComment {
    id: String,
    parent_id: Option<String>,
    author: String,
    initials: Option<String>,
    date: Option<String>,
    text: String,
    resolved: bool,
    anchor_paragraph_span: Option<Range<usize>>,
    anchor_text: Option<String>,
}

/// One comment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comment {
    /// The author's initials (`w:initials`), which the balloon's label shows.
    pub initials: String,
    /// The text of the comment.
    pub blocks: Vec<Block>,
    /// The ID (`w14:paraId`) of the comment's last paragraph, which names the comment in the
    /// part that links replies.
    pub para_id: Option<String>,
    /// The ID of the comment that this one replies to.
    pub parent: Option<String>,
    /// Whether Word shows no balloon for the comment: a mark of its range lies outside a
    /// paragraph, or it replies to such a comment. It still takes its number.
    pub hidden: bool,
}

/// The comments of a document by ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comments {
    /// The comments by `w:id`.
    pub by_id: HashMap<String, Comment>,
    /// Whether the body holds a deleted table cell (`w:cellDel`), which shows a balloon of its
    /// own.
    pub deleted_cells: bool,
}

impl Comments {
    /// Reads the comments part (`w:comments`).
    pub(crate) fn read(reader: &mut PartReader, root: NodeId) -> Self {
        let doc = reader.doc;
        let mut by_id = HashMap::new();
        for node in doc
            .child_elements(root)
            .filter(|n| doc.is(*n, W, "comment"))
        {
            let Some(id) = doc.attribute(node, Some(W), "id") else {
                continue;
            };
            let initials = doc.attribute(node, Some(W), "initials").unwrap_or("");
            let para_id = doc
                .child_elements(node)
                .filter(|n| doc.is(*n, W, "p"))
                .last()
                .and_then(|p| doc.attribute(p, Some(W14), "paraId"))
                .map(str::to_owned);
            let comment = Comment {
                initials: initials.to_owned(),
                blocks: read_story(reader, node),
                para_id,
                parent: None,
                hidden: false,
            };
            by_id.insert(id.to_owned(), comment);
        }
        Self {
            by_id,
            deleted_cells: false,
        }
    }

    /// Links replies to the comments that they answer, from the part that names each comment's
    /// last paragraph and its parent's (`w15:commentsEx`).
    pub fn link_replies(&mut self, parents: &HashMap<String, String>) {
        let ids: HashMap<String, String> = self
            .by_id
            .iter()
            .filter_map(|(id, c)| c.para_id.clone().map(|p| (p, id.clone())))
            .collect();
        for comment in self.by_id.values_mut() {
            let parent = comment.para_id.as_ref().and_then(|p| parents.get(p));
            comment.parent = parent.and_then(|p| ids.get(p)).cloned();
        }
    }

    /// Hides the comments with these IDs, and the replies to them.
    pub fn hide(&mut self, ids: &HashSet<String>) {
        for (id, comment) in &mut self.by_id {
            let parent = comment.parent.as_ref().is_some_and(|p| ids.contains(p));
            comment.hidden = ids.contains(id) || parent;
        }
    }
}

/// The IDs of the comments whose range ends (`w:commentRangeEnd`) outside a paragraph, such
/// as between a table and the paragraph after it. Word writes this mark inside a paragraph,
/// and shows no balloon for such a comment. A range that starts outside a paragraph still
/// shows.
pub fn marked_outside_paragraphs(doc: &Document, node: NodeId) -> HashSet<String> {
    let mut out = HashSet::new();
    walk_marks(doc, node, &mut None, &mut out);
    out
}

/// Whether the tree below `node` holds a deleted table cell (`w:cellDel`).
pub fn holds_deleted_cells(doc: &Document, node: NodeId) -> bool {
    doc.child_elements(node)
        .any(|child| doc.is(child, W, "cellDel") || holds_deleted_cells(doc, child))
}

/// What a walk has seen of the paragraph that it is in.
#[derive(Default)]
struct Seen {
    /// Whether the paragraph has text before the current node.
    text: bool,
    /// The comments whose range starts in the paragraph.
    starts: HashSet<String>,
}

/// Walks the marks below `node`. `seen` is `None` outside a paragraph.
fn walk_marks(doc: &Document, node: NodeId, seen: &mut Option<Seen>, out: &mut HashSet<String>) {
    for child in doc.child_elements(node) {
        if seen.is_none() && doc.is(child, W, "p") {
            walk_marks(doc, child, &mut Some(Seen::default()), out);
            continue;
        }
        let id = || doc.attribute(child, Some(W), "id").map(str::to_owned);
        if doc.is(child, W, "commentRangeStart")
            && let Some(paragraph) = seen.as_mut()
        {
            paragraph.starts.extend(id());
        }
        // A range that ends before the text of a paragraph, and started before it, ends
        // between paragraphs too.
        if doc.is(child, W, "commentRangeEnd") {
            let ends_outside = match seen {
                None => true,
                Some(paragraph) => {
                    !paragraph.text && id().is_some_and(|id| !paragraph.starts.contains(&id))
                }
            };
            if ends_outside {
                out.extend(id());
            }
        }
        if let Some(paragraph) = seen.as_mut()
            && (doc.is(child, W, "t") || doc.is(child, W, "delText"))
            && doc
                .children(child)
                .iter()
                .filter_map(|c| doc.text(*c))
                .any(|t| !t.is_empty())
        {
            paragraph.text = true;
        }
        walk_marks(doc, child, seen, out);
    }
}

/// Reads the extended comment entries (`w15:commentsEx`): parent links and resolved flags keyed
/// by `w15:paraId`.
pub fn read_extended(doc: &Document, root: NodeId) -> HashMap<String, CommentExEntry> {
    doc.child_elements(root)
        .filter(|n| doc.is(*n, W15, "commentEx"))
        .filter_map(|n| {
            let para_id = doc.attribute(n, Some(W15), "paraId")?.to_owned();
            let parent_para_id = doc
                .attribute(n, Some(W15), "paraIdParent")
                .map(str::to_owned);
            let resolved = doc
                .attribute(n, Some(W15), "done")
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            Some((
                para_id.clone(),
                CommentExEntry {
                    para_id,
                    parent_para_id,
                    resolved,
                },
            ))
        })
        .collect()
}

/// Reads the part that links replies (`w15:commentsEx`): the parent paragraph ID of each
/// comment's last paragraph ID.
pub fn read_parents(doc: &Document, root: NodeId) -> HashMap<String, String> {
    read_extended(doc, root)
        .into_iter()
        .filter_map(|(id, entry)| entry.parent_para_id.map(|parent| (id, parent)))
        .collect()
}

/// Anchor location and highlighted text of one comment inside `word/document.xml`.
#[derive(Default)]
struct CommentAnchor {
    paragraph_span: Option<Range<usize>>,
    text: String,
}

/// Collects raw comments for inspection without emitting layout warnings. It reads the tree of
/// the comments part that `trees` keep for the comments reader, or parses the part when they
/// keep none.
pub(crate) fn collect(
    package: &Package,
    related: &dyn Fn(&str) -> Option<String>,
    trees: &PartTrees,
    main_doc: Option<(&Document, NodeId)>,
    xml_limits: &XmlLimits,
) -> Vec<RawComment> {
    let Some(comments_target) = related(ns::REL_COMMENTS) else {
        return Vec::new();
    };
    let parsed;
    let (comments_doc, comments_root) = if let Some((doc, root)) = trees.kept(&comments_target) {
        (doc, *root)
    } else {
        let Some(comments_bytes) = package.part(&comments_target) else {
            return Vec::new();
        };
        let Ok(doc) = Document::parse_with_aliases(comments_bytes, xml_limits, ns::STRICT_ALIASES)
        else {
            return Vec::new();
        };
        let Ok(root) = doc.root() else {
            return Vec::new();
        };
        parsed = doc;
        (&parsed, root)
    };
    let extended = read_extended_part(package, related, xml_limits);
    let anchors = main_doc.map_or_default(|(doc, body)| collect_anchors(doc, body));
    build_raw_comments(comments_doc, comments_root, &extended, &anchors)
}

fn read_extended_part(
    package: &Package,
    related: &dyn Fn(&str) -> Option<String>,
    xml_limits: &XmlLimits,
) -> HashMap<String, CommentExEntry> {
    let Some(target) = related(ns::REL_COMMENTS_EXTENDED) else {
        return HashMap::new();
    };
    let Some(bytes) = package.part(&target) else {
        return HashMap::new();
    };
    let Ok(doc) = Document::parse_with_aliases(bytes, xml_limits, ns::STRICT_ALIASES) else {
        return HashMap::new();
    };
    let Ok(root) = doc.root() else {
        return HashMap::new();
    };
    read_extended(&doc, root)
}

fn build_raw_comments(
    doc: &Document,
    root: NodeId,
    extended: &HashMap<String, CommentExEntry>,
    anchors: &HashMap<String, CommentAnchor>,
) -> Vec<RawComment> {
    let mut para_to_id: HashMap<String, String> = HashMap::new();
    let mut parsed = Vec::new();
    for node in doc
        .child_elements(root)
        .filter(|&n| doc.is(n, W, "comment"))
        .take(MAX_COLLECTED_COMMENTS)
    {
        let Some(id) = doc.attribute(node, Some(W), "id").map(str::to_owned) else {
            continue;
        };
        let para_id = last_comment_para_id(doc, node);
        if let Some(ref pid) = para_id {
            para_to_id.insert(pid.clone(), id.clone());
        }
        parsed.push((id, node, para_id));
    }
    parsed
        .into_iter()
        .map(|(id, node, para_id)| {
            let ex = para_id.as_ref().and_then(|pid| extended.get(pid));
            let parent_id = ex
                .and_then(|e| e.parent_para_id.as_ref())
                .and_then(|pp| para_to_id.get(pp))
                .cloned();
            let resolved = ex.is_some_and(|e| e.resolved);
            let anchor = anchors.get(&id);
            let anchor_text = anchor
                .map(|a| a.text.as_str())
                .filter(|t| !t.is_empty())
                .map(str::to_owned);
            RawComment {
                id,
                parent_id,
                author: doc
                    .attribute(node, Some(W), "author")
                    .unwrap_or("")
                    .to_owned(),
                initials: doc.attribute(node, Some(W), "initials").map(str::to_owned),
                date: doc.attribute(node, Some(W), "date").map(str::to_owned),
                text: comment_plain_text(doc, node),
                resolved,
                anchor_paragraph_span: anchor.and_then(|a| a.paragraph_span.clone()),
                anchor_text,
            }
        })
        .collect()
}

fn last_comment_para_id(doc: &Document, comment: NodeId) -> Option<String> {
    doc.child_elements(comment)
        .filter(|&n| doc.is(n, W, "p"))
        .last()
        .and_then(|p| doc.attribute(p, Some(W14), "paraId"))
        .map(str::to_owned)
}

fn comment_plain_text(doc: &Document, comment: NodeId) -> String {
    let mut paragraphs = Vec::new();
    for para in doc.child_elements(comment).filter(|&n| doc.is(n, W, "p")) {
        let mut line = String::new();
        collect_para_text(doc, para, &mut line);
        paragraphs.push(line);
    }
    paragraphs.join("\n")
}

fn collect_para_text(doc: &Document, node: NodeId, out: &mut String) {
    for child in doc.child_elements(node) {
        if doc.is(child, W, "t") {
            out.push_str(&doc.text_content(child));
        } else if doc.is(child, W, "tab") || doc.is(child, W, "ptab") {
            out.push('\t');
        } else if doc.is(child, W, "br") || doc.is(child, W, "cr") {
            out.push('\n');
        } else if !doc.is(child, W, "rPr") && !doc.is(child, W, "pPr") && !doc.is(child, W, "del") {
            collect_para_text(doc, child, out);
        }
    }
}

/// Walks `body` collecting each comment's anchor paragraph byte span and highlighted text.
fn collect_anchors(doc: &Document, body: NodeId) -> HashMap<String, CommentAnchor> {
    let mut anchors: HashMap<String, CommentAnchor> = HashMap::new();
    let mut open: Vec<String> = Vec::new();
    walk_anchors(doc, body, None, &mut open, &mut anchors);
    anchors
}

fn walk_anchors(
    doc: &Document,
    node: NodeId,
    enclosing_p: Option<&Range<usize>>,
    open: &mut Vec<String>,
    anchors: &mut HashMap<String, CommentAnchor>,
) {
    for child in doc.child_elements(node) {
        let own_p = doc
            .is(child, W, "p")
            .then(|| doc.span(child).ok())
            .flatten();
        let current_p = own_p.as_ref().or(enclosing_p);
        if handle_anchor_mark(doc, child, current_p, open, anchors)
            || append_anchor_leaf(doc, child, open, anchors)
        {
            continue;
        }
        if !doc.is(child, W, "del") && !doc.is(child, W, "moveFrom") {
            walk_anchors(doc, child, current_p, open, anchors);
        }
    }
}

fn handle_anchor_mark(
    doc: &Document,
    child: NodeId,
    current_p: Option<&Range<usize>>,
    open: &mut Vec<String>,
    anchors: &mut HashMap<String, CommentAnchor>,
) -> bool {
    if doc.is(child, W, "commentRangeStart") {
        if let Some(id) = doc.attribute(child, Some(W), "id") {
            record_anchor_start(id, current_p, open, anchors);
        }
        return true;
    }
    if doc.is(child, W, "commentRangeEnd") {
        if let Some(id) = doc.attribute(child, Some(W), "id") {
            open.retain(|active| active != id);
        }
        return true;
    }
    if doc.is(child, W, "commentReference") {
        if let Some(id) = doc.attribute(child, Some(W), "id") {
            let entry = anchors.entry(id.to_owned()).or_default();
            if entry.paragraph_span.is_none() {
                entry.paragraph_span = current_p.cloned();
            }
        }
        return true;
    }
    false
}

fn record_anchor_start(
    id: &str,
    current_p: Option<&Range<usize>>,
    open: &mut Vec<String>,
    anchors: &mut HashMap<String, CommentAnchor>,
) {
    let entry = anchors.entry(id.to_owned()).or_default();
    if entry.paragraph_span.is_none() {
        entry.paragraph_span = current_p.cloned();
    }
    if !open.iter().any(|existing| existing == id) {
        open.push(id.to_owned());
    }
}

fn append_anchor_leaf(
    doc: &Document,
    node: NodeId,
    open: &[String],
    anchors: &mut HashMap<String, CommentAnchor>,
) -> bool {
    let chunk = if doc.is(node, W, "t") {
        Some(doc.text_content(node))
    } else if doc.is(node, W, "tab") || doc.is(node, W, "ptab") {
        Some("\t".to_owned())
    } else if doc.is(node, W, "br") || doc.is(node, W, "cr") {
        Some("\n".to_owned())
    } else {
        None
    };
    let Some(text) = chunk else {
        return false;
    };
    for id in open {
        if let Some(entry) = anchors.get_mut(id) {
            entry.text.push_str(&text);
        }
    }
    true
}

/// Resolves collected [`RawComment`] records against laid-out `blocks` and `text_map`.
pub(crate) fn resolve(
    raw: Vec<RawComment>,
    blocks: &[TextBlock],
    text_map: &TextMap,
) -> Vec<CommentInfo> {
    if raw.is_empty() {
        return Vec::new();
    }
    // Only the blocks whose spans a comment anchors in, so that a document of many blocks and
    // few comments keeps few of them.
    let anchors: HashSet<&Range<usize>> = raw
        .iter()
        .filter_map(|item| item.anchor_paragraph_span.as_ref())
        .collect();
    let mut by_span: HashMap<Range<usize>, &Address> = HashMap::with_capacity(anchors.len());
    for block in blocks {
        if let Some(span) = block.source.as_ref().filter(|span| anchors.contains(span)) {
            by_span.insert(span.clone(), &block.address);
        }
    }
    let mut box_index = text_map.address_box_index();
    raw.into_iter()
        .map(|item| {
            let anchor_address = item
                .anchor_paragraph_span
                .as_ref()
                .and_then(|span| by_span.get(span).copied().cloned());
            let boxes = anchor_address
                .as_ref()
                .map_or_default(|addr| box_index.boxes(addr, item.anchor_text.as_deref()));
            CommentInfo {
                id: item.id,
                parent_id: item.parent_id,
                author: item.author,
                initials: item.initials,
                date: item.date,
                text: item.text,
                resolved: item.resolved,
                anchor_address,
                anchor_text: item.anchor_text,
                boxes,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Comments, collect, read_parents};
    use crate::ns;
    use crate::parts::PartTrees;
    use crate::reader::PartReader;
    use crate::testing::{self, WordParts};
    use f_office_opc::Package;
    use f_office_xml::{Document, Limits};

    fn parse(xml: &str) -> Document {
        Document::parse(xml.as_bytes(), &Limits::default()).unwrap()
    }

    #[test]
    fn collects_the_comments_of_the_kept_tree_as_of_its_own_parse() {
        let comments = r#"<w:comment w:id="1" w:author="Echo" w:date="2026-01-02T03:04:05Z"><w:p><w:r><w:t>x</w:t></w:r></w:p></w:comment>"#;
        let open = |builder: f_office_opc::testing::Builder| {
            Package::open(&builder.zip().unwrap(), &f_office_opc::Limits::default()).unwrap()
        };
        let package = open(testing::docx("<w:p/>").word_part(
            "rIdComments",
            "comments",
            "comments.xml",
            "comments",
            comments,
        ));
        let related =
            |suffix: &str| (suffix == ns::REL_COMMENTS).then(|| "word/comments.xml".to_owned());
        let limits = package.limits().xml;
        let parsed = collect(&package, &related, &PartTrees::default(), None, &limits);
        assert_eq!(parsed.len(), 1);
        let mut trees = PartTrees::default();
        trees.tree(&package, "word/comments.xml");
        // A package without the comments part: only the kept tree holds the comment.
        let without = open(testing::docx("<w:p/>"));
        assert_eq!(collect(&without, &related, &trees, None, &limits), parsed);
        assert!(trees.kept("word/comments.xml").is_some());
    }

    #[test]
    fn reads_comments_with_their_initials_and_text() {
        let xml = r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="3" w:author="A" w:initials="AB"><w:p><w:r><w:t>Hi</w:t></w:r></w:p></w:comment><w:comment w:author="no id"/></w:comments>"#;
        let doc = parse(xml);
        let comments = Comments::read(&mut PartReader::new(&doc), doc.root().unwrap());
        assert_eq!(comments.by_id.len(), 1);
        let comment = &comments.by_id["3"];
        assert_eq!(comment.initials, "AB");
        assert_eq!(comment.blocks.len(), 1);
    }

    #[test]
    fn links_a_reply_to_its_comment_by_paragraph_ids() {
        let xml = r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:comment w:id="0"><w:p w14:paraId="A1"/></w:comment><w:comment w:id="1"><w:p w14:paraId="B0"/><w:p w14:paraId="B1"/></w:comment></w:comments>"#;
        let doc = parse(xml);
        let mut comments = Comments::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let ex = r#"<w15:commentsEx xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml"><w15:commentEx w15:paraId="A1" w15:done="0"/><w15:commentEx w15:paraId="B1" w15:paraIdParent="A1"/></w15:commentsEx>"#;
        let ex = parse(ex);
        comments.link_replies(&read_parents(&ex, ex.root().unwrap()));
        assert_eq!(comments.by_id["1"].parent.as_deref(), Some("0"));
        assert_eq!(comments.by_id["0"].parent, None);
        // A mark outside a paragraph hides the comment and its reply.
        comments.hide(&["0".to_owned()].into_iter().collect());
        assert!(comments.by_id["0"].hidden && comments.by_id["1"].hidden);
    }

    #[test]
    fn finds_range_marks_outside_paragraphs() {
        let xml = r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:commentRangeStart w:id="1"/><w:r><w:t>a</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:commentRangeEnd w:id="2"/><w:p/></w:tc></w:tr></w:tbl><w:commentRangeStart w:id="4"/><w:commentRangeEnd w:id="3"/><w:p><w:hyperlink><w:r><w:t>b</w:t></w:r><w:commentRangeEnd w:id="1"/></w:hyperlink></w:p></w:body>"#;
        let doc = parse(xml);
        let marks = super::marked_outside_paragraphs(&doc, doc.root().unwrap());
        let mut ids: Vec<&String> = marks.iter().collect();
        ids.sort();
        assert_eq!(ids, ["2", "3"]);
    }

    #[test]
    fn counts_a_range_end_before_the_text_of_a_later_paragraph_as_outside() {
        // Range 5 covers a table and ends before the text of the next paragraph. Range 6 ends
        // after a space, and range 7 starts and ends before the text of its paragraph.
        let xml = r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:commentRangeStart w:id="5"/><w:commentRangeStart w:id="6"/><w:r><w:t>a</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:commentRangeEnd w:id="5"/><w:r><w:t>c</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve"> </w:t></w:r><w:commentRangeEnd w:id="6"/></w:p><w:p><w:commentRangeStart w:id="7"/><w:commentRangeEnd w:id="7"/><w:r><w:t>d</w:t></w:r></w:p></w:body>"#;
        let doc = parse(xml);
        let marks = super::marked_outside_paragraphs(&doc, doc.root().unwrap());
        let ids: Vec<&String> = marks.iter().collect();
        assert_eq!(ids, ["5"]);
    }

    #[test]
    fn finds_deleted_table_cells() {
        let doc = parse(
            r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:tbl><w:tr><w:tc><w:tcPr><w:cellDel w:id="1" w:author="A"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl></w:body>"#,
        );
        assert!(super::holds_deleted_cells(&doc, doc.root().unwrap()));
        let plain = parse(
            r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p/></w:body>"#,
        );
        assert!(!super::holds_deleted_cells(&plain, plain.root().unwrap()));
    }
}
