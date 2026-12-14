//! The package check of a DOCX file (**Package check**): the faults that it finds in the file,
//! each a finding (**Finding**) with its part, the path of its element, its kind, its severity
//! and a message that says how to fix it. The check reads the file in layers, each with kinds of
//! its own:
//!
//! - the package layer: the content types and the relationships of the package;
//! - the schema layer: the XML of each part against the schemas of ECMA-376 Transitional, with
//!   markup compatibility applied, such as the order and the number of an element's children,
//!   the elements and attributes that a type does not declare and the values of simple types;
//! - the reference layer: the references between the parts and inside them, such as the
//!   relationship IDs, comments, lists, styles, drawing IDs and bookmark IDs that the parts
//!   name.
//!
//! The severity of a finding is what the target's Word does with a file that has the fault: an
//! error when it does not open the file, or when nobody knows yet, and a warning when it opens
//! it.

use std::fmt;

use f_office_opc::{Limits, Package};

pub use crate::reference_check::ReferenceFindingKind;
pub use f_office_opc::PackageFindingKind;
pub use f_office_schema::SchemaFindingKind;

use crate::configuration::{Error as ConfigurationError, Target};
use crate::ns;
use crate::profile::{OpenOutcome, OpenOutcomes};
use crate::reference_check::{ReferenceFinding, check_references};

/// How much a finding matters: what the target's Word does with a file that has the fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Severity {
    /// A fault with which Word does not open a file, or whose outcome nobody knows yet.
    Error,
    /// A fault with which Word opens a file, such as a reference to a style that the styles
    /// part does not define.
    Warning,
}

impl Severity {
    /// The severity's name, `error` or `warning`, which stays the same across versions.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// What a finding is about: a kind of the layer that found it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FindingKind {
    /// A fault of the content types or the relationships of the package.
    Package(PackageFindingKind),
    /// A fault of the XML of a part against the schemas.
    Schema(SchemaFindingKind),
    /// A fault of the references between the parts or inside them.
    Reference(ReferenceFindingKind),
}

impl FindingKind {
    /// The kind's name, which stays the same across versions, such as `target-missing`,
    /// `child-order` or `no-such-style`. A part that does not read as XML has the name
    /// `not-xml` in every layer.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Package(kind) => kind.name(),
            Self::Schema(kind) => kind.name(),
            Self::Reference(kind) => kind.name(),
        }
    }
}

/// The severity of a finding of `kind` about `subject` for the Word whose open outcomes are
/// `outcomes`: a warning when Word opens a file with the fault, and an error when it does not,
/// or when the outcomes give neither the subject nor the kind.
fn severity(outcomes: &OpenOutcomes, kind: FindingKind, subject: Option<&str>) -> Severity {
    match outcomes.of(kind.name(), subject) {
        Some(OpenOutcome::Opens) => Severity::Warning,
        Some(OpenOutcome::Refuses) | None => Severity::Error,
    }
}

/// One fault that the package check finds in a DOCX file (**Finding**).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Finding {
    /// The part where the fault lies, as the package writes its name, such as
    /// `word/document.xml` or `word/_rels/document.xml.rels`.
    pub part: String,
    /// The path of the element of the part where the fault lies, such as
    /// `w:document/w:body/w:p[3]/w:pPr/w:pStyle`: the steps from the part's root element, each a
    /// qualified name with `[N]`, from 1, when siblings share the name. None for a fault of the
    /// whole part.
    pub path: Option<String>,
    /// What the fault is about.
    pub kind: FindingKind,
    /// What the rule that the fault breaks is about, such as `w:pPr/w:jc` for a child or
    /// `w:jc/@w:val` for an attribute of the schema layer
    /// ([`f_office_schema::SchemaFinding::subject`]), the first folder of a part without a
    /// content type, the type of a relationship whose target is missing, or the element that
    /// names a missing comment; none for the other kinds. Two findings of one kind and subject
    /// break the same rule.
    pub subject: Option<String>,
    /// How much it matters.
    pub severity: Severity,
    /// What is wrong and how to fix it, in plain words.
    pub message: String,
}

impl Finding {
    /// The finding of `kind` about `subject`, with the severity that `outcomes` give them.
    fn new(
        outcomes: &OpenOutcomes,
        (part, path): (String, Option<String>),
        (kind, subject): (FindingKind, Option<String>),
        message: String,
    ) -> Self {
        Self {
            part,
            path,
            kind,
            severity: severity(outcomes, kind, subject.as_deref()),
            subject,
            message,
        }
    }

    /// The finding of the package layer's `finding`.
    fn of_package(outcomes: &OpenOutcomes, finding: f_office_opc::PackageFinding) -> Self {
        let kind = FindingKind::Package(finding.kind);
        let place = (finding.part, finding.path);
        Self::new(outcomes, place, (kind, finding.subject), finding.message)
    }

    /// The finding of the schema layer's `finding` in the part `part`.
    fn of_schema(
        outcomes: &OpenOutcomes,
        part: &str,
        finding: f_office_schema::SchemaFinding,
    ) -> Self {
        let kind = FindingKind::Schema(finding.kind);
        let place = (part.to_owned(), Some(finding.path));
        Self::new(
            outcomes,
            place,
            (kind, Some(finding.subject)),
            finding.message,
        )
    }

    /// The finding of the reference layer's `finding`.
    fn of_reference(outcomes: &OpenOutcomes, finding: ReferenceFinding) -> Self {
        let kind = FindingKind::Reference(finding.kind);
        let place = (finding.part, finding.path);
        Self::new(outcomes, place, (kind, finding.subject), finding.message)
    }
}

impl fmt::Display for Finding {
    /// The finding as one line: its severity and kind, its part and path, and its message.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (severity, kind) = (self.severity.name(), self.kind.name());
        write!(f, "{severity}[{kind}] {}", self.part)?;
        if let Some(path) = &self.path {
            write!(f, " {path}")?;
        }
        write!(f, ": {}", self.message)
    }
}

/// The package check of DOCX files for one target (**Package check**): it gives each finding
/// the severity of what the target's Word does with a file that has the fault.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct PackageCheck {
    /// What the target's Word does with a file that has a fault.
    outcomes: &'static OpenOutcomes,
}

impl PackageCheck {
    /// The package check of DOCX files for `target`.
    ///
    /// # Errors
    ///
    /// Returns an error when the target's profile does not read.
    pub fn of(target: Target) -> Result<Self, ConfigurationError> {
        Ok(Self {
            outcomes: crate::profile::open_outcomes(target)?,
        })
    }

    /// The findings of the DOCX file `docx`, read within `limits`: those of the package layer,
    /// then those of the schema layer, then those of the reference layer, each in the order of
    /// the parts and of their elements. A file without a finding has none of the faults that
    /// the layers look for.
    ///
    /// # Errors
    ///
    /// Returns an error when the bytes are not a ZIP package, or when a part that the check
    /// reads does not decompress or breaks a limit.
    pub fn check(&self, docx: &[u8], limits: &Limits) -> Result<Vec<Finding>, f_office_opc::Error> {
        let outcomes = self.outcomes;
        let package = Package::open(docx, limits)?;
        let mut findings: Vec<Finding> = package
            .check()?
            .into_iter()
            .map(|finding| Finding::of_package(outcomes, finding))
            .collect();
        check_main_content_type(outcomes, &package, &mut findings);
        findings.extend(schema_findings(outcomes, &package)?);
        let references = check_references(&package)?;
        findings.extend(
            references
                .into_iter()
                .map(|finding| Finding::of_reference(outcomes, finding)),
        );
        Ok(findings)
    }
}

/// Checks that the main WordprocessingML document part does not fall back to generic
/// `application/xml` in `[Content_Types].xml`, which Microsoft Word refuses as corrupted.
fn check_main_content_type(
    outcomes: &OpenOutcomes,
    package: &Package,
    findings: &mut Vec<Finding>,
) {
    let Ok(main) = package.main_document() else {
        return;
    };
    let Ok(Some(types)) = package.content_types() else {
        return;
    };
    if let Some(content_type) = types.of(&main)
        && content_type.eq_ignore_ascii_case("application/xml")
    {
        let part = package.part_name(&main).unwrap_or(&main).to_owned();
        findings.push(Finding::new(
            outcomes,
            (part.clone(), None),
            (
                FindingKind::Package(PackageFindingKind::TargetTypeMismatch),
                None,
            ),
            format!(
                "main document part {part} has generic content type {content_type}, which Word \
                 refuses as corrupted: add <Override PartName=\"/{part}\" \
                 ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/> \
                 to [Content_Types].xml"
            ),
        ));
    }
}

/// The findings of the schema layer in the XML parts of `package`, in the order of the part
/// names: each part whose name ends in `.xml` or `.rels`. A part that does not read as XML is
/// left to the other layers, which report it.
fn schema_findings(
    outcomes: &OpenOutcomes,
    package: &Package,
) -> Result<Vec<Finding>, f_office_opc::Error> {
    let mut names: Vec<&str> = (package.part_names())
        .filter(|name| {
            name.rsplit_once('.').is_some_and(|(_, extension)| {
                extension.eq_ignore_ascii_case("xml") || extension.eq_ignore_ascii_case("rels")
            })
        })
        .collect();
    names.sort_unstable();
    let mut findings = Vec::new();
    for name in names {
        let Some(bytes) = package.read_part(name)? else {
            continue;
        };
        let Ok(doc) = f_office_xml::Document::parse_with_aliases(
            &bytes,
            &package.limits().xml,
            ns::STRICT_ALIASES,
        ) else {
            continue;
        };
        let found = f_office_schema::check(&doc);
        findings.extend(
            found
                .into_iter()
                .map(|finding| Finding::of_schema(outcomes, name, finding)),
        );
    }
    Ok(findings)
}

#[cfg(test)]
mod tests;
