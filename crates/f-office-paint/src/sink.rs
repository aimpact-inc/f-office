//! The one walk of a page's items in painting order ([`Page::painted`]), and the page sink: one
//! set of drawing calls that an output of pages implements, which [`Page::replay`] makes. An
//! output that must hold its state open across a group's items, such as a PDF writer that
//! draws the group in a form of its own, walks [`Page::painted`] itself.

use crate::{
    GlyphRun, GradientItem, GroupClip, ImageItem, Item, Opacity, Page, PathItem, Rect, TilingItem,
};

/// An item that output paints, borrowed from its page: one of the six kinds of item that draw,
/// or the start or the end of a group's clip or of its layer. A group is never one, because its
/// items paint in its place, between the start and the end of its clip when it has one, and
/// inside those, between the start and the end of its layer when its opacity is below a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Painted<'a> {
    /// Glyphs from one font at one size and color.
    Glyphs(&'a GlyphRun),
    /// A filled rectangle.
    Rect(&'a Rect),
    /// A filled path.
    Path(&'a PathItem),
    /// A path filled with an axial or a radial gradient.
    Gradient(&'a GradientItem),
    /// A path filled with copies of a picture laid edge to edge.
    Tiling(&'a TilingItem),
    /// An image scaled to fill a rectangle.
    Image(&'a ImageItem),
    /// The start of a group's clip, which has area: the items up to the matching
    /// [`Painted::ClipEnd`] show nothing outside it. Clips nest.
    ClipStart(&'a GroupClip),
    /// The end of the clip that the last open [`Painted::ClipStart`] started.
    ClipEnd,
    /// The start of a group's layer, whose opacity is above none and below a whole: the items
    /// up to the matching [`Painted::LayerEnd`] paint one over another as one picture of their
    /// own, which then lies over what is under it at the opacity ([`crate::Group::opacity`]).
    /// Layers nest, also inside clips and clips inside them.
    LayerStart(Opacity),
    /// The end of the layer that the last open [`Painted::LayerStart`] started.
    LayerEnd,
}

impl Painted<'_> {
    /// Whether the item draws: one of the six kinds of item that draw, and not the start or the
    /// end of a clip or a layer.
    #[must_use]
    pub const fn draws(&self) -> bool {
        match self {
            Self::Glyphs(_)
            | Self::Rect(_)
            | Self::Path(_)
            | Self::Gradient(_)
            | Self::Tiling(_)
            | Self::Image(_) => true,
            Self::ClipStart(_) | Self::ClipEnd | Self::LayerStart(_) | Self::LayerEnd => false,
        }
    }
}

/// An output of pages, such as the raster: one call for each kind of item that paints.
/// [`Page::replay`] makes the calls in painting order, so the output never walks the items
/// itself.
pub trait PageSink {
    /// Why the output stops drawing the page.
    type Error;

    /// Draws glyphs from one font at one size and color.
    ///
    /// # Errors
    ///
    /// Returns an error when the output cannot draw the run, such as a font that it lacks.
    fn glyphs(&mut self, run: &GlyphRun) -> Result<(), Self::Error>;

    /// Fills a rectangle.
    ///
    /// # Errors
    ///
    /// Returns an error when the output cannot fill it.
    fn rect(&mut self, rect: &Rect) -> Result<(), Self::Error>;

    /// Fills a path.
    ///
    /// # Errors
    ///
    /// Returns an error when the output cannot fill it.
    fn path(&mut self, path: &PathItem) -> Result<(), Self::Error>;

    /// Fills a path with an axial or a radial gradient.
    ///
    /// # Errors
    ///
    /// Returns an error when the output cannot fill it.
    fn gradient(&mut self, gradient: &GradientItem) -> Result<(), Self::Error>;

    /// Fills a path with copies of a picture laid edge to edge.
    ///
    /// # Errors
    ///
    /// Returns an error when the output cannot fill it.
    fn tiling(&mut self, tiling: &TilingItem) -> Result<(), Self::Error>;

    /// Draws an image scaled to fill its rectangle.
    ///
    /// # Errors
    ///
    /// Returns an error when the output cannot draw it.
    fn image(&mut self, image: &ImageItem) -> Result<(), Self::Error>;

    /// Starts a clip, which has area: the calls up to the matching [`PageSink::clip_end`] show
    /// nothing outside it, nor outside the clips that are open around it.
    ///
    /// # Errors
    ///
    /// Returns an error when the output cannot clip.
    fn clip_start(&mut self, clip: &GroupClip) -> Result<(), Self::Error>;

    /// Ends the clip that the last open [`PageSink::clip_start`] started.
    ///
    /// # Errors
    ///
    /// Returns an error when the output cannot end the clip.
    fn clip_end(&mut self) -> Result<(), Self::Error>;

    /// Starts a layer of `opacity`, above none and below a whole: the calls up to the matching
    /// [`PageSink::layer_end`] paint one over another as one picture of their own, which then
    /// lies over what is under it at `opacity`.
    ///
    /// # Errors
    ///
    /// Returns an error when the output cannot start the layer.
    fn layer_start(&mut self, opacity: Opacity) -> Result<(), Self::Error>;

    /// Ends the layer that the last open [`PageSink::layer_start`] started, and lays it over
    /// what is under it.
    ///
    /// # Errors
    ///
    /// Returns an error when the output cannot end the layer.
    fn layer_end(&mut self) -> Result<(), Self::Error>;
}

impl Page {
    /// The items that output paints, in painting order: each group's items take the group's
    /// place, between the start and the end of its clip, and inside those, between the start
    /// and the end of its layer when its opacity is below a whole. A group whose clip has no
    /// area or whose opacity is none shows nothing, so it gives nothing. An output draws them
    /// through [`Page::replay`]; callers that inspect painted items directly read them here.
    #[must_use]
    pub fn painted(&self) -> Vec<Painted<'_>> {
        let mut painted = Vec::new();
        for item in &self.items {
            item.paint_into(&mut painted);
        }
        painted
    }

    /// Sends each item of [`Page::painted`] to `sink`, in order.
    ///
    /// # Errors
    ///
    /// Returns the first error of the sink, and makes no call after it.
    pub fn replay<S: PageSink>(&self, sink: &mut S) -> Result<(), S::Error> {
        self.painted().into_iter().try_for_each(|item| match item {
            Painted::Glyphs(run) => sink.glyphs(run),
            Painted::Rect(rect) => sink.rect(rect),
            Painted::Path(path) => sink.path(path),
            Painted::Gradient(gradient) => sink.gradient(gradient),
            Painted::Tiling(tiling) => sink.tiling(tiling),
            Painted::Image(image) => sink.image(image),
            Painted::ClipStart(clip) => sink.clip_start(clip),
            Painted::ClipEnd => sink.clip_end(),
            Painted::LayerStart(opacity) => sink.layer_start(opacity),
            Painted::LayerEnd => sink.layer_end(),
        })
    }
}

impl Item {
    /// Adds the items that output paints for this item to `painted`: the item itself, or the
    /// items of a group between the start and the end of its clip and of its layer, or nothing
    /// for a group that shows nothing.
    fn paint_into<'a>(&'a self, painted: &mut Vec<Painted<'a>>) {
        match self {
            Self::Glyphs(run) => painted.push(Painted::Glyphs(run)),
            Self::Rect(rect) => painted.push(Painted::Rect(rect)),
            Self::Path(path) => painted.push(Painted::Path(path)),
            Self::Gradient(gradient) => painted.push(Painted::Gradient(gradient)),
            Self::Tiling(tiling) => painted.push(Painted::Tiling(tiling)),
            Self::Image(image) => painted.push(Painted::Image(image)),
            Self::Group(group) => {
                if group.shows_nothing() {
                    return;
                }
                let clip = group.clip.as_ref();
                if let Some(clip) = clip {
                    painted.push(Painted::ClipStart(clip));
                }
                let layer = group.opacity < Opacity::FULL;
                if layer {
                    painted.push(Painted::LayerStart(group.opacity));
                }
                for item in &group.items {
                    item.paint_into(painted);
                }
                if layer {
                    painted.push(Painted::LayerEnd);
                }
                if clip.is_some() {
                    painted.push(Painted::ClipEnd);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PageSink;
    use crate::{
        FillRule, GlyphRun, GradientItem, Group, GroupClip, GroupPlaces, ImageItem, Item, Opacity,
        Page, PathItem, Rect, Rgb, TilingItem,
    };
    use f_office_units::Length;

    /// A sink that writes down the left edge of each rectangle, a mark for each path (0) and
    /// each gradient (9), the left edge of each clip's start as a negative number, a mark for
    /// each clip's end (-100), the share of each layer's opacity, and a mark for each layer's
    /// end (-1000), and stops at a rectangle at `stop`.
    struct Calls {
        made: Vec<i64>,
        stop: i64,
    }

    impl PageSink for Calls {
        type Error = i64;

        fn glyphs(&mut self, _: &GlyphRun) -> Result<(), i64> {
            Err(-1)
        }

        fn rect(&mut self, rect: &Rect) -> Result<(), i64> {
            let x = rect.x.units();
            if x == self.stop {
                return Err(x);
            }
            self.made.push(x);
            Ok(())
        }

        fn path(&mut self, _: &PathItem) -> Result<(), i64> {
            self.made.push(0);
            Ok(())
        }

        fn gradient(&mut self, _: &GradientItem) -> Result<(), i64> {
            self.made.push(9);
            Ok(())
        }

        fn tiling(&mut self, _: &TilingItem) -> Result<(), i64> {
            Err(-3)
        }

        fn image(&mut self, _: &ImageItem) -> Result<(), i64> {
            Err(-2)
        }

        fn clip_start(&mut self, clip: &GroupClip) -> Result<(), i64> {
            let left = clip
                .commands
                .iter()
                .flat_map(crate::PathCommand::points)
                .map(|p| p.x.units());
            self.made.push(-left.min().unwrap_or_default());
            Ok(())
        }

        fn clip_end(&mut self) -> Result<(), i64> {
            self.made.push(-100);
            Ok(())
        }

        fn layer_start(&mut self, opacity: Opacity) -> Result<(), i64> {
            self.made.push(opacity.share());
            Ok(())
        }

        fn layer_end(&mut self) -> Result<(), i64> {
            self.made.push(-1000);
            Ok(())
        }
    }

    fn clip(x: i64, width: i64) -> GroupClip {
        let u = Length::from_units;
        GroupClip::rect(u(x), Length::ZERO, u(width), u(1))
    }

    fn rect(x: i64) -> Item {
        Item::Rect(Rect {
            x: Length::from_units(x),
            y: Length::ZERO,
            width: Length::from_units(1),
            height: Length::from_units(1),
            color: Rgb::BLACK,
        })
    }

    /// Rectangles at 1 to 4, with 2, a path and a gradient in a group inside a group, which
    /// clips them at 7, and a rectangle at 5 in a group whose clip has no area.
    fn page() -> Page {
        let path = Item::Path(PathItem {
            commands: Vec::new(),
            color: Rgb::BLACK,
            fill_rule: FillRule::NonZero,
        });
        let origin = crate::Point {
            x: Length::ZERO,
            y: Length::ZERO,
        };
        let gradient = Item::Gradient(GradientItem::new(
            Vec::new(),
            FillRule::NonZero,
            (origin, origin),
            Vec::new(),
        ));
        Page {
            width: Length::from_units(10),
            height: Length::from_units(10),
            orientation: crate::Orientation::Portrait,
            items: vec![
                rect(1),
                Item::Group(Group::new(vec![
                    Item::Group(Group {
                        items: vec![rect(2), path, gradient],
                        clip: Some(clip(7, 1)),
                        places: GroupPlaces::Own,
                        opacity: Opacity::clamped(40_000),
                    }),
                    rect(3),
                ])),
                rect(4),
                Item::Group(Group {
                    items: vec![rect(5)],
                    clip: Some(clip(8, 0)),
                    places: GroupPlaces::Own,
                    opacity: Opacity::FULL,
                }),
                Item::Group(Group::at_opacity(vec![rect(6)], Opacity::clamped(0))),
            ],
        }
    }

    #[test]
    fn replays_a_groups_items_in_its_place_inside_its_clip_and_its_layer() {
        let mut calls = Calls {
            made: Vec::new(),
            stop: 0,
        };
        assert_eq!(page().replay(&mut calls), Ok(()));
        assert_eq!(calls.made, [1, -7, 40_000, 2, 0, 9, -1000, -100, 3, 4]);
    }

    #[test]
    fn stops_at_the_first_error_of_the_sink() {
        let mut calls = Calls {
            made: Vec::new(),
            stop: 3,
        };
        assert_eq!(page().replay(&mut calls), Err(3));
        assert_eq!(calls.made, [1, -7, 40_000, 2, 0, 9, -1000, -100]);
    }
}
