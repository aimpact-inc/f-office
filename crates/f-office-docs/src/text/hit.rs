//! The hit test: the text place nearest to a point of a page, and the hyperlink under one.

use f_office::{StoryLink, TextStory};

use super::units::graphemes;
use super::{Cluster, Line, TextPlace, Texts};

impl Line {
    /// How far the page's point `point` lies along the line before or after its clusters, or
    /// its left edge on a line without one: 0 over them.
    fn across(&self, point: (f64, f64)) -> f64 {
        let (x, _) = self.own_point(point);
        let (left, right) = self.span();
        (left - x).max(x - right).max(0.0)
    }

    /// How far the page's point `point` lies above or below its line box, as the line stands:
    /// 0 inside it.
    fn down(&self, point: (f64, f64)) -> f64 {
        let (_, y) = self.own_point(point);
        (self.top - y).max(y - self.bottom).max(0.0)
    }
}

/// The line of `lines` that the page's point `point` goes to: of the lines whose box holds its
/// height the one nearest sideways, or else of the lines over or under it the nearest, which
/// lie in its column, or else the nearest line. A turned line measures in its frame.
fn nearest_line<'a>(lines: &[&'a Line], point: (f64, f64)) -> Option<&'a Line> {
    let all = || lines.iter().copied();
    least(all().filter(|line| line.down(point) <= 0.0), |line| {
        line.across(point)
    })
    .or_else(|| {
        least(all().filter(|line| line.across(point) <= 0.0), |line| {
            line.down(point)
        })
    })
    .or_else(|| least(all(), |line| line.down(point) + line.across(point)))
}

/// The line of `lines` with the least `key`, the first of equal ones.
fn least<'a>(
    lines: impl Iterator<Item = &'a Line>,
    key: impl Fn(&Line) -> f64,
) -> Option<&'a Line> {
    lines.min_by(|a, b| key(a).total_cmp(&key(b)))
}

impl Texts {
    /// The place nearest to the point `point` in points of page `page`, among the lines of
    /// `story` when it is given: in the line that the point goes to, at the grapheme boundary
    /// nearest to it. Left or right of a line, it is the line's end on that side. None for a
    /// page without such lines.
    pub(crate) fn hit(
        &self,
        page: usize,
        point: (f64, f64),
        story: Option<TextStory>,
    ) -> Option<TextPlace> {
        self.hit_where(page, point, |line| story.is_none_or(|story| line == story))
    }

    /// The place nearest to the point `point` in points of page `page`, as [`Texts::hit`]
    /// finds it, among the lines of the stories that `keep` holds.
    pub(crate) fn hit_where(
        &self,
        page: usize,
        point: (f64, f64),
        keep: impl Fn(TextStory) -> bool,
    ) -> Option<TextPlace> {
        let lines: Vec<&Line> = (self.lines(page).iter())
            .filter(|line| keep(line.story))
            .collect();
        let line = nearest_line(&lines, point)?;
        Some(self.place_in_line(line, line.own_point(point).0))
    }

    /// Whether the point `point` in points of page `page` lies on a line: in its line box and
    /// between the left edge of its first cluster and the right edge of its last.
    pub(crate) fn over_line(&self, page: usize, point: (f64, f64)) -> bool {
        self.lines(page).iter().any(|line| {
            !line.clusters.is_empty() && line.down(point) <= 0.0 && line.across(point) <= 0.0
        })
    }

    /// The innermost hyperlink of the text under the point `point` in points of page `page`:
    /// of the cluster whose box holds the point. None away from the clusters, and over a
    /// cluster that no link holds.
    pub(crate) fn link_at(&self, page: usize, point: (f64, f64)) -> Option<&StoryLink> {
        let (line, cluster) = self.lines(page).iter().find_map(|line| {
            if line.down(point) > 0.0 {
                return None;
            }
            let (x, _) = line.own_point(point);
            let cluster =
                (line.clusters.iter()).find(|cluster| cluster.left <= x && x <= cluster.right)?;
            Some((line, cluster))
        })?;
        let paragraph = self.paragraphs(line.story).get(line.paragraph)?;
        // The links come outer first, so the last that holds the cluster is the innermost.
        (paragraph.links.iter().rev())
            .find(|link| link.start_byte <= cluster.start && cluster.start < link.end_byte)
    }

    /// The place of `story` for a drag over page `page`: the hit among its lines on that page,
    /// or else the end of its text on the nearest page before that holds some, or the start
    /// on the nearest page after.
    pub(crate) fn hit_in_story(
        &self,
        page: usize,
        point: (f64, f64),
        story: TextStory,
    ) -> Option<TextPlace> {
        if let Some(place) = self.hit(page, point, Some(story)) {
            return Some(place);
        }
        let of_story = |at: usize| {
            self.lines(at)
                .iter()
                .filter(move |line| line.story == story)
        };
        let before = (0..page).rev().find_map(|at| of_story(at).next_back());
        let after = (page + 1..self.pages.len()).find_map(|at| of_story(at).next());
        before
            .map(|line| line.place(line.text_end()))
            .or_else(|| after.map(|line| line.place(line.start)))
    }

    fn place_in_line(&self, line: &Line, x: f64) -> TextPlace {
        let (Some(first), Some(last)) = (line.clusters.first(), line.clusters.last()) else {
            return line.place(line.start);
        };
        if x <= first.left {
            return line.place(first.edge(false));
        }
        if x >= last.right {
            return line.place(last.edge(true));
        }
        let cluster = line
            .clusters
            .iter()
            .find(|cluster| x < cluster.right)
            .unwrap_or(last);
        line.place(self.place_in_cluster(line, cluster, x))
    }

    /// The offset in `cluster` nearest to `x`: a cluster of several grapheme clusters, such as
    /// a ligature, divides its width evenly between them.
    fn place_in_cluster(&self, line: &Line, cluster: &Cluster, x: f64) -> u32 {
        let text = self.paragraph_text(line.story, line.paragraph);
        let bounds = cluster_graphemes(text, cluster);
        let count = u32::try_from(bounds.len().saturating_sub(1))
            .unwrap_or(1)
            .max(1);
        let width = cluster.right - cluster.left;
        let at = |index: u32| cluster.left + width * f64::from(index) / f64::from(count);
        let nearest = (0..=count)
            .min_by(|&a, &b| (at(a) - x).abs().total_cmp(&(at(b) - x).abs()))
            .unwrap_or(0);
        let index = if cluster.right_to_left {
            count - nearest
        } else {
            nearest
        };
        bounds
            .get(index as usize)
            .copied()
            .unwrap_or(if index == 0 {
                cluster.start
            } else {
                cluster.end
            })
    }
}

/// The offsets of the grapheme cluster boundaries in `cluster`, from its start to its end, of
/// the paragraph text `text`; just its start and end when the text is missing.
pub(super) fn cluster_graphemes(text: &str, cluster: &Cluster) -> Vec<u32> {
    let Some(part) = text.get(cluster.start as usize..cluster.end as usize) else {
        return vec![cluster.start, cluster.end];
    };
    graphemes(part)
        .into_iter()
        .map(|offset| cluster.start + super::text_offset(offset))
        .collect()
}
