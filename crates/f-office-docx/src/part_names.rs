//! The names of the parts of a package as edits use them (ECMA-376 Part 2, 6.2.2 and 9.3): the
//! key that names compare by, the source part of a relationships part, the first free numbered
//! name for a new part, and whether a name is that of an XML part.

/// The key of the part name `name`: the name without a leading `/`, with its ASCII letters in
/// lower case, as part names compare (ECMA-376 Part 2, 6.2.2.3).
pub(crate) fn key(name: &str) -> String {
    name.trim_start_matches('/').to_ascii_lowercase()
}

/// The source part of the relationships part `name`, empty for the package's own
/// (`_rels/.rels`): the part whose name is the folder before `_rels/` and the file name without
/// `.rels`. None for a name of no relationships part.
pub(crate) fn source_of_relationships(name: &str) -> Option<String> {
    let file = name.strip_suffix(".rels")?;
    let (folder, file) = file.rsplit_once("_rels/")?;
    if folder.is_empty() && file.is_empty() {
        return Some(String::new());
    }
    Some(format!("{folder}{file}"))
}

/// Whether the part `name` is an XML part by its extension, `xml` in any case.
pub(crate) fn is_xml_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("xml"))
}

/// The first name `{prefix}{number}{suffix}`, with the numbers from 1, that `taken` does not
/// take, among the first `count + 1` numbers: when `taken` takes the names of at most `count`
/// parts, one of them is free.
pub(crate) fn first_free(
    (prefix, suffix): (&str, &str),
    count: usize,
    taken: impl Fn(&str) -> bool,
) -> Option<String> {
    (1..=count.saturating_add(1))
        .map(|number| format!("{prefix}{number}{suffix}"))
        .find(|name| !taken(name))
}

#[cfg(test)]
mod tests {
    use super::{first_free, key, source_of_relationships};

    #[test]
    fn compares_names_without_the_leading_slash_and_the_case_of_letters() {
        assert_eq!(key("/Word/Document.XML"), "word/document.xml");
    }

    #[test]
    fn finds_the_source_part_of_each_relationships_part() {
        assert_eq!(source_of_relationships("_rels/.rels").as_deref(), Some(""));
        assert_eq!(
            source_of_relationships("word/_rels/document.xml.rels").as_deref(),
            Some("word/document.xml")
        );
        assert_eq!(
            source_of_relationships("word/_rels/header1.xml.rels").as_deref(),
            Some("word/header1.xml")
        );
        assert_eq!(source_of_relationships("word/document.xml"), None);
        assert_eq!(source_of_relationships("word/document.xml.rels"), None);
    }

    #[test]
    fn gives_the_first_number_that_no_part_takes() {
        let taken = ["word/media/image1.png", "word/media/image3.png"];
        let free = first_free(("word/media/image", ".png"), taken.len(), |name| {
            taken.contains(&name)
        });
        assert_eq!(free.as_deref(), Some("word/media/image2.png"));
        assert_eq!(
            first_free(("a", ".xml"), 0, |_| false).as_deref(),
            Some("a1.xml")
        );
    }
}
