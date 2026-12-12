//! The fonts that a document asks for and that the caller lacks (**Font need**): those of its
//! text, which a scan finds without fonts and without a layout, and those that its layout with
//! the caller's fonts looks for, which can name more, such as a family in which the layout looks
//! for a character that a run's font lacks, or a face of a style that the caller lacks.

use f_office_fonts::{FaceStyle, FamilyName};

use crate::{
    Document, Error, FontDatabase, MarkupMode, Options, PreparedDocument, Warning, Warnings,
};

/// A font that a document asks for and that the caller's fonts lack, for its text or for a piece
/// without text that sets a line's height, such as a paragraph mark: the family that the
/// document names, the families that the target tries for it, in order, and the styles of the
/// faces that the document asks for. A caller that adds the faces of those styles of the first
/// of the families that it can get has the text drawn and the lines laid out as with all its
/// fonts.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub struct FontNeed {
    /// The family that the text asks for, none for text that names no font.
    pub family: Option<String>,
    /// The families that the layout tries for the text, in order, the asked family among them.
    pub tried: Vec<String>,
    /// The styles of the faces that the text asks for, each once, in the order of
    /// [`FaceStyle::ALL`]. A family without a face of a style draws its text in another face
    /// with a synthetic bold or italic, as Word does.
    pub faces: Vec<FaceStyle>,
}

impl FontNeed {
    /// The need of the faces of the styles `faces` of the family `family`, for which the layout
    /// tries `tried`.
    #[must_use]
    pub const fn new(family: Option<String>, tried: Vec<String>, faces: Vec<FaceStyle>) -> Self {
        Self {
            family,
            tried,
            faces,
        }
    }

    /// Whether `fonts` has a face of one of the families that the layout tries for the need, so
    /// that the layout finds one.
    fn met_by(&self, fonts: &FontDatabase) -> bool {
        (self.tried.iter()).any(|family| {
            fonts
                .query(&FamilyName::new(family.as_str()), false, false)
                .is_some()
        })
    }
}

/// The fonts that the warnings `warnings` of a layout say the document lacks, each once, in the
/// order of the warnings: each font of which the layout found no face, each font whose text it
/// left out for want of one, and each font of which it lacked a face of a style that a run asks
/// for, with the styles of the faces that it looked for.
#[must_use]
pub fn font_needs(warnings: &Warnings) -> Vec<FontNeed> {
    let mut needs: Vec<FontNeed> = Vec::new();
    for (warning, _) in warnings.iter() {
        let Warning::Docx(
            f_office_docx::Warning::TextNotDrawn {
                asked,
                tried,
                faces,
            }
            | f_office_docx::Warning::FontNotFound {
                asked,
                tried,
                faces,
            }
            | f_office_docx::Warning::FaceNotFound {
                asked,
                tried,
                faces,
            },
        ) = warning
        else {
            continue;
        };
        let family = asked.as_ref().map(ToString::to_string);
        let tried: Vec<String> = tried.iter().map(ToString::to_string).collect();
        match (needs.iter_mut()).find(|need| need.family == family && need.tried == tried) {
            Some(need) => {
                let more: Vec<FaceStyle> = (faces.iter().copied())
                    .filter(|style| !need.faces.contains(style))
                    .collect();
                need.faces.extend(more);
                need.faces.sort_unstable();
            }
            None => needs.push(FontNeed::new(family, tried, faces.clone())),
        }
    }
    needs
}

impl Document {
    /// The fonts that the layout of `docx` under `options` looks for, in any markup mode, and
    /// that `fonts` lacks, each once, in two steps, as a caller that fetches fonts takes them.
    /// First the fonts that the text asks for and of which `fonts` has no face, as
    /// [`PreparedDocument::font_needs`] finds them without a layout. When `fonts` has a face of
    /// each, the fonts that a layout with `fonts` in all markup looks for and lacks, which can
    /// name more, such as a family in which the layout looks for a character that a run's font
    /// lacks; all markup shows every text that another mode shows. A caller adds a face of each
    /// need that it can get and asks again, until the needs name no family that it has not
    /// tried.
    ///
    /// # Errors
    ///
    /// Returns an error when the file is not a readable DOCX package or its content cannot be
    /// laid out, as [`Document::open`] does.
    pub fn fonts_lacking(
        docx: &[u8],
        fonts: &FontDatabase,
        options: &Options,
    ) -> Result<Vec<FontNeed>, Error> {
        let asked = PreparedDocument::open(docx, options)?.font_needs();
        let lacking: Vec<FontNeed> = (asked.into_iter())
            .filter(|need| !need.met_by(fonts))
            .collect();
        if !lacking.is_empty() {
            return Ok(lacking);
        }
        let mut all_markup = options.clone();
        all_markup.markup_mode = MarkupMode::AllMarkup;
        let laid = Self::open(docx, fonts, &all_markup)?;
        Ok(font_needs(&laid.warnings))
    }
}
