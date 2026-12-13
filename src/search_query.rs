//! The search box grammar: free words, quoted phrases, and `key:value`
//! filters. Pure text in, structured query out; the archive turns it into
//! FTS5 `MATCH` strings or `LIKE` patterns and resolves names to ids.
//!
//! Grammar, in short:
//!
//! - Whitespace separates tokens. A token that is one quoted segment
//!   (`"difference engine"`) is a literal phrase, never a filter, so
//!   `"from: ada"` searches for that text.
//! - A `"` in the middle of a token quotes part of its value, so
//!   `from:"Ada Lovelace"` is one filter whose value has a space.
//! - A backslash escapes the next character (`\:`, `\"`, `\\`), which
//!   keeps it from acting as a separator, a quote, or a colon.
//! - `key:value` is a filter when the key is known: `from`, `in`, `has`,
//!   `before`, `after`, plus the Portuguese aliases `de`, `em`, `tem`,
//!   matched without case. An unknown key stays a literal term, colon
//!   and all, as does a known key with an invalid kind or date.
//!
//! Semantics: free terms are separate requirements (each must be found
//! somewhere), a phrase must appear as written.

use std::ops::Range;

use jiff::civil::Date;

/// One free-text or quoted-phrase term, with its byte span in the query
/// the reader typed (for a later filter-chip UI).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextTerm {
    pub text: String,
    pub phrase: bool,
    pub span: Range<usize>,
}

/// A name filter's value (`from:`/`in:`), with its whole token's span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameFilter {
    pub value: String,
    pub span: Range<usize>,
}

/// The `has:` kinds: pictures and videos together, documents, links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HasKind {
    Photo,
    Document,
    Link,
}

/// A `has:` filter, with its whole token's span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HasFilter {
    pub kind: HasKind,
    pub span: Range<usize>,
}

/// A `before:`/`after:` filter's date, with its whole token's span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DateFilter {
    pub date: Date,
    pub span: Range<usize>,
}

/// A filter token as the chip row shows it: the literal text the reader
/// typed and its byte span in the query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterToken {
    pub span: Range<usize>,
    pub label: String,
}

/// A parsed search query: text terms in typed order, and each filter the
/// reader wrote, repetitions kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedQuery {
    pub terms: Vec<TextTerm>,
    pub from: Vec<NameFilter>,
    pub chats: Vec<NameFilter>,
    pub has: Vec<HasFilter>,
    pub before: Vec<DateFilter>,
    pub after: Vec<DateFilter>,
}

impl ParsedQuery {
    /// Whether a `has:link` filter is among the filters.
    pub fn has_link(&self) -> bool {
        self.has.iter().any(|filter| filter.kind == HasKind::Link)
    }

    /// Every filter token in typed order, with the literal text of its span.
    /// Free-text terms are not filters and are left out.
    pub fn filter_tokens(&self, query: &str) -> Vec<FilterToken> {
        self.filter_spans()
            .into_iter()
            .map(|span| FilterToken {
                label: query.get(span.clone()).unwrap_or_default().to_owned(),
                span,
            })
            .collect()
    }

    /// Every filter's whole-token span, sorted as the reader typed them.
    pub fn filter_spans(&self) -> Vec<Range<usize>> {
        let mut spans: Vec<Range<usize>> = self
            .from
            .iter()
            .map(|filter| filter.span.clone())
            .chain(self.chats.iter().map(|filter| filter.span.clone()))
            .chain(self.has.iter().map(|filter| filter.span.clone()))
            .chain(self.before.iter().map(|filter| filter.span.clone()))
            .chain(self.after.iter().map(|filter| filter.span.clone()))
            .collect();
        spans.sort_by_key(|span| span.start);
        spans
    }

    /// The FTS5 `MATCH` expression for the text terms, or `None` when
    /// there are no terms or one of them yields no token for the
    /// `unicode61` tokenizer (an emoji, punctuation alone): the caller
    /// then falls back to `LIKE` for the whole text predicate.
    ///
    /// Every term is quoted, with its quotes doubled, so typed text can
    /// never become FTS5 syntax. A free term matches by prefix at the
    /// end of its quoted form; a phrase matches exactly as written.
    pub fn fts_match(&self) -> Option<String> {
        if self.terms.is_empty() {
            return None;
        }
        let mut parts = Vec::with_capacity(self.terms.len());
        for term in &self.terms {
            if !term_tokenizes(&term.text) {
                return None;
            }
            let quoted = format!("\"{}\"", term.text.replace('"', "\"\""));
            parts.push(if term.phrase {
                quoted
            } else {
                format!("{quoted}*")
            });
        }
        Some(parts.join(" AND "))
    }
}

/// Whether `text` holds anything `unicode61` can tokenize: at least one
/// alphanumeric character. Symbols, punctuation and marks alone (most
/// emoji included) are separators there and produce no token.
fn term_tokenizes(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

/// Parses `input` into terms and filters. Never fails: shapes the
/// grammar does not recognise stay literal text.
pub fn parse(input: &str) -> ParsedQuery {
    let mut parsed = ParsedQuery::default();
    let mut chars = input.char_indices().peekable();
    while chars.peek().is_some() {
        while chars.peek().is_some_and(|(_, c)| c.is_whitespace()) {
            chars.next();
        }
        let Some(&(start, _)) = chars.peek() else {
            break;
        };
        let mut text = String::new();
        let mut colon: Option<usize> = None;
        let mut quoted_only = true;
        let mut quoted_segments = 0usize;
        let mut end = start;
        while let Some(&(at, c)) = chars.peek() {
            if c.is_whitespace() {
                break;
            }
            end = at + c.len_utf8();
            match c {
                '"' => {
                    chars.next();
                    quoted_segments += 1;
                    end = at + 1;
                    while let Some(&(inner_at, inner)) = chars.peek() {
                        end = inner_at + inner.len_utf8();
                        chars.next();
                        match inner {
                            '"' => break,
                            '\\' => {
                                if let Some(&(next_at, next)) = chars.peek() {
                                    end = next_at + next.len_utf8();
                                    chars.next();
                                    text.push(next);
                                } else {
                                    text.push('\\');
                                }
                            }
                            _ => text.push(inner),
                        }
                    }
                }
                '\\' => {
                    quoted_only = false;
                    chars.next();
                    match chars.next() {
                        Some((next_at, next)) => {
                            end = next_at + next.len_utf8();
                            text.push(next);
                        }
                        None => text.push('\\'),
                    }
                }
                ':' => {
                    quoted_only = false;
                    if colon.is_none() && quoted_segments == 0 {
                        colon = Some(text.len());
                    }
                    chars.next();
                    text.push(c);
                }
                _ => {
                    quoted_only = false;
                    chars.next();
                    text.push(c);
                }
            }
        }
        let span = start..end;
        if quoted_only && quoted_segments == 1 {
            if !text.trim().is_empty() {
                parsed.terms.push(TextTerm {
                    text,
                    phrase: true,
                    span,
                });
            }
            continue;
        }
        let literal = |parsed: &mut ParsedQuery| {
            if !text.trim().is_empty() {
                parsed.terms.push(TextTerm {
                    text: text.clone(),
                    phrase: false,
                    span: span.clone(),
                });
            }
        };
        let Some(at) = colon else {
            literal(&mut parsed);
            continue;
        };
        let (key, value) = text.split_at(at);
        let value = &value[1..];
        match filter_key(key) {
            Some(FilterKey::From) if !value.is_empty() => parsed.from.push(NameFilter {
                value: value.to_owned(),
                span,
            }),
            Some(FilterKey::In) if !value.is_empty() => parsed.chats.push(NameFilter {
                value: value.to_owned(),
                span,
            }),
            Some(FilterKey::Has) => match has_kind(value) {
                Some(kind) => parsed.has.push(HasFilter { kind, span }),
                None => literal(&mut parsed),
            },
            Some(FilterKey::Before) => match date_value(value) {
                Some(date) => parsed.before.push(DateFilter { date, span }),
                None => literal(&mut parsed),
            },
            Some(FilterKey::After) => match date_value(value) {
                Some(date) => parsed.after.push(DateFilter { date, span }),
                None => literal(&mut parsed),
            },
            _ => literal(&mut parsed),
        }
    }
    parsed
}

/// Removes `span` from `text`, taking the whitespace on one side of it along
/// so no double or edge space is left. The span is a byte range, so accented
/// text and other multi-byte characters are cut only where the caller's
/// parser put the token, never in the middle of a character. An invalid or
/// out-of-range span leaves `text` unchanged.
pub fn remove_span(text: &str, span: Range<usize>) -> String {
    if span.start >= span.end
        || span.end > text.len()
        || !text.is_char_boundary(span.start)
        || !text.is_char_boundary(span.end)
    {
        return text.to_owned();
    }
    let before = &text[..span.start];
    let after = &text[span.end..];
    let before_space = before.chars().next_back().is_some_and(char::is_whitespace);
    let after_space = after.chars().next().is_some_and(char::is_whitespace);
    match (before_space, after_space) {
        (true, true) => {
            let left = before.trim_end_matches(char::is_whitespace);
            let right = after.trim_start_matches(char::is_whitespace);
            if left.is_empty() {
                right.to_owned()
            } else if right.is_empty() {
                left.to_owned()
            } else {
                format!("{left} {right}")
            }
        }
        (true, false) if after.is_empty() => {
            before.trim_end_matches(char::is_whitespace).to_owned()
        }
        (false, true) if before.is_empty() => {
            after.trim_start_matches(char::is_whitespace).to_owned()
        }
        _ => format!("{before}{after}"),
    }
}

/// Removes every filter token from `query`, keeping the free-text terms the
/// reader typed. Spaces left around the cuts collapse, and the result is
/// trimmed.
pub fn remove_filters(query: &str) -> String {
    let mut text = query.to_owned();
    for span in parse(query).filter_spans().into_iter().rev() {
        text = remove_span(&text, span);
    }
    text.trim().to_owned()
}

enum FilterKey {
    From,
    In,
    Has,
    Before,
    After,
}

/// The filter `key` names, ASCII case-insensitively, with the Portuguese
/// aliases for `from:`, `in:` and `has:`.
fn filter_key(key: &str) -> Option<FilterKey> {
    if key.eq_ignore_ascii_case("from") || key.eq_ignore_ascii_case("de") {
        Some(FilterKey::From)
    } else if key.eq_ignore_ascii_case("in") || key.eq_ignore_ascii_case("em") {
        Some(FilterKey::In)
    } else if key.eq_ignore_ascii_case("has") || key.eq_ignore_ascii_case("tem") {
        Some(FilterKey::Has)
    } else if key.eq_ignore_ascii_case("before") {
        Some(FilterKey::Before)
    } else if key.eq_ignore_ascii_case("after") {
        Some(FilterKey::After)
    } else {
        None
    }
}

fn has_kind(value: &str) -> Option<HasKind> {
    if value.eq_ignore_ascii_case("photo") {
        Some(HasKind::Photo)
    } else if value.eq_ignore_ascii_case("document") {
        Some(HasKind::Document)
    } else if value.eq_ignore_ascii_case("link") {
        Some(HasKind::Link)
    } else {
        None
    }
}

/// A `YYYY-MM-DD` date, exactly as written; anything else is not a date
/// the filter understands.
fn date_value(value: &str) -> Option<Date> {
    let mut parts = value.split('-');
    let year = parts.next()?;
    let month = parts.next()?;
    let day = parts.next()?;
    if parts.next().is_some()
        || year.len() != 4
        || month.len() != 2
        || day.len() != 2
        || !year.bytes().all(|b| b.is_ascii_digit())
        || !month.bytes().all(|b| b.is_ascii_digit())
        || !day.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(parsed: &ParsedQuery) -> Vec<&str> {
        parsed.terms.iter().map(|term| term.text.as_str()).collect()
    }

    #[test]
    fn free_words_are_separate_terms_with_spans() {
        let parsed = parse("difference engine");
        assert_eq!(texts(&parsed), ["difference", "engine"]);
        assert!(parsed.terms.iter().all(|term| !term.phrase));
        assert_eq!(
            &"difference engine"[parsed.terms[0].span.clone()],
            "difference"
        );
        assert_eq!(&"difference engine"[parsed.terms[1].span.clone()], "engine");
    }

    #[test]
    fn a_quoted_phrase_is_one_literal_term() {
        let parsed = parse("the \"difference engine\" assembles");
        assert_eq!(texts(&parsed), ["the", "difference engine", "assembles"]);
        assert!(parsed.terms[1].phrase);
        assert_eq!(
            &"the \"difference engine\" assembles"[parsed.terms[1].span.clone()],
            "\"difference engine\""
        );
    }

    #[test]
    fn a_quoted_filter_lookalike_is_literal_text() {
        let parsed = parse("\"from: ada\"");
        assert_eq!(texts(&parsed), ["from: ada"]);
        assert!(parsed.terms[0].phrase);
        assert!(parsed.from.is_empty());
    }

    #[test]
    fn known_keys_are_filters_and_unknown_keys_are_text() {
        let parsed = parse("from:ada in:club has:photo before:2026-01-02 subject:hi");
        assert_eq!(parsed.from.len(), 1);
        assert_eq!(parsed.from[0].value, "ada");
        assert_eq!(parsed.chats.len(), 1);
        assert_eq!(parsed.chats[0].value, "club");
        assert_eq!(parsed.has[0].kind, HasKind::Photo);
        assert_eq!(parsed.before[0].date.to_string(), "2026-01-02");
        assert_eq!(texts(&parsed), ["subject:hi"]);
    }

    #[test]
    fn keys_are_case_insensitive_and_portuguese_aliases_count() {
        let parsed = parse("FROM:Ada De:Bo EM:Club tem:document HAS:LINK After:2026-03-04");
        assert_eq!(parsed.from.len(), 2);
        assert_eq!(parsed.chats.len(), 1);
        assert_eq!(parsed.has.len(), 2);
        assert_eq!(parsed.after.len(), 1);
        assert!(parsed.terms.is_empty());
    }

    #[test]
    fn a_quoted_value_keeps_its_space() {
        let parsed = parse("from:\"Ada Lovelace\" engine");
        assert_eq!(parsed.from[0].value, "Ada Lovelace");
        assert_eq!(texts(&parsed), ["engine"]);
    }

    #[test]
    fn escapes_keep_separators_literal() {
        let parsed = parse(r##"from\:ada said \"hi\" path\\here"##);
        assert!(parsed.from.is_empty(), "{parsed:?}");
        assert_eq!(texts(&parsed), ["from:ada", "said", "\"hi\"", "path\\here"]);
    }

    #[test]
    fn an_unterminated_quote_takes_the_rest() {
        let parsed = parse("engine \"difference notes");
        assert_eq!(texts(&parsed), ["engine", "difference notes"]);
        assert!(parsed.terms[1].phrase);
    }

    #[test]
    fn an_invalid_kind_or_date_falls_back_to_literal_text() {
        let parsed = parse("has:video before:2026-13-01 after:tomorrow has:");
        assert_eq!(
            texts(&parsed),
            ["has:video", "before:2026-13-01", "after:tomorrow", "has:"]
        );
        assert!(parsed.has.is_empty() && parsed.before.is_empty() && parsed.after.is_empty());
    }

    #[test]
    fn an_empty_filter_value_is_literal_text() {
        let parsed = parse("from: engine");
        assert_eq!(texts(&parsed), ["from:", "engine"]);
        assert!(parsed.from.is_empty());
    }

    #[test]
    fn blank_and_empty_quotes_leave_no_terms() {
        assert!(parse("  ").terms.is_empty());
        assert!(parse("\"\" \" \"").terms.is_empty());
    }

    #[test]
    fn match_strings_quote_every_term() {
        let parsed = parse("difference \"the engine\"");
        assert_eq!(
            parsed.fts_match().as_deref(),
            Some("\"difference\"* AND \"the engine\"")
        );
        // A quote inside a term is doubled, never FTS5 syntax.
        let parsed = parse("a\\\"b");
        assert_eq!(parsed.fts_match().as_deref(), Some("\"a\"\"b\"*"));
    }

    #[test]
    fn a_tokenless_term_has_no_match_so_the_caller_falls_back() {
        assert_eq!(parse("🔥").fts_match(), None);
        assert_eq!(parse("engine 🔥").fts_match(), None);
        assert_eq!(parse("has:photo").fts_match(), None);
        assert_eq!(parse("100%").fts_match().as_deref(), Some("\"100%\"*"));
    }

    #[test]
    fn filter_spans_cover_the_whole_token() {
        let query = "go from:ada go";
        let parsed = parse(query);
        assert_eq!(&query[parsed.from[0].span.clone()], "from:ada");
        assert_eq!(&query[parsed.terms[1].span.clone()], "go");
    }

    #[test]
    fn filter_tokens_follow_typed_order_and_skip_free_terms() {
        let query = "report from:Ada has:photo in:\"Rust Berlin\" after:2026-01-02 report";
        let tokens = parse(query).filter_tokens(query);
        assert_eq!(
            tokens
                .iter()
                .map(|token| token.label.as_str())
                .collect::<Vec<_>>(),
            [
                "from:Ada",
                "has:photo",
                "in:\"Rust Berlin\"",
                "after:2026-01-02"
            ]
        );
        for token in &tokens {
            assert_eq!(&query[token.span.clone()], token.label);
        }
    }

    #[test]
    fn removing_a_span_takes_one_space_and_never_a_character() {
        let query = "report has:photo from:Ada";
        let parsed = parse(query);
        assert_eq!(
            remove_span(query, parsed.has[0].span.clone()),
            "report from:Ada"
        );
        assert_eq!(
            remove_span(query, parsed.from[0].span.clone()),
            "report has:photo"
        );
    }

    #[test]
    fn removing_an_accented_span_leaves_the_other_words_whole() {
        let query = "olá from:Ada café";
        let parsed = parse(query);
        assert_eq!(remove_span(query, parsed.from[0].span.clone()), "olá café");
    }

    #[test]
    fn removing_one_repeated_filter_leaves_the_other() {
        let query = "has:photo report has:photo";
        let parsed = parse(query);
        assert_eq!(
            remove_span(query, parsed.has[0].span.clone()),
            "report has:photo"
        );
        assert_eq!(remove_filters(query), "report");
    }

    #[test]
    fn removing_every_filter_keeps_the_terms_and_collapses_spaces() {
        assert_eq!(remove_filters("report has:photo from:Ada"), "report");
        assert_eq!(
            remove_filters("has:photo report after:2026-01-02"),
            "report"
        );
        assert_eq!(remove_filters("a  has:photo  b"), "a b");
        assert_eq!(remove_filters("from:Ada"), "");
    }

    #[test]
    fn an_invalid_span_leaves_the_text_alone() {
        assert_eq!(remove_span("abc", 2..2), "abc");
        assert_eq!(remove_span("abc", Range { start: 2, end: 1 }), "abc");
        assert_eq!(remove_span("abc", 1..9), "abc");
        // The second byte of "é" is not a character boundary.
        assert_eq!(remove_span("é", 1..2), "é");
    }
}
