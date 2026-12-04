//! Interface languages.
//!
//! The interface text is written in Portuguese in the source code, and that
//! text is the key of every translation, in the style of gettext: a string
//! with no entry in the active catalog is shown as written, so a missing
//! translation never hides a control. English is the default language.
//!
//! Every language other than the source one has a catalog file under
//! `data/i18n/`, embedded in the executable and parsed only once, the first
//! time the language is used, into maps that borrow from the embedded text
//! (no copy per entry). A lookup is one hash probe; texts built at run time
//! (`format!`) are matched against the catalog's templates and the result is
//! remembered, so a label drawn every frame is matched only once.
//!
//! **Adding a language:** add a variant to [`Language`] and to
//! [`Language::ALL`], its row in [`Language::info`] and its catalog file
//! `data/i18n/<code>.tsv`. The tests check that the catalog parses, has no
//! duplicates and keeps every `{}` placeholder.
//!
//! **Catalog format** (UTF-8, one entry per line): the Portuguese source, a
//! tab, the translation. Lines starting with `#` are comments. `\n`, `\t` and
//! `\\` are escapes. `{}` marks where a value goes in a text built at run
//! time, such as `Parede criada ({}).` → `Wall created ({}).`; the values keep
//! their order.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::HashMap,
    fmt::Display,
    sync::OnceLock,
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A language the interface can be shown in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Language {
    #[default]
    English,
    /// The language the interface is written in.
    Portuguese,
}

/// What Trazo needs to know about a language.
pub struct LanguageInfo {
    /// BCP 47 tag, as saved in the preferences.
    pub code: &'static str,
    /// The name in the language itself, as listed in the language menu.
    pub native_name: &'static str,
    /// The name in English, for logs and tooltips.
    pub english_name: &'static str,
    /// The embedded catalog; `None` for the source language.
    catalog: Option<&'static str>,
}

const ENGLISH: LanguageInfo = LanguageInfo {
    code: "en",
    native_name: "English",
    english_name: "English",
    catalog: Some(include_str!("../../data/i18n/en.tsv")),
};

const PORTUGUESE: LanguageInfo = LanguageInfo {
    code: "pt-BR",
    native_name: "Português (Brasil)",
    english_name: "Portuguese (Brazil)",
    catalog: None,
};

impl Language {
    /// Every language, in the order the menu lists them.
    pub const ALL: [Language; 2] = [Language::English, Language::Portuguese];

    /// The language the interface text is written in.
    pub const SOURCE: Language = Language::Portuguese;

    pub fn info(self) -> &'static LanguageInfo {
        match self {
            Language::English => &ENGLISH,
            Language::Portuguese => &PORTUGUESE,
        }
    }

    pub fn code(self) -> &'static str {
        self.info().code
    }

    pub fn native_name(self) -> &'static str {
        self.info().native_name
    }

    /// The language for a BCP 47 tag such as `en`, `en-US`, `pt` or `pt-BR`:
    /// the exact tag first, then the primary language (`pt-PT` → Portuguese).
    pub fn from_code(code: &str) -> Option<Language> {
        let code = code.trim();
        let primary = |tag: &str| {
            tag.split(['-', '_'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
        };
        Language::ALL
            .into_iter()
            .find(|language| language.code().eq_ignore_ascii_case(code))
            .or_else(|| {
                let wanted = primary(code);
                Language::ALL
                    .into_iter()
                    .find(|language| !wanted.is_empty() && primary(language.code()) == wanted)
            })
    }

    fn index(self) -> usize {
        Language::ALL
            .iter()
            .position(|language| *language == self)
            .unwrap_or(0)
    }
}

impl Serialize for Language {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

/// An unknown or damaged code falls back to the default language instead of
/// failing, so it never throws away the rest of the saved preferences.
impl<'de> Deserialize<'de> for Language {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = String::deserialize(deserializer).unwrap_or_default();
        Ok(Language::from_code(&code).unwrap_or_default())
    }
}

/// A text built at run time, split at its `{}` placeholders.
struct Template {
    parts: Vec<&'static str>,
    translation: &'static str,
}

/// One language's translations.
struct Catalog {
    exact: HashMap<&'static str, &'static str>,
    /// Templates, the most specific (longest fixed text) first.
    templates: Vec<Template>,
}

/// A problem found while reading a catalog, reported by the tests.
#[derive(Debug, PartialEq)]
pub struct CatalogIssue {
    pub line: usize,
    pub message: String,
}

/// Turns `\n`, `\t` and `\\` into the characters they stand for. Only the
/// few entries that use them are copied, once, for the life of the program.
fn unescape(text: &'static str) -> &'static str {
    if !text.contains('\\') {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    Box::leak(out.into_boxed_str())
}

fn placeholders(text: &str) -> usize {
    text.matches("{}").count()
}

impl Catalog {
    fn parse(text: &'static str) -> (Catalog, Vec<CatalogIssue>) {
        let mut exact = HashMap::new();
        let mut templates = Vec::new();
        let mut issues = Vec::new();
        for (index, line) in text.lines().enumerate() {
            let line_number = index + 1;
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((source, translation)) = line.split_once('\t') else {
                issues.push(CatalogIssue {
                    line: line_number,
                    message: "no tab between the source and the translation".to_owned(),
                });
                continue;
            };
            let (source, translation) = (unescape(source), unescape(translation));
            if source.is_empty() || translation.trim().is_empty() {
                issues.push(CatalogIssue {
                    line: line_number,
                    message: "empty source or translation".to_owned(),
                });
                continue;
            }
            if placeholders(source) != placeholders(translation) {
                issues.push(CatalogIssue {
                    line: line_number,
                    message: format!("placeholders differ in {source:?}"),
                });
                continue;
            }
            if exact.insert(source, translation).is_some() {
                issues.push(CatalogIssue {
                    line: line_number,
                    message: format!("duplicate entry {source:?}"),
                });
            }
            if placeholders(source) > 0 {
                templates.push(Template {
                    parts: source.split("{}").collect(),
                    translation,
                });
            }
        }
        templates.sort_by_key(|template| {
            std::cmp::Reverse(template.parts.iter().map(|part| part.len()).sum::<usize>())
        });
        (Catalog { exact, templates }, issues)
    }

    /// The values `text` puts in `parts`' placeholders, if it fits them.
    fn match_parts<'a>(parts: &[&str], text: &'a str) -> Option<Vec<&'a str>> {
        let (first, last) = (parts[0], parts[parts.len() - 1]);
        if text.len() < first.len() + last.len()
            || !text.starts_with(first)
            || !text.ends_with(last)
        {
            return None;
        }
        let mut rest = &text[first.len()..text.len() - last.len()];
        let mut values = Vec::with_capacity(parts.len() - 1);
        for middle in &parts[1..parts.len() - 1] {
            // Two placeholders side by side cannot be told apart.
            if middle.is_empty() {
                return None;
            }
            let at = rest.find(middle)?;
            values.push(&rest[..at]);
            rest = &rest[at + middle.len()..];
        }
        values.push(rest);
        values
            .iter()
            .all(|value| !value.is_empty())
            .then_some(values)
    }

    fn fill(translation: &str, values: &[&str]) -> String {
        let mut out = String::with_capacity(translation.len() + 16);
        let mut values = values.iter();
        let mut pieces = translation.split("{}").peekable();
        while let Some(piece) = pieces.next() {
            out.push_str(piece);
            if pieces.peek().is_some() {
                out.push_str(values.next().copied().unwrap_or(""));
            }
        }
        out
    }

    fn translate_template(&self, text: &str) -> Option<String> {
        self.templates.iter().find_map(|template| {
            Self::match_parts(&template.parts, text)
                .map(|values| Self::fill(template.translation, &values))
        })
    }
}

static CATALOGS: [OnceLock<(Catalog, Vec<CatalogIssue>)>; Language::ALL.len()] =
    [const { OnceLock::new() }; Language::ALL.len()];

fn catalog(language: Language) -> Option<&'static Catalog> {
    if language == Language::SOURCE {
        return None;
    }
    let text = language.info().catalog?;
    Some(
        &CATALOGS[language.index()]
            .get_or_init(|| Catalog::parse(text))
            .0,
    )
}

/// The problems in `language`'s catalog (none for the source language).
#[cfg(test)]
pub fn catalog_issues(language: Language) -> &'static [CatalogIssue] {
    match language.info().catalog {
        Some(text) => {
            &CATALOGS[language.index()]
                .get_or_init(|| Catalog::parse(text))
                .1
        }
        None => &[],
    }
}

/// How many texts `language`'s catalog translates.
#[cfg(test)]
pub fn catalog_len(language: Language) -> usize {
    catalog(language).map_or(0, |catalog| catalog.exact.len())
}

// The tests keep the source language so their expectations read the text as
// written; a test that needs another language sets it on its own thread.
#[cfg(not(test))]
const DEFAULT_LANGUAGE: Language = Language::English;
#[cfg(test)]
const DEFAULT_LANGUAGE: Language = Language::SOURCE;

/// Texts built at run time already matched against the templates.
#[derive(Default)]
struct Memo {
    language: Option<Language>,
    entries: HashMap<Box<str>, Option<Box<str>>>,
}

const MEMO_LIMIT: usize = 4096;

thread_local! {
    // The interface runs on one thread; each thread keeps its own choice.
    static ACTIVE: Cell<Language> = const { Cell::new(DEFAULT_LANGUAGE) };
    static MEMO: RefCell<Memo> = RefCell::new(Memo::default());
}

/// The language the interface is shown in.
pub fn language() -> Language {
    ACTIVE.with(Cell::get)
}

/// Shows the interface in `language` from the next frame on.
pub fn set_language(language: Language) {
    ACTIVE.with(|active| active.set(language));
    MEMO.with(|memo| *memo.borrow_mut() = Memo::default());
}

/// `text` in `language`: its catalog entry, a template filled with the
/// values `text` carries, or `text` itself when there is no translation.
#[cfg(test)]
pub fn translate(language: Language, text: &str) -> Cow<'_, str> {
    let Some(catalog) = catalog(language) else {
        return Cow::Borrowed(text);
    };
    if let Some(found) = catalog.exact.get(text) {
        return Cow::Borrowed(*found);
    }
    catalog
        .translate_template(text)
        .map_or(Cow::Borrowed(text), Cow::Owned)
}

/// A fixed interface text in the active language (one hash probe).
pub fn tr(text: &str) -> &str {
    catalog(language())
        .and_then(|catalog| catalog.exact.get(text).copied())
        .unwrap_or(text)
}

/// Any interface text in the active language, including texts built at run
/// time such as `Parede criada (3,00 m).`. Template matches are remembered.
pub fn tr_text(text: &str) -> Cow<'_, str> {
    let language = language();
    let Some(catalog) = catalog(language) else {
        return Cow::Borrowed(text);
    };
    if let Some(found) = catalog.exact.get(text) {
        return Cow::Borrowed(*found);
    }
    if catalog.templates.is_empty() || text.is_empty() {
        return Cow::Borrowed(text);
    }
    MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.language != Some(language) || memo.entries.len() >= MEMO_LIMIT {
            *memo = Memo {
                language: Some(language),
                entries: HashMap::new(),
            };
        }
        if let Some(remembered) = memo.entries.get(text) {
            return remembered
                .as_deref()
                .map_or(Cow::Borrowed(text), |found| Cow::Owned(found.to_owned()));
        }
        let found = catalog.translate_template(text);
        memo.entries
            .insert(text.into(), found.as_deref().map(Into::into));
        found.map_or(Cow::Borrowed(text), Cow::Owned)
    })
}

/// Translates `template` (a catalog key with `{}` placeholders) and puts
/// `values` in its placeholders, in order.
pub fn trf(template: &str, values: &[&dyn Display]) -> String {
    let values: Vec<String> = values.iter().map(ToString::to_string).collect();
    let values: Vec<&str> = values.iter().map(String::as_str).collect();
    Catalog::fill(tr(template), &values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_parses_without_issues() {
        for language in Language::ALL {
            let issues = catalog_issues(language);
            assert!(
                issues.is_empty(),
                "{} catalog: {issues:#?}",
                language.code()
            );
            if language != Language::SOURCE {
                assert!(
                    catalog_len(language) > 500,
                    "{} is too small",
                    language.code()
                );
            }
        }
    }

    #[test]
    fn languages_have_unique_codes_that_round_trip() {
        let mut codes: Vec<&str> = Language::ALL.iter().map(|l| l.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), Language::ALL.len());
        for language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), Some(language));
            assert!(!language.native_name().is_empty());
            assert!(!language.info().english_name.is_empty());
            let json = serde_json::to_string(&language).unwrap();
            assert_eq!(serde_json::from_str::<Language>(&json).unwrap(), language);
        }
        assert_eq!(Language::default(), Language::English);
        assert_eq!(Language::from_code("pt"), Some(Language::Portuguese));
        assert_eq!(Language::from_code("PT_pt"), Some(Language::Portuguese));
        assert_eq!(Language::from_code("en-US"), Some(Language::English));
        assert_eq!(Language::from_code("xx"), None);
        // A damaged value keeps the default instead of failing the whole file.
        assert_eq!(
            serde_json::from_str::<Language>("\"klingon\"").unwrap(),
            Language::English
        );
        assert_eq!(
            serde_json::from_str::<Language>("42").unwrap(),
            Language::English
        );
    }

    #[test]
    fn translates_fixed_texts_and_falls_back_to_the_source() {
        assert_eq!(translate(Language::English, "Arquivo"), "File");
        assert_eq!(translate(Language::English, "Salvar"), "Save");
        assert_eq!(translate(Language::Portuguese, "Arquivo"), "Arquivo");
        // Text with no entry (a room the user named) is shown as written.
        assert_eq!(
            translate(Language::English, "Cozinha da vó"),
            "Cozinha da vó"
        );
    }

    #[test]
    fn fills_templates_with_the_values_a_message_carries() {
        let parts = ["Parede criada (", ")."];
        assert_eq!(
            Catalog::match_parts(&parts, "Parede criada (3,00 m)."),
            Some(vec!["3,00 m"])
        );
        assert_eq!(Catalog::match_parts(&parts, "Parede criada ()."), None);
        assert_eq!(Catalog::match_parts(&parts, "Porta criada (1 m)."), None);
        let two = ["", " de ", " módulos"];
        assert_eq!(
            Catalog::match_parts(&two, "3 de 12 módulos"),
            Some(vec!["3", "12"])
        );
        assert_eq!(
            Catalog::fill("{} of {} modules", &["3", "12"]),
            "3 of 12 modules"
        );

        let (catalog, issues) = Catalog::parse(
            "# test\nParede criada ({}).\tWall created ({}).\n{} de {} módulos\t{} of {} modules\nLinha\\nquebrada\tBroken\\nline\n",
        );
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(
            catalog.translate_template("Parede criada (2,50 m)."),
            Some("Wall created (2,50 m).".to_owned())
        );
        assert_eq!(
            catalog.translate_template("3 de 12 módulos"),
            Some("3 of 12 modules".to_owned())
        );
        assert_eq!(catalog.exact.get("Linha\nquebrada"), Some(&"Broken\nline"));
    }

    #[test]
    fn reports_broken_catalog_lines() {
        let (_, issues) = Catalog::parse("Sem tab\nA\tB\nA\tC\nValor {}\tValue\n\tvazio\n");
        let lines: Vec<usize> = issues.iter().map(|issue| issue.line).collect();
        assert_eq!(lines, vec![1, 3, 4, 5], "{issues:#?}");
    }

    #[test]
    fn the_active_language_is_per_thread_and_remembers_built_texts() {
        std::thread::spawn(|| {
            assert_eq!(language(), Language::SOURCE);
            assert_eq!(tr("Arquivo"), "Arquivo");
            set_language(Language::English);
            assert_eq!(tr("Arquivo"), "File");
            assert_eq!(tr_text("Arquivo"), "File");
            assert_eq!(
                trf("Parede criada ({}).", &[&"3,00 m"]),
                "Wall created (3,00 m)."
            );
            // Matched once, then served from memory with the same result.
            assert_eq!(tr_text("Parede criada (4,20 m)."), "Wall created (4,20 m).");
            assert_eq!(tr_text("Parede criada (4,20 m)."), "Wall created (4,20 m).");
            assert_eq!(tr_text("Texto sem tradução"), "Texto sem tradução");
            set_language(Language::Portuguese);
            assert_eq!(
                tr_text("Parede criada (4,20 m)."),
                "Parede criada (4,20 m)."
            );
        })
        .join()
        .unwrap();
        // Another thread is not affected.
        assert_eq!(language(), Language::SOURCE);
    }
}
