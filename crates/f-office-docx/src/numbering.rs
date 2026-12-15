//! Numbered and bulleted lists.

mod forms;
mod references;

pub use forms::Form;
pub use references::{NumberContext, ReferenceKind};

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::rc::Rc;

use f_office_paint::Image;
use f_office_units::Length;
use f_office_xml::enumeration::{Values, another, own};
use f_office_xml::{Document, NodeId};

use crate::ns::{A, MC, O, R, V, W, WP};
use crate::numbers;
use crate::on_off;
use crate::params::{
    ALPHABET_LETTERS, CARDINAL_TEXT_LIMIT, DECIMAL_PLACES, LETTER_LIMIT, LIST_LEVELS as LEVELS,
    ROMAN_LIMIT, ROMAN_NUMERALS, SIGN_REPEATS,
};
use crate::props::{ParaProps, RunProps};
use crate::reader::settings::{BuiltIn, ReaderSettings};
use crate::reader::{PartReader, child_val};

/// The key of Word's built-in list, which no abstract list ID of a numbering part can match
/// because those are numbers.
const BUILT_IN: &str = "built-in ";

/// How a level formats its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// 1, 2, 3.
    Decimal,
    /// 01, 02, 03.
    DecimalZero,
    /// a, b, c.
    LowerLetter,
    /// A, B, C.
    UpperLetter,
    /// i, ii, iii.
    LowerRoman,
    /// I, II, III.
    UpperRoman,
    /// One, Two, Three: the number in English words.
    CardinalText,
    /// First, Second, Third: the English ordinal in words.
    OrdinalText,
    /// The number in signs of its own form, such as East Asian numerals.
    Signs(Form),
    /// The level text as written, such as a bullet character.
    Bullet,
    /// No label at all.
    Nothing,
}

/// The 63 names of `ST_NumberFormat` in the order of `wml.xsd`, the format of a number in a
/// list, a page number or a note. The tests of the tables that read the type check them against
/// this list.
pub(crate) const NUMBER_FORMATS: &[&str] = &[
    "decimal",
    "upperRoman",
    "lowerRoman",
    "upperLetter",
    "lowerLetter",
    "ordinal",
    "cardinalText",
    "ordinalText",
    "hex",
    "chicago",
    "ideographDigital",
    "japaneseCounting",
    "aiueo",
    "iroha",
    "decimalFullWidth",
    "decimalHalfWidth",
    "japaneseLegal",
    "japaneseDigitalTenThousand",
    "decimalEnclosedCircle",
    "decimalFullWidth2",
    "aiueoFullWidth",
    "irohaFullWidth",
    "decimalZero",
    "bullet",
    "ganada",
    "chosung",
    "decimalEnclosedFullstop",
    "decimalEnclosedParen",
    "decimalEnclosedCircleChinese",
    "ideographEnclosedCircle",
    "ideographTraditional",
    "ideographZodiac",
    "ideographZodiacTraditional",
    "taiwaneseCounting",
    "ideographLegalTraditional",
    "taiwaneseCountingThousand",
    "taiwaneseDigital",
    "chineseCounting",
    "chineseLegalSimplified",
    "chineseCountingThousand",
    "koreanDigital",
    "koreanCounting",
    "koreanLegal",
    "koreanDigital2",
    "vietnameseCounting",
    "russianLower",
    "russianUpper",
    "none",
    "numberInDash",
    "hebrew1",
    "hebrew2",
    "arabicAlpha",
    "arabicAbjad",
    "hindiVowels",
    "hindiConsonants",
    "hindiNumbers",
    "hindiCounting",
    "thaiLetters",
    "thaiNumbers",
    "thaiCounting",
    "bahtText",
    "dollarText",
    "custom",
];

/// `ST_NumberFormat` of a list level and of the notes: each format that [`Format`] lacks is
/// drawn as decimal.
pub(crate) const FORMAT: &Values<Format> = &Values::with_others(
    &[
        own("decimal", Format::Decimal),
        own("decimalZero", Format::DecimalZero),
        own("lowerLetter", Format::LowerLetter),
        own("upperLetter", Format::UpperLetter),
        own("lowerRoman", Format::LowerRoman),
        own("upperRoman", Format::UpperRoman),
        own("cardinalText", Format::CardinalText),
        own("ordinalText", Format::OrdinalText),
        own("bullet", Format::Bullet),
        own("none", Format::Nothing),
        own("ordinal", signs(Form::Ordinal)),
        own(
            "chicago",
            signs(Form::Repeated(&forms::CHICAGO, SIGN_REPEATS)),
        ),
        own(
            "ideographDigital",
            signs(Form::Digits(&forms::IDEOGRAPH_DIGITS)),
        ),
        own(
            "japaneseCounting",
            signs(Form::Counting(&forms::JAPANESE_COUNTING)),
        ),
        own("aiueo", signs(Form::Cycled(&forms::AIUEO))),
        own("iroha", signs(Form::Cycled(&forms::IROHA))),
        own(
            "decimalFullWidth",
            signs(Form::Digits(&forms::FULL_WIDTH_DIGITS)),
        ),
        own("decimalHalfWidth", Format::Decimal),
        own(
            "japaneseLegal",
            signs(Form::Counting(&forms::JAPANESE_LEGAL)),
        ),
        own(
            "japaneseDigitalTenThousand",
            signs(Form::DigitsBelowTenThousand(&forms::IDEOGRAPH_DIGITS)),
        ),
        own(
            "decimalEnclosedCircle",
            signs(Form::Listed(&forms::ENCLOSED_CIRCLE)),
        ),
        own(
            "decimalFullWidth2",
            signs(Form::Digits(&forms::FULL_WIDTH_DIGITS)),
        ),
        own(
            "aiueoFullWidth",
            signs(Form::Cycled(&forms::AIUEO_FULL_WIDTH)),
        ),
        own(
            "irohaFullWidth",
            signs(Form::Cycled(&forms::IROHA_FULL_WIDTH)),
        ),
        own("ganada", signs(Form::Cycled(&forms::GANADA))),
        own("chosung", signs(Form::Cycled(&forms::CHOSUNG))),
        own(
            "decimalEnclosedFullstop",
            signs(Form::Listed(&forms::ENCLOSED_FULL_STOP)),
        ),
        own(
            "decimalEnclosedParen",
            signs(Form::Listed(&forms::ENCLOSED_PARENTHESES)),
        ),
        own(
            "decimalEnclosedCircleChinese",
            signs(Form::Listed(ENCLOSED_CIRCLE_TO_TEN)),
        ),
        own(
            "ideographEnclosedCircle",
            signs(Form::Listed(&forms::IDEOGRAPH_ENCLOSED_CIRCLE)),
        ),
        own("ideographTraditional", signs(Form::Listed(&forms::STEMS))),
        own("ideographZodiac", signs(Form::Listed(&forms::BRANCHES))),
        own("ideographZodiacTraditional", signs(Form::StemsAndBranches)),
        own(
            "taiwaneseCounting",
            signs(Form::ShortCounting(
                &forms::CHINESE_COUNTING,
                &forms::CIRCLE_ZERO_DIGITS,
            )),
        ),
        own(
            "ideographLegalTraditional",
            signs(Form::Counting(&forms::TRADITIONAL_LEGAL)),
        ),
        own(
            "taiwaneseCountingThousand",
            signs(Form::Counting(&forms::TAIWANESE_COUNTING)),
        ),
        own(
            "taiwaneseDigital",
            signs(Form::Digits(&forms::CIRCLE_ZERO_DIGITS)),
        ),
        own(
            "chineseCounting",
            signs(Form::ShortCounting(
                &forms::CHINESE_COUNTING,
                &forms::CIRCLE_ZERO_DIGITS,
            )),
        ),
        own(
            "chineseLegalSimplified",
            signs(Form::Counting(&forms::SIMPLIFIED_LEGAL)),
        ),
        own(
            "chineseCountingThousand",
            signs(Form::Counting(&forms::CHINESE_COUNTING)),
        ),
        own("koreanDigital", signs(Form::Digits(&forms::KOREAN_DIGITS))),
        own(
            "koreanCounting",
            signs(Form::Counting(&forms::KOREAN_COUNTING)),
        ),
        own("koreanLegal", signs(Form::KoreanWords)),
        own("koreanDigital2", signs(Form::Digits(&forms::HANJA_DIGITS))),
        own(
            "russianLower",
            signs(Form::Repeated(&forms::RUSSIAN_LOWER, SIGN_REPEATS)),
        ),
        own(
            "russianUpper",
            signs(Form::Repeated(&forms::RUSSIAN_UPPER, SIGN_REPEATS)),
        ),
        own("numberInDash", signs(Form::InDashes)),
        own("hebrew1", signs(Form::Hebrew)),
        own(
            "arabicAlpha",
            signs(Form::Repeated(&forms::ARABIC_ALPHA, forms::ARABIC_REPEATS)),
        ),
        own(
            "arabicAbjad",
            signs(Form::Repeated(&forms::ARABIC_ABJAD, forms::ARABIC_REPEATS)),
        ),
        own(
            "hindiNumbers",
            signs(Form::WrappedDigits(&forms::DEVANAGARI_DIGITS)),
        ),
        own(
            "thaiNumbers",
            signs(Form::WrappedDigits(&forms::THAI_DIGITS)),
        ),
        own("bahtText", Format::Decimal),
        own("dollarText", Format::Decimal),
    ],
    NUMBER_FORMATS,
    Format::Decimal,
);

/// The number format (`ST_NumberFormat`) of the attribute `name` of `node`, as the reader's
/// target writes it: a format of [`Form`] or `ordinalText` is decimal where the target writes
/// such formats in digits, but a number in dashes keeps them.
pub(crate) fn read_format(reader: &mut PartReader, node: NodeId, name: &str) -> Option<Format> {
    let format = reader.enumeration(node, name, FORMAT)?;
    Some(reader.number_formats().format(format))
}

/// A format of [`Form`].
const fn signs(form: Form) -> Format {
    Format::Signs(form)
}

/// The circled numbers of `decimalEnclosedCircleChinese`, which ends at ten, as
/// `ideographEnclosedCircle` does.
const ENCLOSED_CIRCLE_TO_TEN: &[&str] = forms::ENCLOSED_CIRCLE
    .split_at(forms::IDEOGRAPH_ENCLOSED_CIRCLE.len())
    .0;

/// What follows the label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suffix {
    /// A tab.
    Tab,
    /// A space.
    Space,
    /// Nothing.
    Nothing,
    /// The gap of a level in the numbering of Word 6 and Word 95 (`w:legacy`): the text
    /// starts `indent` after the start of the label, and at least `space` after its end.
    Legacy {
        /// The least space between the label and the text (`w:legacySpace`).
        space: Length,
        /// The distance from the start of the label to the text (`w:legacyIndent`).
        indent: Length,
    },
}

/// Where a label lies on the start of the first line (`w:lvlJc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabelAlign {
    /// The label starts there.
    #[default]
    Left,
    /// The label is centered there.
    Center,
    /// The label ends there.
    Right,
}

/// One level of a list definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Level {
    /// The first number.
    pub start: i64,
    /// The number format.
    pub format: Format,
    /// The label template, in which `%1` to `%9` stand for the numbers of the levels.
    pub text: String,
    /// Whether the label writes the numbers of all levels in decimal digits (`w:isLgl`).
    pub legal: bool,
    /// What follows the label.
    pub suffix: Suffix,
    /// Where the label lies on the start of the first line.
    pub align: LabelAlign,
    /// Paragraph properties of the level, such as its indent and tab stops.
    pub para: ParaProps,
    /// Run properties of the label.
    pub run: RunProps,
    /// The picture bullet that the label shows instead of its text (`w:lvlPicBulletId`).
    pub picture: Option<String>,
}

/// A label for one paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    /// The text.
    pub text: String,
    /// The number of the paragraph at its own level.
    pub value: i64,
    /// The number context that REF fields use for this paragraph.
    pub reference: NumberContext,
    /// The run properties of the level.
    pub run: RunProps,
    /// What follows the label.
    pub suffix: Suffix,
    /// Where the label lies on the start of the first line.
    pub align: LabelAlign,
    /// Whether the label shows a picture bullet instead of its text.
    pub picture: bool,
    /// The resolved image of the picture bullet, when the numbering part supplies one.
    pub(crate) bullet_image: Option<Image>,
    /// The declared shape or inline extent size `(width, height)` of the picture bullet, if any.
    pub(crate) bullet_size: Option<(Length, Length)>,
}

/// A picture bullet definition (`w:numPicBullet`) in `word/numbering.xml`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PictureBullet {
    /// Relationship ID (`r:id` of `v:imagedata` or `r:embed` of `a:blip`) inside
    /// `word/_rels/numbering.xml.rels`, if the definition names an image.
    embed: Option<String>,
    /// Declared size `(width, height)` from `v:shape/@style` or `wp:extent`, if present.
    size: Option<(Length, Length)>,
    /// Loaded image once `word/_rels/numbering.xml.rels` resolves `embed`.
    image: Option<Image>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Instance {
    abstract_id: String,
    starts: HashMap<usize, i64>,
    levels: HashMap<usize, Level>,
}

/// The list definitions of the numbering part: its abstract lists, its list instances and its
/// picture bullets, which the layout only reads.
#[derive(Clone, Debug, Default)]
struct ListDefinitions {
    abstracts: HashMap<String, HashMap<usize, Level>>,
    instances: HashMap<NonZeroU32, Instance>,
    /// The picture bullets (`w:numPicBullet`), keyed by `w:numPicBulletId`.
    pictures: HashMap<String, PictureBullet>,
    /// The name of the numbering part, which the warnings of its labels name.
    part: Rc<f_office_warnings::Name>,
    /// Whether the built-in list numbers the lists that the part does not define, as instances
    /// that share its counters (`BuiltInList::ForUndefined`).
    built_in_for_undefined: bool,
    /// The lookups that the definitions did not answer from what the part defines.
    missed: RefCell<MissedLists>,
}

/// Whether `now` keeps every entry of `before` as it is under its key.
fn kept<K: Eq + std::hash::Hash, V: PartialEq>(
    now: &HashMap<K, V>,
    before: &HashMap<K, V>,
) -> bool {
    before
        .iter()
        .all(|(key, value)| now.get(key) == Some(value))
}

/// The lookups in list definitions that the part did not answer: the list IDs that took the
/// built-in list or no list in place of an instance of the part, and the IDs of abstract lists
/// and picture bullets that it does not define. They are what the text read and laid out with
/// the definitions took for a missing definition.
#[derive(Clone, Debug, Default)]
struct MissedLists {
    lists: HashSet<NonZeroU32>,
    abstracts: HashSet<Box<str>>,
    pictures: HashSet<Box<str>>,
}

impl MissedLists {
    /// Notes the ID `id` in `ids`, once.
    fn note(ids: &mut HashSet<Box<str>>, id: &str) {
        if !ids.contains(id) {
            ids.insert(Box::from(id));
        }
    }

    /// Takes the lookups of `other` as its own.
    fn take(&mut self, other: &Self) {
        self.lists.extend(other.lists.iter().copied());
        for id in &other.abstracts {
            Self::note(&mut self.abstracts, id);
        }
        for id in &other.pictures {
            Self::note(&mut self.pictures, id);
        }
    }
}

/// The numbering part with its counters.
#[derive(Clone, Debug, Default)]
pub struct Numbering {
    /// The list definitions, which every copy of the numbering shares: a copy, such as the
    /// one that a trial of the layout keeps to go back to, copies only the counters.
    definitions: Rc<ListDefinitions>,
    /// The counters, the only part that the layout changes.
    counters: ListCounters,
}

impl Numbering {
    /// Whether two numbering states of the same document have identical list counters.
    #[must_use]
    pub(crate) fn counters_eq(&self, other: &Self) -> bool {
        self.counters == other.counters
    }
}

/// The list counters: the counters of the lists and the list IDs that have started their
/// levels again, in the new and the original text. They are what the layout changes in the
/// numbering, so two numberings of one document with equal list counters number every
/// paragraph alike.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListCounters {
    /// The counters of the new text and of the original text, by list definition.
    levels: [HashMap<String, [LevelCount; LEVELS]>; 2],
    /// The list IDs that have started their levels again, in the new and the original text: an
    /// instance that overrides a start does so once, and so does a list ID of the shared
    /// built-in list.
    started: [std::collections::HashSet<NonZeroU32>; 2],
}

/// One level's place in the count of its list definition.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LevelCount {
    /// The level's count: the number of its last paragraph, or the start that a deeper
    /// paragraph gave it.
    count: Option<i64>,
    /// The start that the paragraph that last reset the level gave it.
    reset: Option<i64>,
    /// Whether a paragraph at the level has numbered it since its last reset. Until one has,
    /// labels show the level's start rather than its count.
    numbered: bool,
}

impl LevelCount {
    /// A level that a paragraph reset, with the start `start` for its next paragraph.
    const fn reset_to(start: Option<i64>) -> Self {
        Self {
            count: None,
            reset: start,
            numbered: false,
        }
    }
}

/// What a paragraph of a list starts again before it counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Restart {
    /// Nothing: a list ID without an override, or a level that its instance does not override.
    Nothing,
    /// The paragraph's own level, which takes the instance's override as its next number.
    Level(i64),
    /// Every level, for a list ID of the shared built-in list.
    Every,
}

/// The text that a counter counts: the new text, without the paragraphs whose mark is deleted,
/// or the original text, without those whose mark is inserted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Text {
    New = 0,
    Original = 1,
}

impl ListDefinitions {
    fn read_abstract(&mut self, reader: &mut PartReader, node: NodeId) {
        let doc = reader.doc;
        let Some(id) = doc.attribute(node, Some(W), "abstractNumId") else {
            return;
        };
        let levels = doc
            .child_elements(node)
            .filter(|n| doc.is(*n, W, "lvl"))
            .filter_map(|n| read_level(reader, n))
            .collect();
        self.abstracts.insert(id.to_owned(), levels);
    }

    fn read_instance(reader: &mut PartReader, node: NodeId) -> Option<(NonZeroU32, Instance)> {
        let doc = reader.doc;
        // An instance with the ID 0 numbers no paragraph, since that ID only removes a list
        // (ECMA-376 17.9.18, `ListRef`).
        let id = reader
            .number::<u32>(node, "numId", numbers::NOT_NEGATIVE)
            .and_then(NonZeroU32::new)?;
        let abstract_id = child_val(doc, node, "abstractNumId")?;
        let mut instance = Instance {
            abstract_id: abstract_id.to_owned(),
            ..Instance::default()
        };
        for item in doc
            .child_elements(node)
            .filter(|n| doc.is(*n, W, "lvlOverride"))
        {
            read_override(reader, item, &mut instance);
        }
        Some((id, instance))
    }

    /// Resolves `slot_by_id` against `slots` after parsing `word/numbering.xml`.
    ///
    /// Word maps each `w:num`'s `numId` to its 0-based slot in the current instance table, and
    /// clears that table without clearing the `numId -> slot` map if a later `w:abstractNum`
    /// appears after `w:num`. When no `w:num` follows a trailing `w:abstractNum`, the cleared
    /// table disables the built-in fallback for the part as well.
    fn resolve_slots(&mut self, slots: &[Instance], slot_by_id: &HashMap<NonZeroU32, usize>) {
        for (&id, &slot) in slot_by_id {
            if let Some(instance) = slots.get(slot) {
                self.instances.insert(id, instance.clone());
            }
        }
        if slots.is_empty() && !slot_by_id.is_empty() {
            self.abstracts.remove(BUILT_IN);
        }
    }
}

impl ListDefinitions {
    /// The abstract list of a list instance, and the instance if the part defines it.
    fn list(&self, num_id: NonZeroU32) -> Option<(&str, Option<&Instance>)> {
        if let Some(instance) = self.instances.get(&num_id)
            && (!self.built_in_for_undefined || self.abstracts.contains_key(&instance.abstract_id))
        {
            return Some((&instance.abstract_id, Some(instance)));
        }
        self.abstracts
            .contains_key(BUILT_IN)
            .then_some((BUILT_IN, None))
    }

    /// No definitions, with Word's built-in list for the lists that a part does not define
    /// where `built_in` numbers them.
    fn for_undefined(built_in: BuiltIn) -> Self {
        let mut definitions = Self::default();
        if built_in.for_undefined {
            definitions.built_in_for_undefined = true;
            definitions
                .abstracts
                .insert(BUILT_IN.to_owned(), built_in_levels(built_in));
        }
        definitions
    }
}

/// The levels of Word's built-in list: decimal labels such as "1." and a tab, each level
/// showing its own number. With an indent step, each level hangs its label by that step left of
/// its text, which lies one step further right for each level; without one the levels have no
/// indent.
fn built_in_levels(built_in: BuiltIn) -> HashMap<usize, Level> {
    (0..LEVELS)
        .map(|index| {
            let para = match built_in.indent_step {
                None => ParaProps::default(),
                Some(step) => ParaProps {
                    indent_left: i64::try_from(index + 1)
                        .ok()
                        .and_then(|steps| step.checked_mul(steps)),
                    indent_first: Length::ZERO.checked_sub(step),
                    ..ParaProps::default()
                },
            };
            let level = Level {
                start: 1,
                format: Format::Decimal,
                text: format!("%{}.", index + 1),
                legal: false,
                suffix: Suffix::Tab,
                align: LabelAlign::Left,
                para,
                run: RunProps::default(),
                picture: None,
            };
            (index, level)
        })
        .collect()
}

impl Numbering {
    /// The name of the numbering part, which the warnings of its labels name: empty for the
    /// numbering of a document without one.
    pub(crate) fn part(&self) -> &Rc<f_office_warnings::Name> {
        &self.definitions.part
    }

    /// Reads `word/numbering.xml`, with the built-in list where the reader's settings
    /// `settings` say so.
    pub(crate) fn read(reader: &mut PartReader, root: NodeId, settings: ReaderSettings) -> Self {
        let doc = reader.doc;
        let pictures = doc
            .child_elements(root)
            .filter(|node| doc.is(*node, W, "numPicBullet"))
            .filter_map(|node| {
                let id = doc.attribute(node, Some(W), "numPicBulletId")?;
                let (embed, size) = bullet_image_spec(doc, node);
                let bullet = PictureBullet {
                    embed,
                    size,
                    image: None,
                };
                Some((id.to_owned(), bullet))
            })
            .collect();
        let mut definitions = ListDefinitions {
            pictures,
            part: Rc::new(f_office_warnings::Name::new(reader.part())),
            ..ListDefinitions::for_undefined(settings.built_in_list())
        };
        // An abstract list with `w:numStyleLink` takes its levels from the numbering style it
        // names, which the abstract list with that `w:styleLink` defines.
        let mut uses_style = HashMap::new();
        let mut defines_style = HashMap::new();
        let mut slots = Vec::new();
        let mut slot_by_id = HashMap::new();
        for node in doc.child_elements(root) {
            if doc.is(node, W, "abstractNum") {
                slots.clear();
                let id = doc.attribute(node, Some(W), "abstractNumId").unwrap_or("");
                if let Some(style) = child_val(doc, node, "numStyleLink") {
                    uses_style.insert(id.to_owned(), style.to_owned());
                }
                if let Some(style) = child_val(doc, node, "styleLink") {
                    defines_style.insert(style.to_owned(), id.to_owned());
                }
                definitions.read_abstract(reader, node);
            } else if doc.is(node, W, "num")
                && let Some((id, instance)) = ListDefinitions::read_instance(reader, node)
            {
                let slot = slots.len();
                slots.push(instance);
                slot_by_id.insert(id, slot);
            }
        }
        definitions.resolve_slots(&slots, &slot_by_id);
        for instance in definitions.instances.values_mut() {
            let defining = uses_style
                .get(&instance.abstract_id)
                .and_then(|style| defines_style.get(style));
            if let Some(defining) = defining {
                instance.abstract_id.clone_from(defining);
            }
        }
        Self {
            definitions: Rc::new(definitions),
            counters: ListCounters::default(),
        }
    }

    /// Whether any picture bullet definition (`w:numPicBullet`) names an image relationship.
    pub(crate) fn has_picture_embeds(&self) -> bool {
        self.definitions
            .pictures
            .values()
            .any(|bullet| bullet.embed.is_some())
    }

    /// Attaches decoded images from `word/_rels/numbering.xml.rels` to each picture bullet that
    /// names a relationship ID.
    pub(crate) fn attach_images(&mut self, find: &mut impl FnMut(&str) -> Option<Image>) {
        let definitions = Rc::make_mut(&mut self.definitions);
        let mut keys: Vec<String> = definitions.pictures.keys().cloned().collect();
        keys.sort();
        for key in keys {
            if let Some(bullet) = definitions.pictures.get_mut(&key)
                && let Some(embed) = bullet.embed.as_deref()
            {
                bullet.image = find(embed);
            }
        }
    }

    /// The numbering of a package without a numbering part. Word numbers every list there
    /// with its built-in list, as the reader's settings `settings` give it.
    #[must_use]
    pub(crate) fn without_part(settings: ReaderSettings) -> Self {
        let built_in = settings.built_in_list();
        let mut definitions = ListDefinitions::for_undefined(built_in);
        definitions
            .abstracts
            .insert(BUILT_IN.to_owned(), built_in_levels(built_in));
        Self {
            definitions: Rc::new(definitions),
            counters: ListCounters::default(),
        }
    }

    /// The abstract list of a list instance, and the instance if the part defines it, which
    /// notes the list ID when the part gives it no instance of its own.
    fn list(&self, num_id: NonZeroU32) -> Option<(&str, Option<&Instance>)> {
        let list = self.definitions.list(num_id);
        if !matches!(list, Some((_, Some(_)))) {
            self.definitions.missed.borrow_mut().lists.insert(num_id);
        }
        list
    }

    /// The levels of the abstract list `abstract_id`, which notes the ID when the part does
    /// not define it.
    fn abstract_levels(&self, abstract_id: &str) -> Option<&HashMap<usize, Level>> {
        let levels = self.definitions.abstracts.get(abstract_id);
        if levels.is_none() {
            MissedLists::note(
                &mut self.definitions.missed.borrow_mut().abstracts,
                abstract_id,
            );
        }
        levels
    }

    /// The picture bullet `id`, which notes the ID when the part does not define it.
    fn picture_bullet(&self, id: &str) -> Option<&PictureBullet> {
        let bullet = self.definitions.pictures.get(id);
        if bullet.is_none() {
            MissedLists::note(&mut self.definitions.missed.borrow_mut().pictures, id);
        }
        bullet
    }

    /// Whether these definitions only add lists to `earlier`, so that every lookup that asked
    /// `earlier` gets the same answer from them: the built-in list numbers the same lists,
    /// every abstract list, list instance and picture bullet of `earlier` stays as it is under
    /// its ID, each list ID that `earlier` gave no instance of its own takes the same list, and
    /// no added abstract list or picture bullet has an ID that a lookup asked `earlier` for and
    /// did not find. The part may come where `earlier` had none, while no text asked for a list.
    pub(crate) fn only_add_to(&self, earlier: &Self) -> bool {
        let (now, before) = (&*self.definitions, &*earlier.definitions);
        let missed = before.missed.borrow();
        let asked =
            !missed.lists.is_empty() || !missed.abstracts.is_empty() || !missed.pictures.is_empty();
        now.built_in_for_undefined == before.built_in_for_undefined
            && (now.part == before.part || before.instances.is_empty() && !asked)
            && kept(&now.abstracts, &before.abstracts)
            && kept(&now.instances, &before.instances)
            && kept(&now.pictures, &before.pictures)
            && missed
                .lists
                .iter()
                .all(|id| now.list(*id) == before.list(*id))
            && missed
                .abstracts
                .iter()
                .all(|id| !now.abstracts.contains_key(&**id))
            && missed
                .pictures
                .iter()
                .all(|id| !now.pictures.contains_key(&**id))
    }

    /// Takes the lookups that `earlier` did not answer from its part as lookups of these
    /// definitions, which [`Self::only_add_to`] says answer them alike.
    pub(crate) fn take_missed(&self, earlier: &Self) {
        self.definitions
            .missed
            .borrow_mut()
            .take(&earlier.definitions.missed.borrow());
    }

    /// Puts the list counters `counters` in place of its own, as they were at a place of the
    /// layout that it goes on from.
    pub(crate) fn restore_counters(&mut self, counters: &ListCounters) {
        self.counters.clone_from(counters);
    }

    /// Returns the level that a paragraph with this list and level uses.
    #[must_use]
    pub fn level(&self, num_id: NonZeroU32, ilvl: usize) -> Option<&Level> {
        self.own_level(num_id, self.used_level(num_id, ilvl)?)
    }

    /// The level that a paragraph at `ilvl` counts at: its own, or else the nearest shallower
    /// one that the list defines.
    fn used_level(&self, num_id: NonZeroU32, ilvl: usize) -> Option<usize> {
        (0..=ilvl)
            .rev()
            .find(|index| self.own_level(num_id, *index).is_some())
    }

    fn own_level(&self, num_id: NonZeroU32, ilvl: usize) -> Option<&Level> {
        let (abstract_id, instance) = self.list(num_id)?;
        instance
            .and_then(|i| i.levels.get(&ilvl))
            .or_else(|| self.abstract_levels(abstract_id)?.get(&ilvl))
    }

    /// The first number that a list gives a level: the list instance's `w:startOverride`, or
    /// else the level's own start.
    fn start(&self, num_id: NonZeroU32, ilvl: usize) -> Option<i64> {
        let (_, instance) = self.list(num_id)?;
        instance
            .and_then(|i| i.starts.get(&ilvl))
            .copied()
            .or_else(|| self.own_start(num_id, ilvl))
    }

    /// A level's own first number: the abstract list level's `w:start`, ignoring any `w:start`
    /// inside a `w:lvlOverride`'s `w:lvl`, and falling back to the resolved level only when
    /// the abstract list does not define that level.
    fn own_start(&self, num_id: NonZeroU32, ilvl: usize) -> Option<i64> {
        let (abstract_id, _) = self.list(num_id)?;
        let used = self.used_level(num_id, ilvl)?;
        self.abstract_levels(abstract_id)
            .and_then(|levels| levels.get(&used))
            .or_else(|| self.own_level(num_id, used))
            .map(|l| l.start)
    }

    /// The counters of a list: those of its definition, which its instances share, after a
    /// paragraph at `ilvl` started what it starts again. An instance that overrides a start
    /// starts once, at its first paragraph at a level that it overrides, and that level takes
    /// the override; the first paragraph of a list ID of the shared built-in list starts every
    /// level again.
    fn counters_of(
        &mut self,
        text: Text,
        num_id: NonZeroU32,
        ilvl: usize,
    ) -> Option<&mut [LevelCount; LEVELS]> {
        let index = text as usize;
        let (key, restart) = self.counter_key(num_id, ilvl)?;
        let started = self.counters.started.get_mut(index)?;
        let restart = if restart == Restart::Nothing || !started.insert(num_id) {
            Restart::Nothing
        } else {
            restart
        };
        let counters = self
            .counters
            .levels
            .get_mut(index)?
            .entry(key)
            .or_insert([LevelCount::default(); LEVELS]);
        match restart {
            Restart::Nothing => {}
            Restart::Level(start) => {
                if let Some(slot) = counters.get_mut(ilvl) {
                    *slot = LevelCount::reset_to(Some(start));
                }
            }
            Restart::Every => *counters = [LevelCount::default(); LEVELS],
        }
        Some(counters)
    }

    /// The key of a list's counters, and what a paragraph of it at `ilvl` starts again when
    /// its list ID has not started yet.
    fn counter_key(&self, num_id: NonZeroU32, ilvl: usize) -> Option<(String, Restart)> {
        let (abstract_id, instance) = self.list(num_id)?;
        let shared = self.definitions.built_in_for_undefined;
        let key = match instance {
            Some(_) => abstract_id.to_owned(),
            None if shared => BUILT_IN.to_owned(),
            None => format!("{BUILT_IN}{num_id}"),
        };
        // The first paragraph of a list ID of the shared built-in list starts every level
        // again.
        // quirk: BuiltInList::ForUndefined (src/quirks.rs)
        let restart = match instance {
            Some(instance) => instance
                .starts
                .get(&ilvl)
                .map_or(Restart::Nothing, |start| Restart::Level(*start)),
            None if shared => Restart::Every,
            None => Restart::Nothing,
        };
        Some((key, restart))
    }

    /// The list counters, which the layout changes as it numbers paragraphs.
    #[must_use]
    pub const fn counters(&self) -> &ListCounters {
        &self.counters
    }

    /// The same list definitions with the list counters `counters`.
    #[must_use]
    pub fn with_counters(&self, counters: ListCounters) -> Self {
        Self {
            definitions: Rc::clone(&self.definitions),
            counters,
        }
    }

    /// Counts one more paragraph of this list and level, and returns its label.
    ///
    /// With tracked changes, Word counts the original text and the new text apart, so the
    /// paragraph has a list and level in each text that has it (`new` and `original`). It
    /// shows its number in the original text and then its number in the new text, such as
    /// "3.2.", when they differ, and else the one number.
    pub fn next_label(
        &mut self,
        new: Option<(NonZeroU32, usize)>,
        original: Option<(NonZeroU32, usize)>,
    ) -> Option<Label> {
        let new = new.and_then(|(num_id, ilvl)| self.count(Text::New, num_id, ilvl));
        let original = original.and_then(|(num_id, ilvl)| self.count(Text::Original, num_id, ilvl));
        match (original, new) {
            (Some(original), Some(mut new)) if original.text != new.text => {
                new.text = original.text + &new.text;
                Some(new)
            }
            (original, new) => new.or(original),
        }
    }

    /// Counts one more paragraph of this list and level in one text, and returns its label.
    fn count(&mut self, text: Text, num_id: NonZeroU32, ilvl: usize) -> Option<Label> {
        let ilvl = self.used_level(num_id, ilvl)?;
        let level = self.level(num_id, ilvl)?.clone();
        // The first number that this list gives each level, and each level's own.
        let starts: [Option<i64>; LEVELS] = std::array::from_fn(|index| self.start(num_id, index));
        let own: [Option<i64>; LEVELS] = std::array::from_fn(|index| self.own_start(num_id, index));
        let counters = self.counters_of(text, num_id, ilvl)?;
        // A shallower level without a count takes the first number that this list gives it,
        // so that its next paragraph takes the number after it.
        for (slot, start) in counters.iter_mut().zip(starts).take(ilvl) {
            slot.count.get_or_insert(start.unwrap_or(0));
        }
        let start = starts.get(ilvl).copied().flatten();
        let slot = counters.get_mut(ilvl)?;
        // The level counts on from its count, or else starts at the start of its last reset
        // or the one that this list gives it.
        let value = slot.count.map_or_else(
            || slot.reset.or(start).unwrap_or(level.start),
            |count| count.saturating_add(1),
        );
        slot.count = Some(value);
        slot.numbered = true;
        // The deeper levels start again, at the first numbers that this list gives them.
        for (slot, start) in counters.iter_mut().zip(starts).skip(ilvl + 1) {
            *slot = LevelCount::reset_to(start);
        }
        // The labels show a level's count once a paragraph at it has numbered it, and before
        // that the start of its last reset, or its own start where no paragraph reset it.
        let mut snapshot = [None; LEVELS];
        for (index, ((shown, slot), own)) in snapshot
            .iter_mut()
            .zip(counters.iter())
            .zip(own)
            .enumerate()
        {
            *shown = if slot.numbered {
                slot.count
            } else if index < ilvl {
                slot.reset.or(own)
            } else {
                None
            };
        }
        let text = self.label_text(num_id, &level, &snapshot);
        let reference = NumberContext {
            list: num_id,
            values: snapshot
                .iter()
                .take(ilvl + 1)
                .map(|value| value.unwrap_or(0))
                .collect(),
            patterns: (0..=ilvl)
                .map(|index| {
                    let Some(level) = self.level(num_id, index) else {
                        return (index, String::new());
                    };
                    let first = (0..=index)
                        .find(|ancestor| level.text.contains(&format!("%{}", ancestor + 1)))
                        .unwrap_or(index);
                    (first, self.label_text(num_id, level, &snapshot))
                })
                .collect(),
        };
        let bullet = level
            .picture
            .as_ref()
            .and_then(|id| self.picture_bullet(id));
        let picture = bullet.is_some();
        let bullet_image = bullet.and_then(|bullet| bullet.image.clone());
        let bullet_size = bullet.and_then(|bullet| bullet.size);
        Some(Label {
            text,
            value,
            reference,
            run: level.run,
            suffix: level.suffix,
            align: level.align,
            picture,
            bullet_image,
            bullet_size,
        })
    }

    /// The text of a level's label: its level text with each placeholder replaced by the
    /// number of its level. A level without a number format (`none`) gives no number, but the
    /// rest of the level text stays.
    fn label_text(
        &self,
        num_id: NonZeroU32,
        level: &Level,
        counters: &[Option<i64>; LEVELS],
    ) -> String {
        let mut text = level.text.clone();
        for (index, value) in counters.iter().enumerate() {
            let placeholder = format!("%{}", index + 1);
            if !text.contains(&placeholder) {
                continue;
            }
            let format = self
                .level(num_id, index)
                .map_or(Format::Decimal, |l| l.format);
            // A legal label writes every number in digits, and keeps leading zeros.
            let format = if level.legal && !matches!(format, Format::DecimalZero | Format::Nothing)
            {
                Format::Decimal
            } else {
                format
            };
            if format == Format::Nothing {
                text = text.replace(&placeholder, "");
                continue;
            }
            // A level that has not been counted yet shows its first number.
            let value = value.or_else(|| self.start(num_id, index)).unwrap_or(0);
            let number = format_number(value, format);
            text = text.replace(&placeholder, &number);
        }
        text
    }
}

/// `ST_LevelSuffix`; a missing suffix is a tab.
const SUFFIX: &Values<Suffix> = &Values::new(&[
    own("tab", Suffix::Tab),
    own("space", Suffix::Space),
    own("nothing", Suffix::Nothing),
]);

/// `ST_Jc` in a level's alignment (`w:lvlJc`): `start` is the left and `end` the right, and
/// the justified alignments are drawn at the left.
const LEVEL_JC: &Values<LabelAlign> = &Values::new(&[
    own("left", LabelAlign::Left),
    own("start", LabelAlign::Left),
    own("center", LabelAlign::Center),
    own("right", LabelAlign::Right),
    own("end", LabelAlign::Right),
    another("both", LabelAlign::Left),
    another("distribute", LabelAlign::Left),
    another("mediumKashida", LabelAlign::Left),
    another("highKashida", LabelAlign::Left),
    another("lowKashida", LabelAlign::Left),
    another("thaiDistribute", LabelAlign::Left),
    another("numTab", LabelAlign::Left),
]);

fn read_level(reader: &mut PartReader, node: NodeId) -> Option<(usize, Level)> {
    let doc = reader.doc;
    let ilvl = reader.number(node, "ilvl", numbers::indices(LEVELS))?;
    let level = Level {
        start: doc
            .child(node, W, "start")
            .and_then(|n| reader.number(n, "val", numbers::ANY))
            .unwrap_or(0),
        format: doc
            .child(node, W, "numFmt")
            .and_then(|n| read_format(reader, n, "val"))
            .unwrap_or(Format::Decimal),
        text: child_val(doc, node, "lvlText").unwrap_or("").to_owned(),
        legal: doc
            .child(node, W, "isLgl")
            .is_some_and(|n| on_off::element(doc, n, W)),
        suffix: legacy(reader, node).unwrap_or_else(|| {
            doc.child(node, W, "suff")
                .and_then(|n| reader.enumeration(n, "val", SUFFIX))
                .unwrap_or(Suffix::Tab)
        }),
        align: doc
            .child(node, W, "lvlJc")
            .and_then(|n| reader.enumeration(n, "val", LEVEL_JC))
            .unwrap_or_default(),
        para: doc
            .child(node, W, "pPr")
            .map_or_default(|p| ParaProps::read(reader, p)),
        run: doc
            .child(node, W, "rPr")
            .map_or_default(|r| RunProps::read(reader, r)),
        picture: child_val(doc, node, "lvlPicBulletId").map(str::to_owned),
    };
    Some((ilvl, level))
}

fn read_override(reader: &mut PartReader, node: NodeId, instance: &mut Instance) {
    let doc = reader.doc;
    let Some(ilvl) = reader.number::<usize>(node, "ilvl", numbers::NOT_NEGATIVE) else {
        return;
    };
    let start = doc
        .child(node, W, "startOverride")
        .and_then(|n| reader.number(n, "val", numbers::ANY));
    if let Some(start) = start {
        instance.starts.insert(ilvl, start);
    }
    if let Some((_, level)) = doc
        .child(node, W, "lvl")
        .and_then(|n| read_level(reader, n))
    {
        instance.levels.insert(ilvl, level);
    }
}

/// The gap of a level with `w:legacy w:legacy="1"`, which replaces the level's suffix.
fn legacy(reader: &mut PartReader, node: NodeId) -> Option<Suffix> {
    let doc = reader.doc;
    let legacy = doc.child(node, W, "legacy")?;
    if doc
        .attribute(legacy, Some(W), "legacy")
        .and_then(on_off::read)
        != Some(true)
    {
        return None;
    }
    let mut twips = |name| reader.twips(legacy, name).unwrap_or(Length::ZERO);
    Some(Suffix::Legacy {
        space: twips("legacySpace"),
        indent: twips("legacyIndent"),
    })
}

/// Formats a number for a label.
pub(crate) fn format_number(value: i64, format: Format) -> String {
    match format {
        Format::Decimal | Format::Bullet | Format::Nothing => value.to_string(),
        Format::DecimalZero => format!("{value:02}"),
        Format::LowerLetter => letters(value),
        Format::UpperLetter => letters(value).to_uppercase(),
        Format::LowerRoman => roman(value),
        Format::UpperRoman => roman(value).to_uppercase(),
        Format::CardinalText => cardinal_text(value),
        Format::OrdinalText => ordinal_text(value),
        Format::Signs(form) => form.write(value).unwrap_or_else(|| value.to_string()),
    }
}

/// The English ordinal in words with a capital first letter, such as "Twenty-first".
fn ordinal_text(value: i64) -> String {
    if !(1..CARDINAL_TEXT_LIMIT).contains(&value) {
        return value.to_string();
    }
    let words = forms::ordinal_words(&english(value));
    let mut chars = words.chars();
    chars
        .next()
        .map_or_default(|first| first.to_uppercase().chain(chars).collect())
}

/// The number in English words with a capital first letter, such as "Eight" or
/// "Twenty-one".
fn cardinal_text(value: i64) -> String {
    if !(1..CARDINAL_TEXT_LIMIT).contains(&value) {
        return value.to_string();
    }
    let words = english(value);
    let mut chars = words.chars();
    chars
        .next()
        .map_or_default(|first| first.to_uppercase().chain(chars).collect())
}

/// A number below a million in lower-case English words.
fn english(value: i64) -> String {
    const ONES: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    let word = |words: &[&'static str], n: i64| {
        usize::try_from(n)
            .ok()
            .and_then(|n| words.get(n).copied())
            .unwrap_or_default()
    };
    let joined = |head: String, rest: i64| {
        if rest == 0 {
            head
        } else {
            format!("{head} {}", english(rest))
        }
    };
    let (decade, hundred, thousand) = DECIMAL_PLACES;
    // The numbers below twenty have words of their own.
    let own_words = i64::try_from(ONES.len()).unwrap_or(0);
    match value {
        v if (0..own_words).contains(&v) => word(&ONES, value).to_owned(),
        v if (own_words..hundred).contains(&v) => {
            let tens = word(&TENS, value / decade);
            if value % decade == 0 {
                tens.to_owned()
            } else {
                format!("{tens}-{}", word(&ONES, value % decade))
            }
        }
        v if (hundred..thousand).contains(&v) => joined(
            format!("{} hundred", word(&ONES, value / hundred)),
            value % hundred,
        ),
        _ => joined(
            format!("{} thousand", english(value / thousand)),
            value % thousand,
        ),
    }
}

/// a to z, then aa to zz, as Word repeats the letter, and digits from [`LETTER_LIMIT`] on.
fn letters(value: i64) -> String {
    if !(1..LETTER_LIMIT).contains(&value) {
        return value.to_string();
    }
    let index = u8::try_from((value - 1) % ALPHABET_LETTERS).unwrap_or(0);
    let count = usize::try_from((value - 1) / ALPHABET_LETTERS + 1).unwrap_or(1);
    char::from(b'a' + index).to_string().repeat(count)
}

fn roman(value: i64) -> String {
    if !(1..ROMAN_LIMIT).contains(&value) {
        return value.to_string();
    }
    let mut rest = value;
    let mut out = String::new();
    for (amount, numeral) in ROMAN_NUMERALS {
        while rest >= amount {
            out.push_str(numeral);
            rest -= amount;
        }
    }
    out
}

/// Extracts `(embed, size)` from a `w:numPicBullet`, preferring `mc:Choice` over `mc:Fallback`
/// in any `mc:AlternateContent` wrapper.
fn bullet_image_spec(doc: &Document, node: NodeId) -> (Option<String>, Option<(Length, Length)>) {
    if doc.is(node, MC, "AlternateContent") {
        for choice in doc
            .child_elements(node)
            .filter(|child| doc.is(*child, MC, "Choice"))
        {
            let spec = bullet_image_spec(doc, choice);
            if spec.0.is_some() {
                return spec;
            }
        }
        return doc
            .child(node, MC, "Fallback")
            .map_or((None, None), |fallback| bullet_image_spec(doc, fallback));
    }
    let embed = bullet_image_rel(doc, node);
    let size = bullet_declared_size(doc, node);
    (embed, size)
}

/// Extracts the declared `(width, height)` from a `wp:extent` or `v:shape`/`v:rect`/`v:oval`
/// CSS `style` inside `node`.
fn bullet_declared_size(doc: &Document, node: NodeId) -> Option<(Length, Length)> {
    if doc.is(node, WP, "extent") {
        let cx = doc
            .attribute(node, None, "cx")
            .and_then(f_office_drawingml::emu_length)?;
        let cy = doc
            .attribute(node, None, "cy")
            .and_then(f_office_drawingml::emu_length)?;
        return (cx > Length::ZERO && cy > Length::ZERO).then_some((cx, cy));
    }
    if (doc.is(node, V, "shape") || doc.is(node, V, "rect") || doc.is(node, V, "oval"))
        && let Some(style_text) = doc.attribute(node, None, "style")
    {
        let style = f_office_vml::css::Style::new(style_text);
        if let (Some(w), Some(h)) = (
            style.get("width").and_then(f_office_vml::css::length),
            style.get("height").and_then(f_office_vml::css::length),
        ) && w > Length::ZERO
            && h > Length::ZERO
        {
            return Some((w, h));
        }
    }
    doc.child_elements(node)
        .find_map(|child| bullet_declared_size(doc, child))
}

/// Extracts the image relationship ID (`r:embed` of `a:blip`, or `r:id`/`o:relid` of
/// `v:imagedata`) inside `node`.
fn bullet_image_rel(doc: &Document, node: NodeId) -> Option<String> {
    if doc.is(node, A, "blip") {
        return doc.attribute(node, Some(R), "embed").map(str::to_owned);
    }
    if doc.is(node, V, "imagedata") {
        return doc
            .attribute(node, Some(R), "id")
            .or_else(|| doc.attribute(node, Some(O), "relid"))
            .map(str::to_owned);
    }
    doc.child_elements(node)
        .find_map(|child| bullet_image_rel(doc, child))
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::{Format, Label, Numbering, Suffix, format_number, letters, roman};
    use crate::reader::PartReader;
    use crate::reader::settings::ReaderSettings;
    use f_office_units::Length;
    use f_office_xml::{Document, Limits};

    /// The list ID `num_id`, which is not 0.
    fn id(num_id: u32) -> NonZeroU32 {
        NonZeroU32::new(num_id).unwrap()
    }

    /// Counts a paragraph of a list and level in both texts, as without tracked changes.
    fn label(n: &mut Numbering, num_id: u32, ilvl: usize) -> Option<Label> {
        let num_id = id(num_id);
        n.next_label(Some((num_id, ilvl)), Some((num_id, ilvl)))
    }

    #[test]
    fn numbers_lists_with_decimals_without_a_numbering_part() {
        let mut numbering = Numbering::without_part(ReaderSettings::with_built_in_list(
            crate::quirks::BuiltInList::WithoutPart,
        ));
        let text = |n: &mut Numbering, list: u32| label(n, list, 0).map(|l| l.text);
        assert_eq!(text(&mut numbering, 2), Some("1.".to_owned()));
        assert_eq!(text(&mut numbering, 2), Some("2.".to_owned()));
        // Each list counts on its own.
        assert_eq!(text(&mut numbering, 5), Some("1.".to_owned()));
        let level = numbering.level(id(2), 1).unwrap();
        assert_eq!((level.suffix, level.text.as_str()), (Suffix::Tab, "%2."));
        assert_eq!(level.para.indent_left, None);
        assert!(Numbering::default().level(id(2), 0).is_none());
    }

    #[test]
    fn numbers_undefined_lists_as_instances_of_the_built_in_list_that_share_its_counters() {
        use crate::quirks::BuiltInList;
        let parse = |xml: &str| Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let empty = parse(
            r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#,
        );
        // A list instance whose abstract list the part lacks.
        let other = parse(
            r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:num w:numId="1"><w:abstractNumId w:val="7"/></w:num></w:numbering>"#,
        );
        let read = |doc: &Document| {
            Numbering::read(
                &mut PartReader::new(doc),
                doc.root().unwrap(),
                ReaderSettings::with_built_in_list(BuiltInList::ForUndefined),
            )
        };
        let numberings = [
            Numbering::without_part(ReaderSettings::with_built_in_list(
                BuiltInList::ForUndefined,
            )),
            read(&empty),
            read(&other),
        ];
        for mut numbering in numberings {
            let texts: Vec<String> = [(1, 0), (1, 0), (2, 0), (1, 0), (2, 0), (3, 0), (1, 1)]
                .into_iter()
                .chain([(2, 0), (1, 0)])
                .map(|(list, ilvl)| label(&mut numbering, list, ilvl).unwrap().text)
                .collect();
            assert_eq!(
                texts,
                ["1.", "2.", "1.", "2.", "3.", "1.", "1.", "2.", "3."]
            );
            let step = crate::params::BUILT_IN_LIST_INDENT;
            let level = numbering.level(id(1), 1).unwrap();
            assert_eq!(level.para.indent_left, Some(step * 2));
            assert_eq!(level.para.indent_first, Length::ZERO.checked_sub(step));
        }
        // With `WithoutPart`, a list that the part does not define numbers no paragraph.
        let mut kept = read_part(&empty);
        assert!(label(&mut kept, 1, 0).is_none());
    }

    const NUMBERING: &str = r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:abstractNum w:abstractNumId="0">
        <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1.%2)"/><w:suff w:val="space"/></w:lvl>
        <w:lvl w:ilvl="2"><w:numFmt w:val="bullet"/><w:lvlText w:val="-"/><w:suff w:val="nothing"/><w:rPr><w:b/></w:rPr></w:lvl>
      </w:abstractNum>
      <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
      <w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride></w:num>
      <w:num w:numId="3"><w:abstractNumId w:val="9"/></w:num>
    </w:numbering>"#;

    /// The numbering of a part, with the built-in list only for a package without one.
    fn read_part(doc: &Document) -> Numbering {
        let settings = ReaderSettings::with_built_in_list(crate::quirks::BuiltInList::WithoutPart);
        Numbering::read(&mut PartReader::new(doc), doc.root().unwrap(), settings)
    }

    fn numbering() -> Numbering {
        let doc = Document::parse(NUMBERING.as_bytes(), &Limits::default()).unwrap();
        read_part(&doc)
    }

    #[test]
    fn marks_the_labels_of_picture_bullets() {
        // Level 0 names a picture bullet that the part has, and level 1 one that it does not.
        let xml = r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:numPicBullet w:numPicBulletId="0"><w:pict/></w:numPicBullet>
          <w:abstractNum w:abstractNumId="0">
            <w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="o"/><w:lvlPicBulletId w:val="0"/></w:lvl>
            <w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/><w:lvlText w:val="o"/><w:lvlPicBulletId w:val="5"/></w:lvl>
          </w:abstractNum>
          <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
        </w:numbering>"#;
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut numbering = read_part(&doc);
        let mut picture = |level: usize| label(&mut numbering, 1, level).map(|l| l.picture);
        assert_eq!(picture(0), Some(true));
        assert_eq!(picture(1), Some(false));
    }

    #[test]
    fn resolves_picture_bullet_relationships_for_vml_drawing_and_alternate_content() {
        use super::{A, Image, MC, R, V, W};
        let xml = format!(
            r#"<w:numbering xmlns:w="{W}" xmlns:v="{V}" xmlns:r="{R}" xmlns:a="{A}" xmlns:mc="{MC}">
              <w:numPicBullet w:numPicBulletId="0"><w:pict><v:shape><v:imagedata r:id="rId1"/></v:shape></w:pict></w:numPicBullet>
              <w:numPicBullet w:numPicBulletId="1"><w:drawing><a:blip r:embed="rId2"/></w:drawing></w:numPicBullet>
              <w:numPicBullet w:numPicBulletId="2"><mc:AlternateContent><mc:Choice Requires="w14"><w:drawing><a:blip r:embed="rId3"/></w:drawing></mc:Choice><mc:Fallback><w:pict><v:shape><v:imagedata r:id="rId4"/></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:numPicBullet>
              <w:abstractNum w:abstractNumId="0">
                <w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="o"/><w:lvlPicBulletId w:val="0"/></w:lvl>
                <w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/><w:lvlText w:val="o"/><w:lvlPicBulletId w:val="1"/></w:lvl>
                <w:lvl w:ilvl="2"><w:numFmt w:val="bullet"/><w:lvlText w:val="o"/><w:lvlPicBulletId w:val="2"/></w:lvl>
              </w:abstractNum>
              <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
            </w:numbering>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut numbering = read_part(&doc);
        assert!(numbering.has_picture_embeds());
        let mut seen = Vec::new();
        numbering.attach_images(&mut |rid| {
            seen.push(rid.to_owned());
            Some(Image::new(rid.as_bytes().to_vec()))
        });
        assert_eq!(seen, ["rId1", "rId2", "rId3"]);
        for (ilvl, expected) in [(0, b"rId1" as &[u8]), (1, b"rId2"), (2, b"rId3")] {
            let lbl = label(&mut numbering, 1, ilvl).unwrap();
            assert!(lbl.picture);
            assert_eq!(
                lbl.bullet_image
                    .as_ref()
                    .unwrap()
                    .load_bytes()
                    .unwrap()
                    .as_ref(),
                expected
            );
        }
    }

    #[test]
    fn keeps_the_level_text_of_a_level_without_a_number_format() {
        // A level with `w:numFmt="none"` shows its level text without numbers: level 0 shows
        // "(a)", and level 1 shows its text with the number of level 0 and none of its own.
        let xml = r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:abstractNum w:abstractNumId="0">
            <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="none"/><w:lvlText w:val="(a)"/></w:lvl>
            <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="none"/><w:lvlText w:val="Part %1-%2."/></w:lvl>
          </w:abstractNum>
          <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
        </w:numbering>"#;
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut numbering = read_part(&doc);
        let mut text = |level: usize| label(&mut numbering, 1, level).map(|l| l.text);
        assert_eq!(text(0), Some("(a)".to_owned()));
        assert_eq!(text(1), Some("Part -.".to_owned()));
    }

    #[test]
    fn writes_legal_labels_in_digits() {
        let xml = r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:abstractNum w:abstractNumId="0">
            <w:lvl w:ilvl="0"><w:start w:val="3"/><w:numFmt w:val="cardinalText"/><w:lvlText w:val="Article %1"/></w:lvl>
            <w:lvl w:ilvl="1"><w:start w:val="8"/><w:numFmt w:val="decimalZero"/><w:isLgl/><w:lvlText w:val="Section %1.%2"/></w:lvl>
            <w:lvl w:ilvl="2"><w:start w:val="2"/><w:numFmt w:val="lowerRoman"/><w:isLgl w:val="0"/><w:lvlText w:val="%1.%3"/></w:lvl>
          </w:abstractNum>
          <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
        </w:numbering>"#;
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut numbering = read_part(&doc);
        let mut text = |level: usize| label(&mut numbering, 1, level).map(|l| l.text);
        assert_eq!(text(0).as_deref(), Some("Article Three"));
        // The legal label writes the article in digits and keeps the leading zero.
        assert_eq!(text(1).as_deref(), Some("Section 3.08"));
        assert_eq!(text(2).as_deref(), Some("Three.ii"));
    }

    #[test]
    fn takes_the_levels_of_a_linked_numbering_style() {
        let xml = r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:abstractNum w:abstractNumId="1"><w:styleLink w:val="Outline"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1)"/></w:lvl></w:abstractNum>
          <w:abstractNum w:abstractNumId="2"><w:numStyleLink w:val="Outline"/></w:abstractNum>
          <w:abstractNum w:abstractNumId="3"><w:numStyleLink w:val="Missing"/></w:abstractNum>
          <w:num w:numId="5"><w:abstractNumId w:val="1"/></w:num>
          <w:num w:numId="6"><w:abstractNumId w:val="2"/></w:num>
          <w:num w:numId="7"><w:abstractNumId w:val="3"/></w:num>
        </w:numbering>"#;
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut n = read_part(&doc);
        let text = |n: &mut Numbering, list: u32| label(n, list, 0).map(|l| l.text);
        assert_eq!(text(&mut n, 6), Some("1)".to_owned()));
        // The two lists share the definition of the style, and count on together.
        assert_eq!(text(&mut n, 5), Some("2)".to_owned()));
        // A link to a style that no list defines gives no label.
        assert_eq!(text(&mut n, 7), None);
    }

    #[test]
    fn reads_the_gap_of_legacy_levels() {
        let suffix = |legacy: &str| {
            let xml = NUMBERING.replace(
                r#"<w:suff w:val="space"/>"#,
                &format!(r#"<w:suff w:val="space"/>{legacy}"#),
            );
            let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
            read_part(&doc).level(id(1), 1).unwrap().suffix
        };
        let legacy = r#"<w:legacy w:legacy="1" w:legacySpace="20" w:legacyIndent="274"/>"#;
        let gap = Suffix::Legacy {
            space: Length::from_twips(20).unwrap(),
            indent: Length::from_twips(274).unwrap(),
        };
        assert_eq!(suffix(legacy), gap);
        // A legacy element that is turned off leaves the level's own suffix.
        assert_eq!(suffix(r#"<w:legacy w:legacy="0"/>"#), Suffix::Space);
        assert_eq!(suffix(""), Suffix::Space);
    }

    #[test]
    fn counts_levels_and_resets_deeper_ones() {
        let mut n = numbering();
        let text = |n: &mut Numbering, ilvl| label(n, 1, ilvl).unwrap().text;
        assert_eq!(text(&mut n, 0), "1.");
        assert_eq!(text(&mut n, 1), "1.a)");
        assert_eq!(text(&mut n, 1), "1.b)");
        assert_eq!(text(&mut n, 0), "2.");
        assert_eq!(text(&mut n, 1), "2.a)");
        let bullet = label(&mut n, 1, 2).unwrap();
        assert_eq!(
            (bullet.text.as_str(), bullet.suffix),
            ("-", Suffix::Nothing)
        );
        assert_eq!(bullet.run.bold, Some(true));
    }

    #[test]
    fn shows_the_own_start_of_a_level_that_has_not_been_counted() {
        let text = |num_id| label(&mut numbering(), num_id, 1).unwrap().text;
        assert_eq!(text(1), "1.a)");
        // List 2 starts level 0 at 5, but a label shows a level that no paragraph has counted
        // at the level's own start.
        assert_eq!(text(2), "1.a)");
    }

    #[test]
    fn counts_on_from_the_start_that_a_deeper_paragraphs_list_gives_a_level() {
        // Lists 1 and 2 share one definition, and list 2 starts level 0 at 5. A paragraph of
        // list 2 at level 1 shows level 0 at its own start, 1, and gives it list 2's 5 as its
        // count, so that the next paragraph of list 1 at level 0 is the 6th.
        let mut n = numbering();
        let text = |n: &mut Numbering, list, ilvl| label(n, list, ilvl).unwrap().text;
        assert_eq!(text(&mut n, 2, 1), "1.a)");
        assert_eq!(text(&mut n, 2, 1), "1.b)");
        assert_eq!(text(&mut n, 1, 0), "6.");
        // List 2's first paragraph at level 0, which it overrides, starts level 0 again at 5.
        assert_eq!(text(&mut n, 2, 0), "5.");
    }

    /// A numbering part with one abstract list of three decimal levels, whose labels show the
    /// numbers of the levels above, and the list instances `nums` of it.
    fn decimal_levels(nums: &str) -> Numbering {
        let xml = format!(
            r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:abstractNum w:abstractNumId="0">
            <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
            <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2"/></w:lvl>
            <w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2.%3"/></w:lvl>
          </w:abstractNum>{nums}</w:numbering>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        read_part(&doc)
    }

    /// The labels of paragraphs at `paragraphs`, each a list and a level, in order.
    fn labels_of(n: &mut Numbering, paragraphs: &[(u32, usize)]) -> Vec<String> {
        paragraphs
            .iter()
            .map(|&(list, ilvl)| label(n, list, ilvl).unwrap().text)
            .collect()
    }

    #[test]
    fn starts_an_instance_once_at_its_first_paragraph_at_a_level_that_it_overrides() {
        // A nested list of its own at level 1 that starts every level at 1, as Pandoc writes
        // it: it starts level 1 again, and the outer list goes on at level 0.
        let every_level = r#"<w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride><w:lvlOverride w:ilvl="1"><w:startOverride w:val="1"/></w:lvlOverride><w:lvlOverride w:ilvl="2"><w:startOverride w:val="1"/></w:lvlOverride>"#;
        let mut n = decimal_levels(&format!(
            r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/>{every_level}</w:num><w:num w:numId="2"><w:abstractNumId w:val="0"/>{every_level}</w:num>"#
        ));
        let labels = labels_of(&mut n, &[(1, 0), (1, 0), (2, 1), (2, 1), (1, 0), (2, 0)]);
        // List 2 started at level 1, so its later paragraph at level 0 goes on too.
        assert_eq!(labels, ["1.", "2.", "2.1", "2.2", "3.", "4."]);
    }

    #[test]
    fn shows_the_start_of_the_last_reset_of_a_level_that_another_list_shows() {
        // List 2 starts level 1 at 5. Its paragraph at level 0 resets level 1 with that start:
        // a paragraph of list 1 at level 2 shows level 1 as 5, and gives it list 1's own start,
        // 1, as its count, so that the next paragraph at level 1 is the 2nd.
        let mut n = decimal_levels(
            r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="1"><w:startOverride w:val="5"/></w:lvlOverride></w:num>"#,
        );
        let labels = labels_of(&mut n, &[(2, 0), (1, 2), (1, 1)]);
        assert_eq!(labels, ["1.", "1.5.1", "1.2"]);
    }

    /// An instance that the part defines with the ID 0 is not kept, since that ID only removes
    /// a list (ECMA-376 17.9.18); the instances of the other IDs are.
    #[test]
    fn keeps_no_instance_of_the_id_0() {
        let xml = r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="0"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#;
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut n = read_part(&doc);
        assert_eq!(
            n.definitions.instances.keys().copied().collect::<Vec<_>>(),
            [id(1)]
        );
        assert_eq!(label(&mut n, 1, 0).unwrap().text, "1.");
    }

    #[test]
    fn reads_levels_and_overrides() {
        let mut n = numbering();
        let level = n.level(id(1), 0).unwrap();
        assert_eq!(level.para.indent_left, Length::from_twips(720));
        assert_eq!(n.level(id(1), 1).unwrap().suffix, Suffix::Space);
        assert_eq!(label(&mut n, 2, 0).unwrap().text, "5.");
        assert!(label(&mut n, 3, 0).is_none());
        assert!(label(&mut n, 7, 0).is_none());
        // List 1 defines no level 5, so a paragraph there takes level 2.
        assert_eq!(n.level(id(1), 5).unwrap().format, Format::Bullet);
    }

    #[test]
    fn restarts_a_shared_list_at_the_first_paragraph_of_an_overriding_instance() {
        // Lists 1 and 2 share one definition, and list 2 starts level 0 at 5.
        let mut n = numbering();
        let labels: Vec<String> = [1, 1, 2, 2, 1]
            .into_iter()
            .map(|list| label(&mut n, list, 0).unwrap().text)
            .collect();
        assert_eq!(labels, ["1.", "2.", "5.", "6.", "7."]);
    }

    #[test]
    fn counts_the_original_and_the_new_text_of_tracked_changes() {
        let item = Some((id(1), 0));
        // The texts that hold each item: both, the original only (a deleted mark), the new
        // only (an inserted mark).
        let (both, deleted, inserted) = ((item, item), (None, item), (item, None));
        let mut n = numbering();
        let labels: Vec<String> = [both, deleted, both, inserted, both]
            .into_iter()
            .map(|(new, original)| n.next_label(new, original).unwrap().text)
            .collect();
        // After the deleted item, the third shows its old and its new number. After the
        // inserted item, the numbers agree again and show once.
        assert_eq!(labels, ["1.", "2.", "3.2.", "3.", "4."]);
        // An inserted item and then a deleted one each show their own text's first number.
        let mut n = numbering();
        let labels: Vec<String> = [inserted, deleted]
            .into_iter()
            .map(|(new, original)| n.next_label(new, original).unwrap().text)
            .collect();
        assert_eq!(labels, ["1.", "1."]);
        // A paragraph that left its list shows its old number.
        let mut n = numbering();
        assert_eq!(n.next_label(None, item).unwrap().text, "1.");
        assert!(n.next_label(None, None).is_none());
    }

    #[test]
    fn counts_a_paragraph_at_an_undefined_level_at_the_nearest_shallower_one() {
        let doc = Document::parse(
            r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#.as_bytes(),
            &Limits::default(),
        )
        .unwrap();
        let mut n = read_part(&doc);
        let labels: Vec<String> = [0, 0, 1, 1, 0]
            .into_iter()
            .map(|ilvl| label(&mut n, 1, ilvl).unwrap().text)
            .collect();
        assert_eq!(labels, ["1.", "2.", "3.", "4.", "5."]);
    }

    #[test]
    fn formats_numbers() {
        let cases = [
            (3, Format::Decimal, "3"),
            (3, Format::DecimalZero, "03"),
            (28, Format::LowerLetter, "bb"),
            (2, Format::UpperLetter, "B"),
            (14, Format::LowerRoman, "xiv"),
            (1994, Format::UpperRoman, "MCMXCIV"),
            (8, Format::CardinalText, "Eight"),
            (12, Format::CardinalText, "Twelve"),
            (21, Format::CardinalText, "Twenty-one"),
            (40, Format::CardinalText, "Forty"),
            (305, Format::CardinalText, "Three hundred five"),
            (2_017, Format::CardinalText, "Two thousand seventeen"),
            (0, Format::CardinalText, "0"),
        ];
        for (value, format, text) in cases {
            assert_eq!(format_number(value, format), text);
        }
        assert_eq!((letters(0), roman(0)), ("0".to_owned(), "0".to_owned()));
        assert_eq!(letters(99_999), "c".repeat(3_847));
        assert_eq!(letters(100_000), "100000");
    }

    /// Asserts that each format of `cases` writes its values as the texts.
    fn assert_signs(cases: &[(&str, &[(i64, &str)])]) {
        for &(name, values) in cases {
            let (format, _, _) = super::FORMAT.find(name).unwrap();
            for &(value, text) in values {
                assert_eq!(format_number(value, *format), text, "{name} {value}");
            }
        }
    }

    #[test]
    fn writes_ordinals_and_the_numbers_of_other_scripts_in_their_signs() {
        assert_signs(&[
            (
                "ordinal",
                &[(1, "1st"), (12, "12th"), (21, "21st"), (113, "113th")],
            ),
            (
                "ordinalText",
                &[
                    (12, "Twelfth"),
                    (21, "Twenty-first"),
                    (101, "One hundred first"),
                    (1_000, "One thousandth"),
                ],
            ),
            (
                "chicago",
                &[
                    (1, "*"),
                    (6, "††"),
                    (120, "§".repeat(30).leak()),
                    (121, "*"),
                ],
            ),
            (
                "russianLower",
                &[(30, "аа"), (120, "ггггг"), (99_999, "ж".repeat(29).leak())],
            ),
            (
                "hebrew1",
                &[(15, "טו"), (116, "קטז"), (999, "רטו"), (2_000, "מ")],
            ),
            (
                "arabicAlpha",
                &[(29, "أأ"), (200, "ث".repeat(8).leak()), (11_000, "م")],
            ),
            ("thaiNumbers", &[(32_767, "๓๒๗๖๗"), (32_768, "๑")]),
            ("numberInDash", &[(7, "- 7 -")]),
        ]);
    }

    #[test]
    fn writes_east_asian_numbers_in_their_signs() {
        assert_signs(&[
            ("ideographDigital", &[(10, "一〇"), (2_024, "二〇二四")]),
            (
                "japaneseCounting",
                &[
                    (10, "十"),
                    (110, "百十"),
                    (1_100, "千百"),
                    (11_000, "一万一千"),
                    (32_767, "三万二千七百六十七"),
                ],
            ),
            (
                "japaneseLegal",
                &[
                    (10, "壱拾"),
                    (1_001, "壱阡壱"),
                    (32_768, "参萬弐阡七百六拾八"),
                ],
            ),
            (
                "japaneseDigitalTenThousand",
                &[(9_999, "九九九九"), (10_000, "")],
            ),
            ("decimalFullWidth", &[(101, "１０１")]),
            ("decimalEnclosedCircle", &[(20, "⑳"), (21, "21")]),
            ("decimalEnclosedCircleChinese", &[(10, "⑩"), (11, "11")]),
            ("ideographZodiac", &[(11, "戍"), (13, "13")]),
            (
                "ideographZodiacTraditional",
                &[(11, "甲戍"), (61, "甲子"), (32_767, "庚午")],
            ),
            ("aiueo", &[(45, "ｦ"), (47, "ｱ"), (2_024, "ﾝ")]),
            ("irohaFullWidth", &[(43, "ヱ"), (48, "ン"), (49, "イ")]),
            ("ganada", &[(14, "하"), (15, "가")]),
            (
                "chineseCounting",
                &[(10, "十"), (99, "九十九"), (101, "一○一")],
            ),
            (
                "chineseCountingThousand",
                &[
                    (110, "一百一十"),
                    (1_010, "一千〇一十"),
                    (10_001, "一万〇一"),
                ],
            ),
            (
                "taiwaneseCountingThousand",
                &[(10, "十"), (2_024, "二千零二十四"), (10_010, "一萬零一十")],
            ),
            (
                "ideographLegalTraditional",
                &[
                    (10, "壹拾"),
                    (1_010, "壹仟零壹拾"),
                    (99_999, "玖萬玖仟玖佰玖拾玖"),
                ],
            ),
            (
                "koreanCounting",
                &[(10_000, "만"), (11_000, "만일천"), (101, "백일")],
            ),
            (
                "koreanLegal",
                &[(1, "하나"), (99, "아흔아홉"), (130, "백삼십")],
            ),
        ]);
    }

    #[test]
    fn writes_the_largest_start_in_digits_and_keeps_it() {
        // A start that the letter format would write with 3.5 x 10^17 letters, and whose next
        // paragraph would pass the largest number of 64 bits.
        let xml = format!(
            r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="{}"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#,
            i64::MAX
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut n = read_part(&doc);
        let labels: Vec<String> = (0..2).map(|_| label(&mut n, 1, 0).unwrap().text).collect();
        let last = format!("{}.", i64::MAX);
        assert_eq!(labels, [last.clone(), last]);
    }

    #[test]
    fn interleaved_abstract_num_clears_slots_while_keeping_num_id_slot_map() {
        // Two w:num entries before a late w:abstractNum keep slots 0 and 1, which are then
        // filled by the two w:num entries that follow the late w:abstractNum.
        let xml = concat!(
            r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
            r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl></w:abstractNum>"#,
            r#"<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>"#,
            r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
            r#"<w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>"#,
            r#"<w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="upperLetter"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>"#,
            r#"<w:abstractNum w:abstractNumId="3"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="lowerRoman"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>"#,
            r#"<w:num w:numId="3"><w:abstractNumId w:val="2"/></w:num>"#,
            r#"<w:num w:numId="4"><w:abstractNumId w:val="3"/></w:num>"#,
            "</w:numbering>",
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut n = read_part(&doc);
        assert_eq!(label(&mut n, 1, 0).unwrap().text, "A.");
        assert_eq!(label(&mut n, 2, 0).unwrap().text, "i.");
        assert_eq!(label(&mut n, 3, 0).unwrap().text, "B.");
        assert_eq!(label(&mut n, 4, 0).unwrap().text, "ii.");

        // A trailing w:abstractNum with no w:num after it clears the slot table and disables
        // the built-in fallback.
        let tail_xml = concat!(
            r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
            r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl></w:abstractNum>"#,
            r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
            r#"<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="upperLetter"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>"#,
            "</w:numbering>",
        );
        let tail_doc = Document::parse(tail_xml.as_bytes(), &Limits::default()).unwrap();
        let mut tail_n = Numbering::read(
            &mut PartReader::new(&tail_doc),
            tail_doc.root().unwrap(),
            ReaderSettings::with_built_in_list(crate::quirks::BuiltInList::ForUndefined),
        );
        assert!(label(&mut tail_n, 1, 0).is_none());
    }

    #[test]
    fn lvl_override_uses_abstract_start_unless_start_override_is_set() {
        let xml = concat!(
            r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
            r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="5"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>"#,
            r#"<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="5"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>"#,
            r#"<w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:start w:val="5"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>"#,
            r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:lvlOverride></w:num>"#,
            r#"<w:num w:numId="2"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="0"><w:lvl w:ilvl="0"><w:start w:val="9"/><w:numFmt w:val="decimal"/><w:lvlText w:val="(%1)"/></w:lvl></w:lvlOverride></w:num>"#,
            r#"<w:num w:numId="3"><w:abstractNumId w:val="2"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="3"/><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:lvlOverride></w:num>"#,
            "</w:numbering>",
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut n = read_part(&doc);
        assert_eq!(label(&mut n, 1, 0).unwrap().text, "5.");
        assert_eq!(label(&mut n, 2, 0).unwrap().text, "(5)");
        assert_eq!(label(&mut n, 3, 0).unwrap().text, "3.");
    }

    #[test]
    fn each_enumeration_table_holds_each_name_of_its_type() {
        // The names of each simple type in ISO/IEC 29500-4:2016 (Transitional), wml.xsd.
        // ST_NumberFormat
        let formats: std::collections::HashSet<&str> =
            super::NUMBER_FORMATS.iter().copied().collect();
        assert_eq!((super::NUMBER_FORMATS.len(), formats.len()), (63, 63));
        crate::enumerations::assert_names(super::FORMAT, &super::NUMBER_FORMATS.join(" "));
        // ST_LevelSuffix
        crate::enumerations::assert_names(super::SUFFIX, "tab space nothing");
        // ST_Jc
        crate::enumerations::assert_names(
            super::LEVEL_JC,
            concat!(
                "start center end both mediumKashida distribute numTab highKashida lowKashida ",
                "thaiDistribute left right",
            ),
        );
    }
}
