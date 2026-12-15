//! Local, table-based correction of finished Portuguese words.
//!
//! The composer asks [`correction_after_typing`] about a word the reader has
//! just finished with a space, a closing punctuation mark or a newline. A
//! small, curated table supplies missing accents and a few unmistakable
//! misspellings. It is not a dictionary: the table is a few kilobytes of
//! static data, read with a binary search, so it costs neither the memory nor
//! the start-up time a full dictionary would. Nothing leaves the process.
//!
//! The rules are deliberately narrow:
//!
//! - Only the word the just-typed separator finishes is considered. `nao`
//!   waits, `nao ` is corrected, and `naozinho` is never touched.
//! - The surrounding token is skipped when it is a URL, e-mail address,
//!   mention, hashtag, path or command, or when it carries a digit.
//! - Case follows what was typed: `Nao` becomes `Não`, `NAO` becomes `NÃO`,
//!   and mixed case is left alone.
//! - Words whose unaccented spelling is itself an everyday Portuguese word,
//!   or differs from the accented form only by a tense or mood, stay out of
//!   the silent table: `esta`, `e`, `seria`, `pais`, `duvida` and `agente`
//!   need context the table does not have. The context pairs the chooser in
//!   `homophones.rs` offers are suggested there, never silently corrected
//!   here. Informal spellings such as `vc`, `tbm`, `eh`, `naum` and `pra`
//!   also stay out.
//!
//! The table is off by default; the reader turns it on in Settings › Chats.
//! It changes what they typed and only speaks Portuguese, so it is not a
//! behaviour to impose.

/// How a finished word is written, keyed by what is typed, both lowercase.
/// Sorted by the first, which is all ASCII, for the binary search below.
const WORDS: &[(&str, &str)] = &[
    ("acao", "ação"),
    ("acoes", "ações"),
    ("agradavel", "agradável"),
    ("alem", "além"),
    ("alguem", "alguém"),
    ("aplicacao", "aplicação"),
    ("aplicacoes", "aplicações"),
    ("apos", "após"),
    ("ate", "até"),
    ("atencao", "atenção"),
    ("atras", "atrás"),
    ("atraves", "através"),
    ("atraz", "atrás"),
    ("concerteza", "com certeza"),
    ("condicao", "condição"),
    ("condicoes", "condições"),
    ("configuracao", "configuração"),
    ("configuracoes", "configurações"),
    ("dao", "dão"),
    ("decisao", "decisão"),
    ("decisoes", "decisões"),
    ("derrepente", "de repente"),
    ("dificeis", "difíceis"),
    ("dificil", "difícil"),
    ("direcao", "direção"),
    ("direcoes", "direções"),
    ("disponiveis", "disponíveis"),
    ("disponivel", "disponível"),
    ("entao", "então"),
    ("estao", "estão"),
    ("excessao", "exceção"),
    ("experiencia", "experiência"),
    ("faceis", "fáceis"),
    ("facil", "fácil"),
    ("familia", "família"),
    ("favoravel", "favorável"),
    ("funcao", "função"),
    ("funcoes", "funções"),
    ("historia", "história"),
    ("horario", "horário"),
    ("horrivel", "horrível"),
    ("impossivel", "impossível"),
    ("incrivel", "incrível"),
    ("informacao", "informação"),
    ("informacoes", "informações"),
    ("invisivel", "invisível"),
    ("irma", "irmã"),
    ("irmao", "irmão"),
    ("irmaos", "irmãos"),
    ("ligacao", "ligação"),
    ("ligacoes", "ligações"),
    ("mae", "mãe"),
    ("mao", "mão"),
    ("maos", "mãos"),
    ("memoria", "memória"),
    ("moveis", "móveis"),
    ("movel", "móvel"),
    ("nacoes", "nações"),
    ("nao", "não"),
    ("ninguem", "ninguém"),
    ("obvio", "óbvio"),
    ("opcao", "opção"),
    ("opcoes", "opções"),
    ("paes", "pães"),
    ("parabens", "parabéns"),
    ("porem", "porém"),
    ("possiveis", "possíveis"),
    ("possivel", "possível"),
    ("propria", "própria"),
    ("proprio", "próprio"),
    ("questao", "questão"),
    ("questoes", "questões"),
    ("regiao", "região"),
    ("regioes", "regiões"),
    ("responsaveis", "responsáveis"),
    ("responsavel", "responsável"),
    ("reuniao", "reunião"),
    ("reunioes", "reuniões"),
    ("salario", "salário"),
    ("sao", "são"),
    ("saudavel", "saudável"),
    ("serio", "sério"),
    ("situacao", "situação"),
    ("situacoes", "situações"),
    ("solucao", "solução"),
    ("solucoes", "soluções"),
    ("tambem", "também"),
    ("terrivel", "terrível"),
    ("usuario", "usuário"),
    ("uteis", "úteis"),
    ("util", "útil"),
    ("vao", "vão"),
    ("varios", "vários"),
    ("versao", "versão"),
    ("versoes", "versões"),
    ("visivel", "visível"),
    ("voce", "você"),
    ("voces", "vocês"),
];

/// Keys whose Title-case spelling is also a common given name or surname, so
/// it is left as typed when capitalized: `Paes`, `Irma` and `Mao` are people,
/// not words missing an accent.
const TITLE_KEPT: &[&str] = &["irma", "mao", "paes"];

/// A replacement in a draft, in character indices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Correction {
    /// The word's first character.
    pub start: usize,
    /// One past its last character.
    pub end: usize,
    /// The word as it should be written, with the typed case.
    pub text: String,
}

impl Correction {
    /// Replaces the word in `draft`, returning how many characters the draft
    /// grew or shrank, which is how far the caret moves.
    pub fn apply(&self, draft: &mut String) -> isize {
        let start = char_offset(draft, self.start);
        let end = char_offset(draft, self.end);
        draft.replace_range(start..end, &self.text);
        self.text.chars().count() as isize - (self.end - self.start) as isize
    }
}

/// The correction for the word a just-typed separator finishes, if the table
/// knows it.
///
/// `typed` is the text of the keystroke that completed the word: a single
/// character, or `'\n'` for the shortcut that inserts a newline. The
/// character before the caret must be that same separator, so a word is only
/// corrected by the keystroke that finished it.
pub fn correction_after_typing(
    draft: &str,
    caret: usize,
    typed: Option<char>,
) -> Option<Correction> {
    let finished = finished_word(draft, caret, typed)?;
    let typed = finished.word.to_lowercase();
    let written = lookup(&typed)?;
    Some(Correction {
        start: finished.start,
        end: finished.end,
        text: spelled(&finished.word, written, &typed)?,
    })
}

/// The word a just-typed separator finishes, in character indices, when it
/// is an ordinary word rather than an address, path, mention, tag or
/// command, or a token carrying a digit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FinishedWord {
    pub start: usize,
    pub end: usize,
    pub word: String,
}

/// Finds the finished word before the separator at `caret - 1`, applying the
/// checks [`correction_after_typing`] has always applied. Shared with the
/// homophone chooser, which offers context pairs instead of correcting.
pub(crate) fn finished_word(
    draft: &str,
    caret: usize,
    typed: Option<char>,
) -> Option<FinishedWord> {
    let typed = typed?;
    // Most keystrokes are letters; they never finish a word, and the draft
    // is not copied for them.
    if !completes(typed) {
        return None;
    }
    let chars: Vec<char> = draft.chars().collect();
    if caret == 0 || caret > chars.len() {
        return None;
    }
    let separator = caret - 1;
    if chars[separator] != typed {
        return None;
    }
    // A `/` command is a whole line, not a word to rewrite. The line ends
    // before the separator that was just typed, so a newline does not hide
    // the command that finished the word.
    let line_start = chars[..separator]
        .iter()
        .rposition(|c| *c == '\n')
        .map_or(0, |at| at + 1);
    if chars[line_start..caret].iter().find(|c| !c.is_whitespace()) == Some(&'/') {
        return None;
    }
    // The run of word characters immediately before the separator.
    let mut start = separator;
    while start > 0 && chars[start - 1].is_alphanumeric() {
        start -= 1;
    }
    if start == separator {
        return None;
    }
    // A token that is an address, path, mention or tag, or that carries a
    // digit, is data rather than a word.
    let mut token_start = start;
    while token_start > 0 && !chars[token_start - 1].is_whitespace() {
        token_start -= 1;
    }
    let mut token_end = separator;
    while token_end < chars.len() && !chars[token_end].is_whitespace() {
        token_end += 1;
    }
    let mut trimmed_start = token_start;
    let mut trimmed_end = token_end;
    while trimmed_start < trimmed_end && opens(chars[trimmed_start]) {
        trimmed_start += 1;
    }
    while trimmed_end > trimmed_start && closes(chars[trimmed_end - 1]) {
        trimmed_end -= 1;
    }
    let token: String = chars[trimmed_start..trimmed_end].iter().collect();
    let word: String = chars[start..separator].iter().collect();
    if token != word || token.chars().any(foreign) {
        return None;
    }
    Some(FinishedWord {
        start,
        end: separator,
        word,
    })
}

/// The table's spelling of a lowercase word.
fn lookup(typed: &str) -> Option<&'static str> {
    WORDS
        .binary_search_by_key(&typed, |(key, _)| *key)
        .ok()
        .map(|at| WORDS[at].1)
}

/// `written` in the case `word` was typed in. Mixed case is returned as
/// `None`: it is more likely deliberate than a typo. `typed` is the word in
/// lowercase, which names the table entry.
pub(crate) fn spelled(word: &str, written: &str, typed: &str) -> Option<String> {
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if !letters.is_empty() && letters.iter().all(|c| c.is_uppercase()) {
        return Some(written.to_uppercase());
    }
    let mut chars = word.chars().filter(|c| c.is_alphabetic());
    let first = chars.next()?;
    if first.is_uppercase() && chars.all(|c| c.is_lowercase()) {
        if TITLE_KEPT.binary_search(&typed).is_ok() {
            return None;
        }
        let mut title = String::with_capacity(written.len());
        let mut written = written.chars();
        if let Some(first) = written.next() {
            title.extend(first.to_uppercase());
        }
        title.extend(written);
        return Some(title);
    }
    if word.chars().any(char::is_uppercase) {
        None
    } else {
        Some(written.to_owned())
    }
}

/// Characters a typed word can end before and count as finished.
fn completes(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '.' | ',' | ';' | ':' | '!' | '?' | '…' | ')' | ']' | '}' | '»' | '"'
        )
}

/// Characters that make the token around a word something other than a plain
/// word.
fn foreign(c: char) -> bool {
    c.is_numeric()
        || matches!(
            c,
            '@' | '#' | '/' | '\\' | ':' | '.' | '_' | '-' | '&' | '=' | '%' | '+' | '$'
        )
}

/// Opening punctuation a token may wear around a word.
fn opens(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '«' | '"' | '\'' | '“' | '‘')
}

/// Closing punctuation a token may wear around a word.
fn closes(c: char) -> bool {
    completes(c) || matches!(c, '\'' | '”' | '’')
}

/// The byte offset of `index`, or the end of the text.
fn char_offset(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(at, _)| at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn correction(draft: &str, typed: char) -> Option<Correction> {
        correction_after_typing(draft, draft.chars().count(), Some(typed))
    }

    fn corrected(draft: &str, typed: char) -> Option<String> {
        let mut draft = draft.to_owned();
        correction(&draft, typed)?.apply(&mut draft);
        Some(draft)
    }

    /// The table is sorted and lowercase so the binary search finds every
    /// entry, and no entry is the correction of another.
    #[test]
    fn the_table_is_sorted_and_unique() {
        for pair in WORDS.windows(2) {
            assert!(pair[0].0 < pair[1].0, "{:?} is out of order", pair[1].0);
        }
        for (typed, written) in WORDS {
            assert_eq!(*typed, typed.to_lowercase(), "{typed} has uppercase");
            assert_eq!(*written, written.to_lowercase(), "{written} has uppercase");
            assert_ne!(typed, written);
            assert!(lookup(typed).is_some(), "{typed} is not found");
        }
        for pair in TITLE_KEPT.windows(2) {
            assert!(pair[0] < pair[1], "{:?} is out of order", pair[1]);
        }
        for key in TITLE_KEPT {
            assert!(lookup(key).is_some(), "{key} is not in the table");
        }
    }

    #[test]
    fn a_finished_word_gets_its_accents() {
        assert_eq!(corrected("nao ", ' ').as_deref(), Some("não "));
        assert_eq!(corrected("voce ", ' ').as_deref(), Some("você "));
        assert_eq!(corrected("estao ", ' ').as_deref(), Some("estão "));
        assert_eq!(corrected("tambem ", ' ').as_deref(), Some("também "));
        assert_eq!(
            corrected("oi gente, nao ", ' ').as_deref(),
            Some("oi gente, não ")
        );
        assert_eq!(corrected("nao,", ',').as_deref(), Some("não,"));
        assert_eq!(corrected("nao!", '!').as_deref(), Some("não!"));
        assert_eq!(corrected("nao.", '.').as_deref(), Some("não."));
        assert_eq!(corrected("nao\n", '\n').as_deref(), Some("não\n"));
    }

    /// Case follows the typed word.
    #[test]
    fn case_is_preserved() {
        assert_eq!(corrected("Nao ", ' ').as_deref(), Some("Não "));
        assert_eq!(corrected("NAO ", ' ').as_deref(), Some("NÃO "));
        assert_eq!(corrected("Voce ", ' ').as_deref(), Some("Você "));
        assert_eq!(corrected("VOCE ", ' ').as_deref(), Some("VOCÊ "));
        assert_eq!(
            corrected("Concerteza ", ' ').as_deref(),
            Some("Com certeza ")
        );
        assert_eq!(
            corrected("CONCERTEZA ", ' ').as_deref(),
            Some("COM CERTEZA ")
        );
        // Mixed case is more likely deliberate than a typo.
        assert_eq!(corrected("NaO ", ' '), None);
        assert_eq!(corrected("nAo ", ' '), None);
        // Title case that is also a name stays: Paes, Irma and Mao are
        // people. The lowercase word and its all-caps form still correct.
        assert_eq!(corrected("Paes ", ' '), None);
        assert_eq!(corrected("Irma ", ' '), None);
        assert_eq!(corrected("Mao ", ' '), None);
        assert_eq!(corrected("paes ", ' ').as_deref(), Some("pães "));
        assert_eq!(corrected("PAES ", ' ').as_deref(), Some("PÃES "));
    }

    /// A word inside a word, or a word no separator finished, is untouched.
    #[test]
    fn only_a_finished_word_is_corrected() {
        assert_eq!(correction_after_typing("nao", 3, None), None);
        assert_eq!(corrected("naozinho ", ' '), None);
        assert_eq!(corrected("nao", ' '), None);
        // The separator must be the one just typed.
        assert_eq!(corrected("nao ", ','), None);
        assert_eq!(corrected("nao-", '-'), None);
        assert_eq!(corrected("nao/", '/'), None);
    }

    /// Addresses, mentions, tags, paths, commands and digit-bearing tokens
    /// are data, not words.
    #[test]
    fn addresses_and_tags_are_left_alone() {
        for typed in [
            "https://example.com/nao ",
            "www.nao ",
            "nao@example.com ",
            "@nao ",
            "#nao ",
            "/nao ",
            "/comando nao ",
            "/comando nao\n",
            "/gif nao\n",
            "  /nao ",
            "nao2 ",
            "2nao ",
            "nao.2 ",
            "user_nao ",
            "nao-sei ",
            "preco=nao ",
            "100%nao ",
        ] {
            let separator = typed.chars().last().unwrap();
            assert_eq!(corrected(typed, separator), None, "{typed:?}");
        }
    }

    /// Words that are Portuguese already, or whose accent would change the
    /// meaning, are not in the table.
    #[test]
    fn words_with_another_meaning_stay_as_typed() {
        for typed in [
            "esta ", "e ", "seria ", "pais ", "duvida ", "agente ", "publica ", "pratica ",
            "proximo ", "vc ", "tbm ", "eh ", "naum ", "pra ", "ta ", "ne ",
        ] {
            assert_eq!(corrected(typed, ' '), None, "{typed:?}");
        }
    }

    /// A punctuation mark around the word does not hide it. The mark that
    /// finishes the word is the one that corrects it.
    #[test]
    fn punctuation_around_the_word_does_not_hide_it() {
        assert_eq!(corrected("(nao)", ')').as_deref(), Some("(não)"));
        assert_eq!(corrected("[nao]", ']').as_deref(), Some("[não]"));
        assert_eq!(corrected("\"nao\"", '"').as_deref(), Some("\"não\""));
    }

    /// A correction that changes the length reports how far the caret moves,
    /// and replacing by character indices keeps accents and emoji intact.
    #[test]
    fn a_larger_correction_moves_the_caret() {
        let draft = "oi concerteza, tudo bem? 🙂";
        let correction = correction_after_typing(draft, 14, Some(',')).expect("known typo");
        assert_eq!(correction.start, 3);
        assert_eq!(correction.end, 13);
        assert_eq!(correction.text, "com certeza");
        let mut edited = draft.to_owned();
        assert_eq!(correction.apply(&mut edited), 1);
        assert_eq!(edited, "oi com certeza, tudo bem? 🙂");
    }
}
