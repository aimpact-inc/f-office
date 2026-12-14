//! The balloons of the tracked changes of formatting (**Formatting balloon**) of a print with all
//! markup: which changes of a body paragraph show one, on which line each stands, and its text.

use std::rc::Rc;

use f_office_paint::Rgb;

use super::words::{self, Description, Side};
use super::{AnchorLine, BALLOON_SIZE, CommentMarkup, LineEdges, balloon_blocks, rgb, text_run};
use crate::body::{Block, Paragraph, ParagraphId, RunChange};
use crate::layout::{Layout, Resolved};
use crate::lines::{Line, Piece};
use crate::props::{FontRef, ListLevel, ListRef, MarkChange, ParaProps, RunProps};

/// What a balloon of a change of formatting shows the change of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FormatSlot {
    /// The runs of the indexes `first` to before `end` in the paragraph, which share one change.
    Runs { first: u32, end: u32 },
    /// The paragraph mark.
    Mark,
    /// The paragraph.
    Paragraph,
}

/// The balloon of a change of formatting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FormatBalloon {
    /// What it shows the change of.
    pub(super) slot: FormatSlot,
    /// The color of the change's author, of its outline and its line to the text.
    pub(super) color: Rgb,
    /// The family of its text where the document has no balloon text style.
    family: &'static str,
    /// The label and Word's words for the change, after the label.
    pub(super) text: (&'static str, String),
}

/// The line of a change of formatting's balloon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FormatAnchor {
    /// The paragraph of the change.
    pub(super) paragraph: ParagraphId,
    /// The index of its balloon among the paragraph's.
    pub(super) slot: usize,
    /// Where the line takes the change's text up in the paragraph: the place of its first
    /// character on the line, or the end of the paragraph for the mark and the paragraph.
    position: u32,
    /// The page, from 0.
    pub(super) page: usize,
    /// The line, with the place of the change's first character on it, or of the paragraph's
    /// mark, and none for a change of the paragraph's properties.
    pub(super) line: AnchorLine,
}

impl CommentMarkup<'_> {
    /// Records the balloons of the changes of formatting of the paragraph `paragraph`. A
    /// paragraph's balloons follow from its properties alone, so a later record of the same
    /// paragraph replaces the earlier one with the same balloons.
    fn note_formats(&mut self, paragraph: ParagraphId, balloons: Vec<FormatBalloon>) {
        if balloons.is_empty() {
            self.formats.remove(&paragraph);
        } else {
            self.formats.insert(paragraph, Rc::from(balloons));
        }
    }

    /// Records the changes of formatting whose balloons stand at the line `index`, from 0, of
    /// the paragraph `paragraph`, its last line where `last` says so, whose places on the page
    /// `page` are `edges`: the paragraph's at its first line, a run's where the line holds the
    /// first of its characters on a line, at that character, and the mark's at the last line,
    /// at the end of its text.
    pub(super) fn note_format_lines(
        &mut self,
        line: &Line,
        (paragraph, index, last): (ParagraphId, usize, bool),
        (page, edges): (usize, &LineEdges<'_>),
    ) {
        let Some(balloons) = self.formats.get(&paragraph).cloned() else {
            return;
        };
        for (slot, balloon) in balloons.iter().enumerate() {
            let anchor = match balloon.slot {
                FormatSlot::Runs { first, end } => line
                    .placed
                    .iter()
                    .enumerate()
                    .filter_map(|(own, placed)| match &placed.piece {
                        Piece::Glyph(glyph) => glyph
                            .place
                            .run
                            .filter(|run| (first..end).contains(run))
                            .map(|_| (glyph.place.in_paragraph, edges.left(own))),
                        _ => None,
                    })
                    .min_by_key(|&(position, _)| position),
                FormatSlot::Paragraph => (index == 0).then_some((0, None)),
                FormatSlot::Mark => last.then(|| (u32::MAX, edges.end())),
            };
            if let Some((position, at)) = anchor {
                self.format_anchor(FormatAnchor {
                    paragraph,
                    slot,
                    position,
                    page,
                    line: edges.line(at),
                });
            }
        }
    }

    /// Records the line of a change of formatting's balloon. A later record of the same balloon
    /// whose text starts no later in the paragraph comes from laying the same line out again,
    /// as a table does after it measures its rows, and replaces the earlier one; one whose text
    /// starts later is a later line of the same change, which keeps the earlier one.
    fn format_anchor(&mut self, anchor: FormatAnchor) {
        let key = (anchor.paragraph, anchor.slot);
        if let Some(old) = self
            .format_anchor_slots
            .get(&key)
            .copied()
            .and_then(|slot| self.format_anchors.get_mut(slot))
        {
            if anchor.position <= old.position {
                *old = anchor;
            }
        } else {
            self.format_anchor_slots
                .insert(key, self.format_anchors.len());
            self.format_anchors.push(anchor);
        }
    }
}

impl Layout<'_> {
    /// Records the balloons of the tracked changes of formatting of a body paragraph whose
    /// cascade gave `resolved`, where the target shows them and the pages print all markup.
    pub(in crate::layout) fn note_format_changes(
        &mut self,
        paragraph: &Paragraph,
        resolved: &Resolved,
    ) {
        let changes = paragraph.props.original.is_some()
            || paragraph.props.mark_format_change.is_some()
            || paragraph.runs.iter().any(|run| run.format_change.is_some());
        if !changes
            || self.story.is_some()
            || self.context.markup_mode != crate::revisions::MarkupMode::AllMarkup
        {
            return;
        }
        let Some(family) = crate::layout::decisions::format_balloon_font(&self.context.quirks)
        else {
            return;
        };
        let balloons = self.format_balloons(paragraph, resolved, family);
        self.comment_markup.note_formats(paragraph.id, balloons);
    }

    /// The balloons of the changes of formatting of a paragraph whose cascade gave `resolved`,
    /// in Word's order: the paragraph's, the runs' and the mark's. Each change that changes
    /// what the text shows has one, and a group of adjacent runs with the same change one.
    fn format_balloons(
        &self,
        paragraph: &Paragraph,
        resolved: &Resolved,
        family: &'static str,
    ) -> Vec<FormatBalloon> {
        let mut balloons: Vec<FormatBalloon> = Vec::new();
        if let (Some(original), Some(by)) = (
            paragraph.props.original.as_deref(),
            paragraph.props.original_by.as_deref(),
        ) {
            let description = self.paragraph_change_words(original, &paragraph.props);
            balloons.extend(self.balloon(
                FormatSlot::Paragraph,
                (&by.author, family),
                &description,
            ));
        }
        self.run_balloons(paragraph, resolved, family, &mut balloons);
        let mark = paragraph
            .props
            .mark_format_change
            .as_deref()
            .filter(|_| paragraph.props.mark_change != Some(MarkChange::Deleted));
        if let Some(change) = mark {
            let description = self.run_change_words(change, (None, &resolved.run));
            balloons.extend(self.balloon(
                FormatSlot::Mark,
                (&change.by.author, family),
                &description,
            ));
        }
        balloons
    }

    /// The balloon of a change by `author`, with its text in `family`, that Word describes by
    /// `description`, where the change changes what the text shows.
    fn balloon(
        &self,
        slot: FormatSlot,
        (author, family): (&str, &'static str),
        description: &Description,
    ) -> Option<FormatBalloon> {
        description.changed.then(|| FormatBalloon {
            slot,
            color: rgb(self.context.authors.markup(author).text),
            family,
            text: description.text(),
        })
    }

    /// The runs' balloons of a paragraph whose cascade gave `resolved`, in the order of its runs,
    /// after `balloons`: one for each change of a run, and one for a group of adjacent runs with
    /// the same change and the same character style.
    fn run_balloons(
        &self,
        paragraph: &Paragraph,
        resolved: &Resolved,
        family: &'static str,
        balloons: &mut Vec<FormatBalloon>,
    ) {
        let mut previous: Option<(u32, &RunChange, Option<&str>)> = None;
        for (place, run) in paragraph.runs.iter().enumerate() {
            let Some(change) = run.format_change.as_deref() else {
                continue;
            };
            let index = u32::try_from(place).unwrap_or(u32::MAX);
            let style = run.style.as_deref();
            let joins = previous.is_some_and(|(before, other, other_style)| {
                before.checked_add(1) == Some(index) && other == change && other_style == style
            });
            previous = Some((index, change, style));
            if joins {
                if let Some(FormatBalloon {
                    slot: FormatSlot::Runs { end, .. },
                    ..
                }) = balloons.last_mut()
                    && *end == index
                {
                    *end = index.saturating_add(1);
                }
                continue;
            }
            let base =
                crate::layout::paragraph::run_base(&resolved.run, resolved.lead_bases(), place);
            let description = self.run_change_words(change, (style, base));
            let slot = FormatSlot::Runs {
                first: index,
                end: index.saturating_add(1),
            };
            balloons.extend(self.balloon(slot, (&change.by.author, family), &description));
        }
    }

    /// Word's words for the change of a run's or a paragraph mark's properties, whose character
    /// style after the change is `style` and whose properties start from `base`.
    fn run_change_words(
        &self,
        change: &RunChange,
        (style, base): (Option<&str>, &RunProps),
    ) -> Description {
        let shown = |style: Option<&str>, direct: &RunProps| {
            let mut props = base.clone();
            if let Some(style) = style {
                self.styles.apply_character(&mut props, style);
            }
            props.apply(direct);
            props
        };
        let (old, new) = (
            shown(change.old_style.as_deref(), &change.old),
            shown(style, &change.new),
        );
        let mut description = Description::default();
        if style != change.old_style.as_deref() {
            description.note(
                style
                    .and_then(|id| self.styles.name_of(id))
                    .map(words::style_name),
            );
        }
        let theme = self.shaper.theme();
        let family = |font: &FontRef| theme.family(font).map(str::to_owned);
        words::run_words(
            (
                Side {
                    direct: &change.old,
                    shown: &old,
                },
                Side {
                    direct: &change.new,
                    shown: &new,
                },
            ),
            description,
            &family,
        )
    }

    /// Word's words for the change of a paragraph's direct properties from `original` to
    /// `direct`.
    fn paragraph_change_words(&self, original: &ParaProps, direct: &ParaProps) -> Description {
        let cell = self.column.cell.as_deref();
        let old = self
            .styles
            .paragraph_properties_without_list_level(original, cell);
        let new = self
            .styles
            .paragraph_properties_without_list_level(direct, cell);
        let (old_style, new_style) = (
            self.styles.paragraph_style_name(original.style.as_deref()),
            self.styles.paragraph_style_name(direct.style.as_deref()),
        );
        let mut description = Description::default();
        if old_style != new_style {
            description.note(new_style.map(words::style_name));
        }
        let list = |props: &ParaProps| {
            let level = props.numbering_level.unwrap_or(ListLevel::FIRST).index();
            props.numbering.and_then(ListRef::id).zip(level)
        };
        let (before, after) = (list(&old), list(&new));
        if before != after {
            description.note(after.and_then(|(id, level)| {
                self.numbering
                    .level(id, level)
                    .and_then(|definition| words::list_words(definition, level))
            }));
        }
        words::paragraph_words(
            (
                Side {
                    direct: original,
                    shown: &old,
                },
                Side {
                    direct,
                    shown: &new,
                },
            ),
            description,
        )
    }

    /// The text of a change of formatting's balloon: its label in the bold face of the balloon
    /// font and Word's words for the change in its regular face, in one paragraph at the
    /// balloon size.
    pub(super) fn format_balloon_text(&self, balloon: &FormatBalloon) -> Vec<Block> {
        let label = self.label_props(balloon.family);
        let size = label.size.unwrap_or(BALLOON_SIZE);
        let regular = RunProps {
            bold: None,
            ..label.clone()
        };
        let (text, words) = &balloon.text;
        let mut runs = vec![text_run(label, (*text).to_owned())];
        if !words.is_empty() {
            runs.push(text_run(regular, words.clone()));
        }
        balloon_blocks(&[self.label_paragraph(runs)], size)
    }
}

#[cfg(test)]
mod tests;
