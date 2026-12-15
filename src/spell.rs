//! Local spell checking for the composer.
//!
//! The dictionary is a Hunspell pair the computer already has: the interface
//! language picks its candidates, the pair is read and parsed off the UI
//! thread, and nothing leaves the process. A computer without a matching
//! dictionary simply shows no underline; there is no setting and no download.
//!
//! Only ordinary words are checked. Links, e-mail addresses, paths, tags,
//! mention names, slash-command lines, code fences, inline code, tokens with
//! digits and text still being composed with an input method are left alone.
//! Checking never logs the draft or a word.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

pub use spellbook::Dictionary;
use unicode_segmentation::UnicodeSegmentation;

use crate::i18n::Locale;

/// Longest prefix of a draft that is checked.
pub const MAX_TEXT_CHARS: usize = 4096;
/// Most misspelled words underlined in one draft.
pub const MAX_MARKS: usize = 200;
/// Most corrections offered under the pointer.
pub const MAX_SUGGESTIONS: usize = 5;
/// How long a computer without a dictionary waits before looking again,
/// while a chat is open.
const RETRY: Duration = Duration::from_secs(60);

/// Whether this build reads dictionaries from the computer.
///
/// Tests and demos install a synthetic dictionary instead, so their results
/// never depend on what the machine running them has installed.
pub fn loads_from_disk() -> bool {
    !cfg!(any(test, feature = "demo"))
}

impl Locale {
    /// Dictionary names to try, most exact first.
    ///
    /// A region's own dictionary wins, then the language's generic one, then
    /// one more region that often ships for that language. Chinese has no
    /// Hunspell dictionaries worth checking against and returns none.
    pub fn spell_candidates(self) -> &'static [&'static str] {
        match self {
            Self::English => &["en_US", "en", "en_GB"],
            Self::PortugueseBrazil => &["pt_BR", "pt", "pt_PT"],
            Self::PortuguesePortugal => &["pt_PT", "pt", "pt_BR"],
            Self::German => &["de_DE", "de", "de_AT"],
            Self::Spanish => &["es_ES", "es", "es_MX"],
            Self::Italian => &["it_IT", "it", "it_CH"],
            Self::French => &["fr_FR", "fr", "fr_CA"],
            Self::Russian => &["ru_RU", "ru"],
            Self::ChineseSimplified | Self::ChineseTraditional => &[],
            Self::Turkish => &["tr_TR", "tr"],
            Self::Indonesian => &["id_ID", "id"],
            Self::Javanese => &["jv_ID", "jv"],
            Self::Dutch => &["nl_NL", "nl", "nl_BE"],
            Self::Polish => &["pl_PL", "pl"],
        }
    }
}

/// The two files of a Hunspell dictionary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryFiles {
    pub aff: PathBuf,
    pub dic: PathBuf,
}

/// Looks for a dictionary for the interface language on this computer.
pub fn discover(candidates: &[&str]) -> Option<DictionaryFiles> {
    discover_in(&platform_dirs(), candidates)
}

/// Looks through `dirs` for a dictionary named by `candidates`.
///
/// Each directory is also searched one level down for LibreOffice's `dict-*`
/// extension folders. The function is pure apart from reading those folders,
/// so tests name their own temporary directories.
pub fn discover_in(dirs: &[PathBuf], candidates: &[&str]) -> Option<DictionaryFiles> {
    if candidates.is_empty() {
        return None;
    }
    let mut roots = Vec::new();
    for dir in dirs {
        roots.push(dir.clone());
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("dict-") && entry.path().is_dir() {
                roots.push(entry.path());
            }
        }
    }
    for candidate in candidates {
        for dir in &roots {
            let aff = dir.join(format!("{candidate}.aff"));
            let dic = dir.join(format!("{candidate}.dic"));
            if aff.is_file() && dic.is_file() {
                return Some(DictionaryFiles { aff, dic });
            }
        }
    }
    None
}

fn platform_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path) = std::env::var_os("DICPATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    let base = directories::BaseDirs::new();
    #[cfg(target_os = "linux")]
    {
        if let Some(base) = &base {
            dirs.push(base.home_dir().join(".local/share/hunspell"));
            dirs.push(base.home_dir().join(".local/share/myspell"));
        }
        let data = std::env::var_os("XDG_DATA_DIRS")
            .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
            .filter(|dirs| !dirs.is_empty())
            .unwrap_or_else(|| vec!["/usr/local/share".into(), "/usr/share".into()]);
        for dir in data {
            dirs.push(dir.join("hunspell"));
            dirs.push(dir.join("myspell"));
        }
        dirs.push("/usr/share/myspell/dicts".into());
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(base) = &base {
            dirs.push(base.home_dir().join("Library/Spelling"));
        }
        dirs.push("/Library/Spelling".into());
        dirs.push("/Applications/LibreOffice.app/Contents/Resources/extensions".into());
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(base) = &base {
            dirs.push(base.config_dir().join("hunspell"));
            dirs.push(base.data_local_dir().join("hunspell"));
        }
        for variable in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(programs) = std::env::var_os(variable) {
                dirs.push(PathBuf::from(programs).join("LibreOffice/share/extensions"));
            }
        }
    }
    dirs
}

/// Reads and parses one dictionary pair, off the UI thread in the app.
fn read_dictionary(files: &DictionaryFiles) -> Option<Arc<Dictionary>> {
    let aff = decode(&std::fs::read(&files.aff).ok()?)?;
    let dic = decode(&std::fs::read(&files.dic).ok()?)?;
    let set = aff
        .lines()
        .find_map(|line| line.strip_prefix("SET ").map(str::trim))
        .map(|set| set.to_ascii_uppercase().replace(['-', '_'], ""));
    if let Some(set) = set
        && !matches!(set.as_str(), "UTF8" | "ISO88591" | "ISO885915" | "LATIN1")
    {
        return None;
    }
    Dictionary::new(&aff, &dic).ok().map(Arc::new)
}

fn decode(bytes: &[u8]) -> Option<String> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) || bytes.contains(&0) {
        // UTF-16 dictionaries are not Hunspell's usual encoding.
        return None;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.to_owned());
    }
    // Latin-1 is what older Hunspell dictionaries use when they are not
    // UTF-8; every byte maps to the character with that value.
    Some(bytes.iter().map(|byte| char::from(*byte)).collect())
}

/// A loaded dictionary and the loads still in flight.
#[derive(Default)]
pub struct Spell {
    locale: Locale,
    dictionary: Option<Arc<Dictionary>>,
    /// Changes whenever the dictionary changes, so a menu remembers the
    /// dictionary its suggestions came from.
    generation: u64,
    loading: Option<Loading>,
    last_attempt: Option<Instant>,
}

struct Loading {
    locale: Locale,
    generation: u64,
    receiver: Receiver<Option<Arc<Dictionary>>>,
}

impl Spell {
    /// Builds a spell checker from dictionary text, for demos and tests.
    #[cfg(any(test, feature = "demo"))]
    pub fn from_parts(aff: &str, dic: &str) -> Option<Self> {
        Self::from_parts_for(Locale::default(), aff, dic)
    }

    /// Builds a spell checker whose dictionary belongs to `locale`.
    #[cfg(any(test, feature = "demo"))]
    pub fn from_parts_for(locale: Locale, aff: &str, dic: &str) -> Option<Self> {
        let dictionary = Dictionary::new(aff, dic).ok()?;
        let mut spell = Self {
            locale,
            ..Self::default()
        };
        spell.install(dictionary);
        Some(spell)
    }

    /// Uses a dictionary now, dropping any load in flight.
    pub fn install(&mut self, dictionary: Dictionary) {
        self.dictionary = Some(Arc::new(dictionary));
        self.loading = None;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn dictionary(&self) -> Option<&Dictionary> {
        self.dictionary.as_deref()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Looks for the interface language's dictionary while a chat is open.
    ///
    /// The load runs on its own thread and wakes the window when it ends. A
    /// computer without a dictionary is looked at again at most once a
    /// minute, so installing one while ZapWell runs takes effect without a
    /// restart.
    pub fn ensure(&mut self, locale: Locale, chat_open: bool, waker: &crate::backend::Waker) {
        self.ensure_at(locale, chat_open, Instant::now(), loads_from_disk(), waker);
    }

    fn ensure_at(
        &mut self,
        locale: Locale,
        chat_open: bool,
        now: Instant,
        allow_disk: bool,
        waker: &crate::backend::Waker,
    ) {
        self.set_locale(locale);
        self.poll();
        if !allow_disk || !chat_open || self.dictionary.is_some() || self.loading.is_some() {
            return;
        }
        if self
            .last_attempt
            .is_some_and(|last| now.duration_since(last) < RETRY)
        {
            return;
        }
        self.last_attempt = Some(now);
        let Some(files) = discover(self.locale.spell_candidates()) else {
            return;
        };
        let (sender, receiver) = mpsc::channel();
        let waker = waker.clone();
        let loading = Loading {
            locale: self.locale,
            generation: self.generation,
            receiver,
        };
        let spawned = std::thread::Builder::new()
            .name("spell-dictionary".into())
            .spawn(move || {
                let dictionary = read_dictionary(&files);
                let _ = sender.send(dictionary);
                waker.wake();
            });
        if spawned.is_ok() {
            self.loading = Some(loading);
        }
    }

    fn set_locale(&mut self, locale: Locale) {
        if self.locale != locale {
            self.locale = locale;
            self.dictionary = None;
            self.loading = None;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    fn poll(&mut self) {
        let Some(loading) = &self.loading else {
            return;
        };
        let result = match loading.receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        let valid = loading.generation == self.generation && loading.locale == self.locale;
        self.loading = None;
        if valid && let Some(dictionary) = result {
            self.dictionary = Some(dictionary);
            self.generation = self.generation.wrapping_add(1);
        }
    }
}

/// Checks one word against a dictionary, ignoring normalization differences.
pub fn is_correct(dictionary: &Dictionary, word: &str) -> bool {
    dictionary.check(&normalize(word))
}

/// NFC-normalizes a word and folds typographic apostrophes to `'`.
pub fn normalize(word: &str) -> String {
    let normalized = icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(word);
    normalized.replace(['\u{2018}', '\u{2019}'], "'")
}

/// Up to [`MAX_SUGGESTIONS`] corrections for a word.
///
/// N-gram suggestions are off: they walk the whole dictionary and would stall
/// the right-click menu on a large one.
pub fn suggestions(dictionary: &Dictionary, word: &str) -> Vec<String> {
    let normalized = normalize(word);
    let mut found = Vec::new();
    dictionary
        .suggester()
        .with_ngram_suggestions(false)
        .suggest(&normalized, &mut found);
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .map(|suggestion| case_like(word, &suggestion))
        .filter(|suggestion| suggestion != word && seen.insert(suggestion.clone()))
        .take(MAX_SUGGESTIONS)
        .collect()
}

/// Writes a correction with the casing the reader typed.
pub fn case_like(typed: &str, suggestion: &str) -> String {
    let letters: Vec<char> = typed.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase()) {
        return suggestion.to_uppercase();
    }
    if letters.first().is_some_and(|c| c.is_uppercase()) {
        let mut out = String::with_capacity(suggestion.len());
        let mut first = true;
        for c in suggestion.chars() {
            if first && c.is_alphabetic() {
                out.extend(c.to_uppercase());
                first = false;
            } else {
                out.push(c);
            }
        }
        return out;
    }
    suggestion.to_owned()
}

/// Every ordinary word in `text`, as character ranges.
///
/// `mentions` are the display names chosen in this draft; each `@Name` is
/// skipped whole, spaces included.
pub fn words(text: &str, mentions: &[String]) -> Vec<Range<usize>> {
    ordinary_ranges(text, mentions, 2)
}

/// Every ordinary word in `text` with at least `min_letters` letters, as
/// character ranges. The spell checker uses two; the homophone chooser uses
/// one, because `e` and `a` are single letters.
pub fn ordinary_ranges(text: &str, mentions: &[String], min_letters: usize) -> Vec<Range<usize>> {
    let chars: Vec<char> = text.chars().take(MAX_TEXT_CHARS).collect();
    let excluded = excluded_ranges(&chars, mentions);
    let mut found = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        if chars[start].is_whitespace() {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < chars.len() && !chars[end].is_whitespace() {
            end += 1;
        }
        if !excluded
            .iter()
            .any(|range| ranges_overlap(range, &(start..end)))
            && !skipped_token(&chars[start..end])
        {
            token_words(&chars[start..end], start, min_letters, &mut found);
        }
        start = end;
    }
    found
}

/// The ordinary word containing `index`, if any.
///
/// A caret just after a word still names that word, so a right-click at its
/// right edge checks it.
pub fn word_at(text: &str, index: usize, mentions: &[String]) -> Option<Range<usize>> {
    let words = words(text, mentions);
    if let Some(range) = words
        .iter()
        .find(|range| range.start <= index && index < range.end)
    {
        return Some(range.clone());
    }
    words
        .iter()
        .rev()
        .find(|range| range.start < index && index <= range.end)
        .cloned()
}

/// The character ranges of the misspelled words in `text`.
pub fn marks(text: &str, dictionary: &Dictionary, mentions: &[String]) -> Vec<Range<usize>> {
    let chars: Vec<char> = text.chars().take(MAX_TEXT_CHARS).collect();
    let mut found = Vec::new();
    for range in words(text, mentions) {
        if found.len() >= MAX_MARKS {
            break;
        }
        let word: String = chars[range.clone()].iter().collect();
        if !is_correct(dictionary, &word) {
            found.push(range);
        }
    }
    found
}

fn token_words(token: &[char], offset: usize, min_letters: usize, out: &mut Vec<Range<usize>>) {
    struct Unit {
        start: usize,
        len: usize,
        alpha: bool,
        apostrophe: bool,
    }
    let text: String = token.iter().collect();
    let mut units = Vec::new();
    let mut at = offset;
    for grapheme in text.graphemes(true) {
        let len = grapheme.chars().count();
        let first = grapheme.chars().next().unwrap_or('\0');
        units.push(Unit {
            start: at,
            len,
            alpha: first.is_alphabetic(),
            apostrophe: first == '\'' || first == '\u{2019}',
        });
        at += len;
    }
    let mut index = 0;
    while index < units.len() {
        if !units[index].alpha {
            index += 1;
            continue;
        }
        let start = index;
        let mut end = index + 1;
        let mut letters = 1;
        while end < units.len() {
            if units[end].alpha {
                letters += 1;
                end += 1;
            } else if units[end].apostrophe && end + 1 < units.len() && units[end + 1].alpha {
                letters += 1;
                end += 2;
            } else {
                break;
            }
        }
        if letters >= min_letters {
            let first = &units[start];
            let last = &units[end - 1];
            out.push(first.start..last.start + last.len);
        }
        index = end;
    }
}

fn skipped_token(token: &[char]) -> bool {
    let text: String = token.iter().collect();
    if text.contains("://") || text.contains("www.") {
        return true;
    }
    if text.chars().any(|c| matches!(c, '@' | '#' | '/' | '\\')) {
        return true;
    }
    if token.iter().any(|c| c.is_numeric()) {
        return true;
    }
    // A bare domain such as `example.com`, but not a sentence's full stop.
    if let Some((before, after)) = text.rsplit_once('.')
        && before.chars().any(char::is_alphabetic)
        && after.len() >= 2
        && after.chars().all(char::is_alphabetic)
    {
        return true;
    }
    false
}

fn excluded_ranges(chars: &[char], mentions: &[String]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    // Fenced code, closed by the next fence of three backticks.
    let mut index = 0;
    while index + 2 < chars.len() {
        if chars[index] == '`' && chars[index + 1] == '`' && chars[index + 2] == '`' {
            let start = index;
            let mut close = index + 3;
            let mut end = None;
            while close + 2 < chars.len() {
                if chars[close] == '`' && chars[close + 1] == '`' && chars[close + 2] == '`' {
                    end = Some(close + 3);
                    break;
                }
                close += 1;
            }
            let end = end.unwrap_or(chars.len());
            ranges.push(start..end);
            index = end;
        } else {
            index += 1;
        }
    }
    // A line beginning with `/` is a slash command, not prose.
    let mut line_start = 0;
    while line_start < chars.len() {
        let mut line_end = line_start;
        while line_end < chars.len() && chars[line_end] != '\n' {
            line_end += 1;
        }
        if let Some(first) = chars[line_start..line_end]
            .iter()
            .position(|c| !c.is_whitespace())
            && chars[line_start + first] == '/'
        {
            ranges.push(line_start..line_end);
        }
        if line_end == chars.len() {
            break;
        }
        line_start = line_end + 1;
    }
    // Inline code, outside the fences.
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '`' || within(&ranges, index) {
            index += 1;
            continue;
        }
        let start = index;
        let mut run = 0;
        while index < chars.len() && chars[index] == '`' {
            run += 1;
            index += 1;
        }
        let mut close = index;
        let mut end = None;
        while close < chars.len() {
            if within(&ranges, close) {
                break;
            }
            if chars[close] == '`' {
                let mut other = 0;
                let mut next = close;
                while next < chars.len() && chars[next] == '`' {
                    other += 1;
                    next += 1;
                }
                if other == run {
                    end = Some(next);
                    break;
                }
                close = next;
            } else {
                close += 1;
            }
        }
        let end = end.unwrap_or_else(|| {
            let mut line_end = index;
            while line_end < chars.len() && chars[line_end] != '\n' {
                line_end += 1;
            }
            line_end
        });
        ranges.push(start..end);
        index = end;
    }
    // A selected mention is skipped whole, spaces included.
    for name in mentions {
        let needle: Vec<char> = format!("@{name}").chars().collect();
        if needle.len() < 2 {
            continue;
        }
        let mut index = 0;
        while index + needle.len() <= chars.len() {
            if chars[index..index + needle.len()] == needle[..] {
                let end = index + needle.len();
                ranges.push(index..end);
                index = end;
            } else {
                index += 1;
            }
        }
    }
    ranges
}

fn within(ranges: &[Range<usize>], index: usize) -> bool {
    ranges.iter().any(|range| range.contains(&index))
}

fn ranges_overlap(left: &Range<usize>, right: &Range<usize>) -> bool {
    left.start < right.end && right.start < left.end
}

/// A small Hunspell pair for demos and tests.
#[cfg(any(test, feature = "demo"))]
pub(crate) const DEMO_AFF: &str =
    "SET UTF-8\nTRY esianrtolcdugmphbyfvkwzESIANRTOLCDUGMPHBYFVKWZ'\n";
#[cfg(any(test, feature = "demo"))]
pub(crate) const DEMO_DIC: &str = "\
40
the
quarterly
report
is
ready
for
review
at
or
see
valid
code
hello
world
color
café
don't
isn't
doesn't
l'été
naïve
yes
one
two
three
four
five
six
seven
eight
nine
ten
typed
spelling
composer
local
dictionary
words
word
";

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn dictionary() -> Dictionary {
        Dictionary::new(DEMO_AFF, DEMO_DIC).expect("the synthetic dictionary parses")
    }

    fn text(chars: &[char]) -> String {
        chars.iter().collect()
    }

    fn slice(chars: &[char], range: &Range<usize>) -> String {
        chars[range.clone()].iter().collect()
    }

    #[test]
    fn the_interface_language_picks_dictionary_candidates() {
        assert_eq!(Locale::PortugueseBrazil.spell_candidates()[0], "pt_BR");
        assert_eq!(Locale::PortugueseBrazil.spell_candidates()[1], "pt");
        assert_eq!(Locale::PortuguesePortugal.spell_candidates()[0], "pt_PT");
        assert_eq!(Locale::English.spell_candidates()[0], "en_US");
        assert_eq!(Locale::Dutch.spell_candidates()[0], "nl_NL");
        assert!(Locale::ChineseSimplified.spell_candidates().is_empty());
        assert!(Locale::ChineseTraditional.spell_candidates().is_empty());
    }

    #[test]
    fn discovery_reads_utf8_and_latin1_pairs_and_refuses_half_a_pair() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("dict-pt");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("pt_BR.aff"), "SET UTF-8\n").unwrap();
        std::fs::write(dir.join("pt_BR.dic"), "1\ncafé\n".as_bytes()).unwrap();
        let found = discover_in(&[root.path().to_path_buf()], &["pt_BR"]).expect("nested folder");
        assert_eq!(found.dic, dir.join("pt_BR.dic"));

        let latin = root.path().join("latin");
        std::fs::create_dir_all(&latin).unwrap();
        std::fs::write(latin.join("fr.aff"), b"SET ISO8859-1\n").unwrap();
        std::fs::write(latin.join("fr.dic"), b"1\ncaf\xe9\n").unwrap();
        let found = discover_in(std::slice::from_ref(&latin), &["fr"]).expect("a Latin-1 pair");
        let parsed = read_dictionary(&found).expect("Latin-1 decodes");
        assert!(parsed.check("café"));

        let half = root.path().join("half");
        std::fs::create_dir_all(&half).unwrap();
        std::fs::write(half.join("en_US.aff"), "SET UTF-8\n").unwrap();
        assert_eq!(discover_in(&[half], &["en_US"]), None);

        assert_eq!(
            discover_in(&[Path::new("/no/such/folder").to_path_buf()], &["en_US"]),
            None
        );
        assert_eq!(discover_in(&[latin], &[]), None);
    }

    #[test]
    fn checking_normalizes_nfc_and_typographic_apostrophes() {
        let dictionary = dictionary();
        assert!(is_correct(&dictionary, "café"));
        assert!(
            is_correct(&dictionary, "cafe\u{301}"),
            "NFD matches the dictionary"
        );
        assert!(
            is_correct(&dictionary, "don\u{2019}t"),
            "a curly apostrophe is folded"
        );
        assert!(!is_correct(&dictionary, "reportt"));
    }

    #[test]
    fn suggestions_follow_the_typed_case_and_stop_at_five() {
        let dictionary = dictionary();
        let lower = suggestions(&dictionary, "reportt");
        assert!(lower.contains(&"report".to_owned()));
        let title = suggestions(&dictionary, "Reportt");
        assert!(title.contains(&"Report".to_owned()));
        let upper = suggestions(&dictionary, "REPORTT");
        assert!(upper.contains(&"REPORT".to_owned()));
        assert!(suggestions(&dictionary, "reportt").len() <= MAX_SUGGESTIONS);
        assert_eq!(case_like("NAO", "não"), "NÃO");
        assert_eq!(case_like("Nao", "não"), "Não");
        assert_eq!(case_like("nao", "não"), "não");
    }

    #[test]
    fn words_skip_links_mentions_code_tags_paths_emails_digits_and_emoji() {
        let mentions = vec!["Maria Silva".to_owned()];
        let source = "hello world reportt https://example.com @Maria Silva `reportt` \
                      #report /report C:\\Temp\\report mail@example.com 42 report 👍🏽 \
                      `code reportt` ```\nreportt\n``` `reportt`";
        let chars: Vec<char> = source.chars().collect();
        let found: Vec<String> = words(source, &mentions)
            .iter()
            .map(|range| slice(&chars, range))
            .collect();
        assert_eq!(found, vec!["hello", "world", "reportt", "report"]);
    }

    #[test]
    fn words_split_on_punctuation_and_keep_internal_apostrophes() {
        let chars: Vec<char> = "don't l’été (hello), world!".chars().collect();
        let found: Vec<String> = words(&text(&chars), &[])
            .iter()
            .map(|range| slice(&chars, range))
            .collect();
        assert_eq!(found, vec!["don't", "l’été", "hello", "world"]);
        let chars: Vec<char> = "a I é".chars().collect();
        assert!(
            words(&text(&chars), &[]).is_empty(),
            "single letters stay alone"
        );
    }

    #[test]
    fn ordinary_ranges_with_one_letter_find_e_and_a() {
        let source = "ele e bom, fui a casa";
        let chars: Vec<char> = source.chars().collect();
        let slice = |range: &Range<usize>| text(&chars[range.clone()]);
        let singles: Vec<String> = ordinary_ranges(source, &[], 1).iter().map(slice).collect();
        assert!(singles.contains(&"e".to_owned()));
        assert!(singles.contains(&"a".to_owned()));
        let doubles: Vec<String> = words(source, &[]).iter().map(slice).collect();
        assert!(!doubles.contains(&"e".to_owned()));
        assert!(!doubles.contains(&"a".to_owned()));
        assert_eq!(doubles, vec!["ele", "bom", "fui", "casa"]);
    }

    #[test]
    fn word_at_names_the_word_under_the_caret_or_just_before_it() {
        let source = "hello wörld reportt";
        assert_eq!(word_at(source, 0, &[]), Some(0..5));
        assert_eq!(word_at(source, 4, &[]), Some(0..5), "last letter");
        assert_eq!(word_at(source, 5, &[]), Some(0..5), "right edge");
        assert_eq!(word_at(source, 6, &[]), Some(6..11), "next word");
        assert_eq!(word_at(source, 19, &[]), Some(12..19), "end of the draft");
        assert_eq!(word_at(source, 100, &[]), None);
    }

    #[test]
    fn mention_names_and_commands_are_not_words() {
        let mentions = vec!["Maria Silva".to_owned()];
        assert_eq!(word_at("@Maria Silva hello", 3, &mentions), None);
        assert_eq!(word_at("/report hello", 2, &[]), None);
        assert_eq!(word_at("hello /report", 4, &[]), Some(0..5));
    }

    #[test]
    fn marks_are_only_the_misspelled_words_and_stop_at_the_caps() {
        let dictionary = dictionary();
        let chars: Vec<char> = "the quarterly reportt is ready".chars().collect();
        let found: Vec<String> = marks(&text(&chars), &dictionary, &[])
            .iter()
            .map(|range| slice(&chars, range))
            .collect();
        assert_eq!(found, vec!["reportt"]);

        let mentions = vec!["Maria Silva".to_owned()];
        let source = "@Maria Silva reportt is ready";
        let chars: Vec<char> = source.chars().collect();
        let found: Vec<String> = marks(source, &dictionary, &mentions)
            .iter()
            .map(|range| slice(&chars, range))
            .collect();
        assert_eq!(found, vec!["reportt"], "the mention name is not checked");

        let mut long = String::new();
        for _ in 0..MAX_MARKS + 10 {
            long.push_str("reportt ");
        }
        assert_eq!(marks(&long, &dictionary, &[]).len(), MAX_MARKS);

        let mut beyond = "word ".repeat(MAX_TEXT_CHARS / 5);
        beyond.push_str("reportt");
        assert!(marks(&beyond, &dictionary, &[]).is_empty());
    }

    #[test]
    fn no_test_reads_a_dictionary_from_disk() {
        let mut spell = Spell::default();
        spell.ensure_at(
            Locale::English,
            true,
            Instant::now(),
            loads_from_disk(),
            &crate::backend::Waker::default(),
        );
        assert!(spell.dictionary.is_none());
        assert!(spell.loading.is_none());
        assert!(spell.last_attempt.is_none(), "the disk was never looked at");
        assert!(!loads_from_disk());
    }

    #[test]
    fn a_load_for_another_locale_is_dropped() {
        let dictionary = dictionary();
        let (sender, receiver) = mpsc::channel();
        let mut spell = Spell::default();
        spell.locale = Locale::English;
        spell.loading = Some(Loading {
            locale: Locale::English,
            generation: spell.generation,
            receiver,
        });
        spell.set_locale(Locale::German);
        assert!(spell.loading.is_none(), "the stale load is let go");
        sender.send(Some(Arc::new(dictionary))).ok();
        spell.poll();
        assert!(spell.dictionary.is_none());
    }

    #[test]
    fn a_missing_dictionary_leaves_checking_off() {
        let (sender, receiver) = mpsc::channel();
        let mut spell = Spell::default();
        spell.locale = Locale::English;
        spell.loading = Some(Loading {
            locale: Locale::English,
            generation: spell.generation,
            receiver,
        });
        sender.send(None).unwrap();
        spell.poll();
        assert!(spell.dictionary.is_none());
        assert!(spell.loading.is_none());
    }

    #[test]
    fn installing_a_dictionary_bumps_its_generation() {
        let mut spell = Spell::default();
        let first = spell.generation();
        spell.install(dictionary());
        assert!(spell.generation() > first);
        let after_first = spell.generation();
        spell.install(dictionary());
        assert!(spell.generation() > after_first);
    }
}
