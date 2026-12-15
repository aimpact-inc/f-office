//! `O(1)` structural undo/redo checkpoints and reversible patches for [`super::EditableDoc`].

use std::rc::Rc;

use super::defs::AuxXmlPart;
use super::image_ops::AddedMedia;
use super::nodes::{BlockNode, DocRange, PageSetup, StoryId};
use super::{EditableDoc, StyleContext};

/// Snapshot of the `O(1)`-cloneable document metadata fields restored alongside a story delta.
#[derive(Clone, Debug)]
struct DocMeta {
    style_context: Rc<StyleContext>,
    styles_part: AuxXmlPart,
    numbering_part: AuxXmlPart,
    media_parts: Rc<Vec<AddedMedia>>,
    section_dirty: bool,
    next_node_id: u64,
    revision: u64,
}

impl DocMeta {
    fn capture(doc: &EditableDoc) -> Self {
        Self {
            style_context: Rc::clone(&doc.style_context),
            styles_part: doc.styles_part.clone(),
            numbering_part: doc.numbering_part.clone(),
            media_parts: Rc::clone(&doc.media_parts),
            section_dirty: doc.section_dirty,
            next_node_id: doc.next_node_id,
            revision: doc.revision,
        }
    }

    fn swap_into(self, doc: &mut EditableDoc) -> Self {
        Self {
            style_context: std::mem::replace(&mut doc.style_context, self.style_context),
            styles_part: std::mem::replace(&mut doc.styles_part, self.styles_part),
            numbering_part: std::mem::replace(&mut doc.numbering_part, self.numbering_part),
            media_parts: std::mem::replace(&mut doc.media_parts, self.media_parts),
            section_dirty: std::mem::replace(&mut doc.section_dirty, self.section_dirty),
            next_node_id: std::mem::replace(&mut doc.next_node_id, self.next_node_id),
            revision: std::mem::replace(&mut doc.revision, self.revision),
        }
    }
}

/// Pre-mutation undo capture created by [`EditableDoc::begin_story_undo`],
/// [`EditableDoc::begin_page_setup_undo`], or [`EditableDoc::begin_full_undo`], and finalized
/// into a reversible [`DocUndoPatch`] by [`EditableDoc::finish_undo`].
#[derive(Clone, Debug)]
pub struct DocUndoDraft {
    kind: DraftKind,
}

#[derive(Clone, Debug)]
enum DraftKind {
    StorySlice {
        story: StoryId,
        start_idx: usize,
        old_end_exclusive: usize,
        old_story_len: usize,
        old_blocks: Vec<BlockNode>,
        old_story_dirty: bool,
        old_meta: DocMeta,
    },
    PageSetup {
        old_page_setup: PageSetup,
        old_section_dirty: bool,
        old_revision: u64,
    },
    Full(Box<EditableDoc>),
}

/// Compact reversible patch restoring an [`EditableDoc`] across Undo and Redo in `O(1)` time
/// for localized story edits and page-setup edits.
#[derive(Clone, Debug)]
pub struct DocUndoPatch {
    kind: PatchKind,
}

#[derive(Clone, Debug)]
enum PatchKind {
    StorySlice {
        story: StoryId,
        start_idx: usize,
        new_len: usize,
        old_blocks: Vec<BlockNode>,
        old_story_dirty: bool,
        old_meta: DocMeta,
    },
    PageSetup {
        old_page_setup: PageSetup,
        old_section_dirty: bool,
        old_revision: u64,
    },
    Full(Box<EditableDoc>),
}

impl EditableDoc {
    /// Captures a lightweight undo draft covering the contiguous block slice touched by `range`
    /// in a single story (optionally expanded by one preceding block for backward paragraph merges
    /// or one following block for forward paragraph merges).
    #[must_use]
    pub fn begin_story_undo(
        &self,
        range: DocRange,
        expand_prev: bool,
        expand_next: bool,
    ) -> DocUndoDraft {
        if range.anchor.story != range.focus.story {
            return self.begin_full_undo();
        }
        let story = range.anchor.story;
        let Some(tree) = self.stories.get(&story) else {
            return self.begin_full_undo();
        };
        let (Some(a_idx), Some(f_idx)) = (
            tree.block_index(range.anchor.node_id),
            tree.block_index(range.focus.node_id),
        ) else {
            return self.begin_full_undo();
        };
        let mut start_idx = a_idx.min(f_idx);
        let mut end_idx = a_idx.max(f_idx);
        if expand_prev {
            start_idx = start_idx.saturating_sub(1);
        }
        if expand_next && !tree.blocks.is_empty() {
            end_idx = end_idx.saturating_add(1).min(tree.blocks.len() - 1);
        }
        let old_end_exclusive = end_idx.saturating_add(1).min(tree.blocks.len());
        let old_blocks = tree
            .blocks
            .get(start_idx..old_end_exclusive)
            .map_or_else(Vec::new, <[BlockNode]>::to_vec);
        DocUndoDraft {
            kind: DraftKind::StorySlice {
                story,
                start_idx,
                old_end_exclusive,
                old_story_len: tree.blocks.len(),
                old_blocks,
                old_story_dirty: tree.dirty,
                old_meta: DocMeta::capture(self),
            },
        }
    }

    /// Captures a lightweight `O(1)` undo draft covering section page setup and margins.
    #[must_use]
    pub fn begin_page_setup_undo(&self) -> DocUndoDraft {
        DocUndoDraft {
            kind: DraftKind::PageSetup {
                old_page_setup: self.page_setup.clone(),
                old_section_dirty: self.section_dirty,
                old_revision: self.revision,
            },
        }
    }

    /// Captures a full document snapshot as an undo draft for whole-document mutations such as
    /// Replace All across scattered paragraphs.
    #[must_use]
    pub fn begin_full_undo(&self) -> DocUndoDraft {
        DocUndoDraft {
            kind: DraftKind::Full(Box::new(self.clone())),
        }
    }

    /// Finalizes a pre-mutation [`DocUndoDraft`] after the mutation has been applied to `self`,
    /// recording the resulting block slice length so [`Self::apply_undo_patch`] can splice it
    /// back in `O(1)` time.
    #[must_use]
    pub fn finish_undo(&self, draft: DocUndoDraft) -> DocUndoPatch {
        match draft.kind {
            DraftKind::StorySlice {
                story,
                start_idx,
                old_end_exclusive,
                old_story_len,
                old_blocks,
                old_story_dirty,
                old_meta,
            } => {
                let current_len = self.stories.get(&story).map_or(0, |s| s.blocks.len());
                let new_end = old_end_exclusive
                    .saturating_add(current_len)
                    .saturating_sub(old_story_len);
                let new_len = new_end.saturating_sub(start_idx);
                DocUndoPatch {
                    kind: PatchKind::StorySlice {
                        story,
                        start_idx,
                        new_len,
                        old_blocks,
                        old_story_dirty,
                        old_meta,
                    },
                }
            }
            DraftKind::PageSetup {
                old_page_setup,
                old_section_dirty,
                old_revision,
            } => DocUndoPatch {
                kind: PatchKind::PageSetup {
                    old_page_setup,
                    old_section_dirty,
                    old_revision,
                },
            },
            DraftKind::Full(doc) => DocUndoPatch {
                kind: PatchKind::Full(doc),
            },
        }
    }

    /// Applies `patch` to `self` in place and returns the exact inverse [`DocUndoPatch`] for Redo
    /// (or Undo). Preserves the active [`Self::track_changes`] mode flag.
    #[must_use]
    pub fn apply_undo_patch(&mut self, patch: DocUndoPatch) -> DocUndoPatch {
        match patch.kind {
            PatchKind::StorySlice {
                story,
                start_idx,
                new_len,
                old_blocks,
                old_story_dirty,
                old_meta,
            } => {
                let restore_len = old_blocks.len();
                let (displaced, prev_dirty) = if let Some(tree) = self.stories.get_mut(&story) {
                    let end = start_idx.saturating_add(new_len).min(tree.blocks.len());
                    let start = start_idx.min(end);
                    let displaced = tree.splice_blocks(start..end, old_blocks);
                    let prev_dirty = std::mem::replace(&mut tree.dirty, old_story_dirty);
                    (displaced, prev_dirty)
                } else {
                    (Vec::new(), false)
                };
                let inverse_meta = old_meta.swap_into(self);
                DocUndoPatch {
                    kind: PatchKind::StorySlice {
                        story,
                        start_idx,
                        new_len: restore_len,
                        old_blocks: displaced,
                        old_story_dirty: prev_dirty,
                        old_meta: inverse_meta,
                    },
                }
            }
            PatchKind::PageSetup {
                old_page_setup,
                old_section_dirty,
                old_revision,
            } => DocUndoPatch {
                kind: PatchKind::PageSetup {
                    old_page_setup: std::mem::replace(&mut self.page_setup, old_page_setup),
                    old_section_dirty: std::mem::replace(
                        &mut self.section_dirty,
                        old_section_dirty,
                    ),
                    old_revision: std::mem::replace(&mut self.revision, old_revision),
                },
            },
            PatchKind::Full(mut prev_doc) => {
                let active_tracking = self.track_changes.clone();
                prev_doc.track_changes = active_tracking;
                let current = std::mem::replace(self, *prev_doc);
                DocUndoPatch {
                    kind: PatchKind::Full(Box::new(current)),
                }
            }
        }
    }
}
