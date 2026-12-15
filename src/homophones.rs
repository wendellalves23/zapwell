//! Context homophones offered, never imposed, in the composer.
//!
//! Both spellings of a pair below are ordinary Portuguese words, so the
//! silent autocorrect table and the dictionary leave them alone. This
//! module ranks the spellings from the neighbours of the word (layer 1),
//! adjusted by the reader's own counted choices in the same context and
//! overall (layer 2, handed in as [`Stat`] counts). It is pure: no egui,
//! no archive, no logging. Counts are keyed by a hash of the pair and the
//! previous word ([`context_hash`]); the next word is not part of the key
//! in this version, so `é` after `ele` and `é` after `ele` in a different
//! following word still share a context, which is deliberate v1 behaviour.
//!
//! The pairs fire on Portuguese text regardless of the interface language,
//! exactly as the autocorrect table does. Deferred pairs stay out until a
//! corpus sentence and a rule exist for them: `agente`/`a gente`,
//! `pais`/`país`, `duvida`/`dúvida`, `seria`, homograph adjectives, and the
//! unaccented `sessao`/`secao` spellings.

/// A pair in the table, by its static id.
pub type PairId = &'static str;

pub const PAIR_E: PairId = "e";
pub const PAIR_A: PairId = "a";
pub const PAIR_ESTA: PairId = "esta";
pub const PAIR_TEM: PairId = "tem";
pub const PAIR_VEM: PairId = "vem";
pub const PAIR_MAL: PairId = "mal";
pub const PAIR_POR: PairId = "por";
pub const PAIR_CONCERTO: PairId = "concerto";
pub const PAIR_SESSAO: PairId = "sessao";

/// One ambiguous family and its spellings, in declaration order. That order
/// is the last tie-break in [`rank`].
pub struct Pair {
    pub id: PairId,
    pub options: &'static [&'static str],
}

const PAIRS: &[Pair] = &[
    Pair {
        id: PAIR_E,
        options: &["e", "é"],
    },
    Pair {
        id: PAIR_A,
        options: &["a", "à"],
    },
    Pair {
        id: PAIR_ESTA,
        options: &["esta", "está"],
    },
    Pair {
        id: PAIR_TEM,
        options: &["tem", "têm"],
    },
    Pair {
        id: PAIR_VEM,
        options: &["vem", "vêm"],
    },
    Pair {
        id: PAIR_MAL,
        options: &["mal", "mau"],
    },
    Pair {
        id: PAIR_POR,
        options: &["por", "porque", "por que", "por quê", "porquê"],
    },
    Pair {
        id: PAIR_CONCERTO,
        options: &["concerto", "conserto"],
    },
    Pair {
        id: PAIR_SESSAO,
        options: &["sessão", "seção"],
    },
];

/// Every shipped pair family, for tests and the chooser's gloss table.
pub fn pairs() -> &'static [Pair] {
    PAIRS
}

/// The pair with this static id, when it is one of the shipped families.
pub fn pair_by_id(id: &str) -> Option<&'static Pair> {
    PAIRS.iter().find(|pair| pair.id == id)
}

/// The family a single-word spelling belongs to. Multi-word answers such as
/// `por que` are recognised by range, not by one word.
fn pair_for_single(word: &str) -> Option<&'static Pair> {
    PAIRS.iter().find(|pair| {
        pair.options
            .iter()
            .any(|option| *option == word && !option.contains(' '))
    })
}

/// How much signal stands behind the first ranked option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    /// A rule predicts the top option strongly.
    Strong,
    /// A rule predicts the top option weakly (a cue, not a conclusion).
    Weak,
    /// The reader's choices in this exact context put the top option first.
    Personal,
    /// Only personal counts (no rule) put the top option first.
    PersonalOnly,
    /// No signal either way; declaration order and the typed spelling win.
    None,
}

/// Why the top option is ranked first, shown in one line in the balloon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    AfterSubject,
    BetweenPeers,
    PluralSubject,
    SingularSubject,
    BeforeGovernedWord,
    AskingWhy,
    WhyAtEndOfQuestion,
    ExplainingWhy,
    ReasonAsNoun,
    FixedPhrase,
    YourUsualChoiceHere,
}

/// What an option means, in one gloss for the balloon row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gloss {
    Conjunction,
    VerbSer,
    Preposition,
    Crase,
    Demonstrative,
    VerbEstar,
    VerbTer,
    VerbTerPlural,
    VerbVir,
    VerbVirPlural,
    Wrongly,
    Bad,
    Because,
    Why,
    ForBy,
    Concert,
    Repair,
    Session,
    Section,
}

/// The gloss of one canonical option.
pub fn gloss_for(pair: &str, option: &str) -> Gloss {
    match (pair, option) {
        (PAIR_E, "é") => Gloss::VerbSer,
        (PAIR_E, _) => Gloss::Conjunction,
        (PAIR_A, "à") => Gloss::Crase,
        (PAIR_A, _) => Gloss::Preposition,
        (PAIR_ESTA, "está") => Gloss::VerbEstar,
        (PAIR_ESTA, _) => Gloss::Demonstrative,
        (PAIR_TEM, "têm") => Gloss::VerbTerPlural,
        (PAIR_TEM, _) => Gloss::VerbTer,
        (PAIR_VEM, "vêm") => Gloss::VerbVirPlural,
        (PAIR_VEM, _) => Gloss::VerbVir,
        (PAIR_MAL, "mal") => Gloss::Wrongly,
        (PAIR_MAL, _) => Gloss::Bad,
        (PAIR_POR, "porque") => Gloss::Because,
        (PAIR_POR, "por") => Gloss::ForBy,
        (PAIR_POR, _) => Gloss::Why,
        (PAIR_CONCERTO, "concerto") => Gloss::Concert,
        (PAIR_CONCERTO, _) => Gloss::Repair,
        (PAIR_SESSAO, "sessão") => Gloss::Session,
        (PAIR_SESSAO, _) => Gloss::Section,
        _ => Gloss::Preposition,
    }
}

/// The neighbours of a word, lowercased. `separator_after` is the character
/// right after the word, when the draft has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub prev: Option<String>,
    pub prev_prev: Option<String>,
    pub next: Option<String>,
    pub at_start: bool,
    pub separator_after: Option<char>,
}

/// Counted choices for one option: in one context (`context_hash` of the
/// pair and previous word), or overall (an empty `context_hash`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub pair: String,
    pub context_hash: String,
    pub option: String,
    pub chosen: i64,
    pub dismissed: i64,
    pub updated_at: i64,
}

/// One ambiguous word in a draft, in character indices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomophoneHit {
    pub start: usize,
    pub end: usize,
    pub pair: PairId,
    pub typed_lower: String,
    pub context: Context,
    pub context_hash: String,
}

/// One option in [`rank`] order, carrying the top option's tier and reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RankedOption {
    pub option: &'static str,
    pub score: i64,
    pub tier: Confidence,
    pub reason: Option<Reason>,
}

/// The hash keying personal counts for a pair after `prev`: FNV-1a 64 over
/// the pair, a NUL byte and the lowercased previous word, as 16 hex digits.
/// No plain neighbour word is stored.
pub fn context_hash(pair: &str, prev: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut fold = |byte: u8| {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for byte in pair.bytes() {
        fold(byte);
    }
    fold(0);
    for byte in prev.to_lowercase().bytes() {
        fold(byte);
    }
    format!("{hash:016x}")
}

/// Writes `canonical` in the case `typed` was typed in, or `None` for mixed
/// case. Multi-word answers follow the whole typed range: `POR QUE` becomes
/// `POR QUÊ`, `Por que` becomes `Por quê`.
pub fn cased(typed: &str, canonical: &str) -> Option<String> {
    crate::autocorrect::spelled(typed, canonical, &typed.to_lowercase())
}

/// Whether `typed` is lower, Title or ALL-CAPS rather than mixed case.
pub fn case_acceptable(typed: &str) -> bool {
    cased(typed, &typed.to_lowercase()).is_some()
}

/// The ambiguous word the separator just typed finished, if it is in a
/// shipped pair. A finished `que` after `por` (one space) extends the range
/// back over both words, as does a `por` whose next word is already there.
pub fn finished(draft: &str, caret: usize, typed: Option<char>) -> Option<HomophoneHit> {
    let word = crate::autocorrect::finished_word(draft, caret, typed)?;
    hits_in(draft, &[]).into_iter().find(|hit| {
        (hit.start == word.start && hit.end == word.end)
            || (hit.start == word.start && word.end < hit.end)
            || (hit.end == word.end && hit.start < word.start)
    })
}

/// The ambiguous word at a character index (inside it, or just after it),
/// honouring skipped contexts the way the spell scan does.
pub fn at(draft: &str, index: usize, mentions: &[String]) -> Option<HomophoneHit> {
    let hits = hits_in(draft, mentions);
    if let Some(hit) = hits
        .iter()
        .find(|hit| hit.start <= index && index < hit.end)
    {
        return Some(hit.clone());
    }
    hits.iter()
        .rev()
        .find(|hit| hit.start < index && index <= hit.end)
        .cloned()
}

/// Every ambiguous word in `draft` whose top ranked option differs from what
/// was typed, at a tier above [`Confidence::None`]: the dotted marks. A word
/// typed in mixed case is never marked, because no cased option could be
/// offered for it. At most [`crate::spell::MAX_MARKS`] marks are returned.
pub fn marks(draft: &str, mentions: &[String], stats: &[Stat]) -> Vec<HomophoneHit> {
    let chars: Vec<char> = draft.chars().collect();
    hits_in(draft, mentions)
        .into_iter()
        .filter(|hit| {
            let typed: String = chars[hit.start..hit.end].iter().collect();
            case_acceptable(&typed)
                && rank(hit, stats).first().is_some_and(|top| {
                    top.option != hit.typed_lower && top.tier != Confidence::None
                })
        })
        .take(crate::spell::MAX_MARKS)
        .collect()
}

/// All pair words in `draft`, with `por que`/`por quê` merged over their
/// single space. Skipped contexts come from the spell scan's ranges.
fn hits_in(draft: &str, mentions: &[String]) -> Vec<HomophoneHit> {
    // Only the checked prefix is scanned, matching the spell scan's ranges;
    // indices stay indices into that prefix of the draft.
    let chars: Vec<char> = draft.chars().take(crate::spell::MAX_TEXT_CHARS).collect();
    let ranges = crate::spell::ordinary_ranges(draft, mentions, 1);
    let word_at = |range: &std::ops::Range<usize>| -> String {
        chars[range.clone()]
            .iter()
            .collect::<String>()
            .to_lowercase()
    };
    let mut hits = Vec::new();
    let mut index = 0;
    while index < ranges.len() {
        let range = ranges[index].clone();
        let word = word_at(&range);
        let merged = if word == "por" && index + 1 < ranges.len() {
            let next = ranges[index + 1].clone();
            let next_word = word_at(&next);
            if next.start == range.end + 1
                && chars.get(range.end) == Some(&' ')
                && matches!(next_word.as_str(), "que" | "quê")
            {
                Some((next, next_word))
            } else {
                None
            }
        } else {
            None
        };
        if let Some((next_range, next_word)) = merged {
            let end = next_range.end;
            hits.push(hit_for(
                &chars,
                &ranges,
                index,
                range.start,
                end,
                PAIR_POR,
                format!("por {next_word}"),
                index + 2,
            ));
            index += 2;
            continue;
        }
        if let Some(pair) = pair_for_single(&word) {
            hits.push(hit_for(
                &chars,
                &ranges,
                index,
                range.start,
                range.end,
                pair.id,
                word,
                index + 1,
            ));
        }
        index += 1;
    }
    hits
}

#[allow(clippy::too_many_arguments)]
fn hit_for(
    chars: &[char],
    ranges: &[std::ops::Range<usize>],
    at: usize,
    start: usize,
    end: usize,
    pair: PairId,
    typed_lower: String,
    next_at: usize,
) -> HomophoneHit {
    let word = |range: &std::ops::Range<usize>| -> String {
        chars[range.clone()]
            .iter()
            .collect::<String>()
            .to_lowercase()
    };
    let prev = at.checked_sub(1).and_then(|i| ranges.get(i)).map(word);
    let prev_prev = at.checked_sub(2).and_then(|i| ranges.get(i)).map(word);
    let next = ranges.get(next_at).map(word);
    // Sentence start: nothing before but spaces, or a sentence-ending mark.
    let mut before = start;
    while before > 0 && matches!(chars[before - 1], ' ' | '\t') {
        before -= 1;
    }
    let at_start =
        before == 0 || matches!(chars[before - 1], '.' | '!' | '?' | '…' | '\n' | ':' | ';');
    let context = Context {
        prev: prev.clone(),
        prev_prev,
        next,
        at_start,
        separator_after: chars.get(end).copied(),
    };
    HomophoneHit {
        start,
        end,
        pair,
        typed_lower,
        context_hash: context_hash(pair, prev.as_deref().unwrap_or("")),
        context,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RuleTier {
    Strong,
    Weak,
}

const SINGULAR_SUBJECTS: &[&str] = &[
    "ele", "ela", "você", "isso", "isto", "aquilo", "quem", "tudo",
];
const PLURAL_SUBJECTS: &[&str] = &["eles", "elas", "vocês"];
const NUMERALS: &[&str] = &[
    "um", "uma", "dois", "duas", "três", "quatro", "cinco", "seis", "sete", "oito", "nove", "dez",
];
const VERB_FORMS: &[&str] = &[
    "vou", "vai", "vem", "vamos", "foi", "chego", "chega", "chegou", "saio", "sai", "saiu",
    "levou", "começou", "acabou", "quer", "quero", "preciso", "pode", "posso", "devo", "estou",
    "está", "é", "sou", "são", "tem", "têm", "vêm", "brincar", "falar", "comer", "partir",
    "chegar", "ir", "ser", "estar",
];

fn plural_looking(word: &str) -> bool {
    word.chars().count() > 2 && word.ends_with('s')
}

fn infinitive_looking(word: &str) -> bool {
    word.ends_with('r')
}

fn verb_shaped(word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    if VERB_FORMS.contains(&word) {
        return true;
    }
    if word.ends_with("ando") || word.ends_with("endo") || word.ends_with("indo") {
        return true;
    }
    word.chars().count() > 3
        && (word.ends_with("ar")
            || word.ends_with("er")
            || word.ends_with("ir")
            || word.ends_with("or"))
}

/// The ordered first-match rule for a hit: the predicted option, its tier
/// and its reason. `None` means no signal in this context.
fn rule_for(hit: &HomophoneHit) -> Option<(&'static str, RuleTier, Reason)> {
    let prev = hit.context.prev.as_deref().unwrap_or("");
    let prev_prev = hit.context.prev_prev.as_deref().unwrap_or("");
    let next = hit.context.next.as_deref().unwrap_or("");
    let at_start = hit.context.at_start;
    match hit.pair {
        PAIR_E => {
            if SINGULAR_SUBJECTS.contains(&prev)
                || (prev == "que" && matches!(prev_prev, "o" | "do"))
            {
                Some(("é", RuleTier::Strong, Reason::AfterSubject))
            } else if at_start || NUMERALS.contains(&prev) {
                Some(("e", RuleTier::Strong, Reason::BetweenPeers))
            } else if verb_shaped(next) {
                Some(("e", RuleTier::Weak, Reason::BetweenPeers))
            } else {
                None
            }
        }
        PAIR_A => {
            const PRONOUNS: &[&str] = &[
                "ele", "ela", "você", "isso", "isto", "mim", "ti", "nós", "nos",
            ];
            if matches!(next, "o" | "os" | "um" | "uns") || PRONOUNS.contains(&next) {
                Some(("a", RuleTier::Strong, Reason::BeforeGovernedWord))
            } else if matches!(prev, "vou" | "vai" | "vamos" | "foi" | "irei" | "cheguei")
                || infinitive_looking(prev)
                || matches!(next, "tarde" | "noite")
            {
                Some(("à", RuleTier::Weak, Reason::FixedPhrase))
            } else {
                None
            }
        }
        PAIR_ESTA => {
            if SINGULAR_SUBJECTS.contains(&prev) {
                Some(("está", RuleTier::Strong, Reason::AfterSubject))
            } else if matches!(prev, "em" | "de" | "com" | "para" | "por") {
                Some(("esta", RuleTier::Strong, Reason::BeforeGovernedWord))
            } else if at_start && verb_shaped(next) {
                Some(("esta", RuleTier::Weak, Reason::SingularSubject))
            } else {
                None
            }
        }
        PAIR_TEM => {
            if PLURAL_SUBJECTS.contains(&prev) {
                Some(("têm", RuleTier::Strong, Reason::PluralSubject))
            } else if plural_looking(prev) {
                Some(("têm", RuleTier::Weak, Reason::PluralSubject))
            } else if SINGULAR_SUBJECTS.contains(&prev) {
                Some(("tem", RuleTier::Strong, Reason::SingularSubject))
            } else if at_start {
                Some(("tem", RuleTier::Weak, Reason::FixedPhrase))
            } else {
                None
            }
        }
        PAIR_VEM => {
            if PLURAL_SUBJECTS.contains(&prev) {
                Some(("vêm", RuleTier::Strong, Reason::PluralSubject))
            } else if plural_looking(prev) {
                Some(("vêm", RuleTier::Weak, Reason::PluralSubject))
            } else if SINGULAR_SUBJECTS.contains(&prev) {
                Some(("vem", RuleTier::Strong, Reason::SingularSubject))
            } else if at_start {
                Some(("vem", RuleTier::Weak, Reason::FixedPhrase))
            } else {
                None
            }
        }
        PAIR_MAL => {
            if infinitive_looking(prev) {
                Some(("mal", RuleTier::Strong, Reason::FixedPhrase))
            } else if matches!(prev, "o" | "um" | "meu" | "seu" | "esse") {
                Some(("mau", RuleTier::Strong, Reason::BeforeGovernedWord))
            } else if matches!(prev, "muito" | "tão" | "sempre" | "nunca" | "estou") {
                Some(("mal", RuleTier::Weak, Reason::FixedPhrase))
            } else {
                None
            }
        }
        PAIR_POR => {
            if matches!(
                prev,
                "o" | "a" | "os" | "as" | "um" | "do" | "da" | "no" | "na"
            ) {
                Some(("porquê", RuleTier::Strong, Reason::ReasonAsNoun))
            } else if hit.context.next.is_none() && hit.context.separator_after == Some('?') {
                // At the end of a question the split question word is
                // `por quê`, whichever joined or split spelling was typed.
                // A draft that merely ends mid-sentence suggests nothing.
                Some(("por quê", RuleTier::Strong, Reason::WhyAtEndOfQuestion))
            } else if matches!(
                prev,
                "sei" | "sabe" | "perguntar" | "razão" | "motivo" | "pergunta" | "causa"
            ) {
                Some(("por que", RuleTier::Strong, Reason::AskingWhy))
            } else if matches!(prev, "é" | "foi") {
                Some(("porque", RuleTier::Strong, Reason::ExplainingWhy))
            } else if at_start {
                Some(("porque", RuleTier::Weak, Reason::ExplainingWhy))
            } else if matches!(
                next,
                "o" | "a" | "os" | "as" | "um" | "uma" | "ele" | "ela" | "isso" | "mim" | "você"
            ) {
                Some(("por", RuleTier::Strong, Reason::BeforeGovernedWord))
            } else {
                None
            }
        }
        PAIR_CONCERTO => {
            let near = [prev, prev_prev, next];
            if near
                .iter()
                .any(|w| matches!(*w, "música" | "show" | "orquestra"))
            {
                Some(("concerto", RuleTier::Weak, Reason::FixedPhrase))
            } else if near.iter().any(|w| matches!(*w, "preço" | "orçamento")) {
                Some(("conserto", RuleTier::Weak, Reason::FixedPhrase))
            } else {
                None
            }
        }
        PAIR_SESSAO => {
            let near = [prev, prev_prev, next];
            if near.iter().any(|w| matches!(*w, "cinema" | "filme")) {
                Some(("sessão", RuleTier::Weak, Reason::FixedPhrase))
            } else if matches!(prev, "documento" | "relatório")
                || matches!(prev_prev, "documento" | "relatório")
            {
                if matches!(next, "do" | "da") {
                    Some(("seção", RuleTier::Weak, Reason::FixedPhrase))
                } else {
                    None
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

struct Scored {
    option: &'static str,
    declaration: usize,
    score: i64,
    context_raw: i64,
    context_chosen: i64,
    global_raw: i64,
}

fn stat_for<'a>(stats: &'a [Stat], pair: &str, hash: &str, option: &str) -> Option<&'a Stat> {
    stats
        .iter()
        .find(|stat| stat.pair == pair && stat.context_hash == hash && stat.option == option)
}

/// Ranks a hit's options. The score is exactly: rule points (50 for a Strong
/// prediction, 20 for a Weak one) plus context points (the context raw
/// `chosen*2 - dismissed`, clamped to [-6, 6], times 10) plus global points
/// plus 1 for the typed option. Global points are `chosen*2 - dismissed`
/// clamped to [-10, 10], on the scale of `(chosen - dismissed/2)` clamped
/// to [-5, 5] and then doubled. For an odd dismissal count this form differs
/// from that planned doubled form by at most one point, which is disclosed
/// here rather than hidden in integer division. Ties break towards the
/// typed option, then towards declaration order.
pub fn rank(hit: &HomophoneHit, stats: &[Stat]) -> Vec<RankedOption> {
    let Some(pair) = pair_by_id(hit.pair) else {
        return Vec::new();
    };
    let rule = rule_for(hit);
    let mut scored: Vec<Scored> = pair
        .options
        .iter()
        .enumerate()
        .map(|(declaration, option)| {
            let rule_points = match rule {
                Some((predicted, tier, _)) if predicted == *option => match tier {
                    RuleTier::Strong => 50,
                    RuleTier::Weak => 20,
                },
                _ => 0,
            };
            let context_stat = stat_for(stats, hit.pair, &hit.context_hash, option);
            let (chosen_ctx, dismissed_ctx) =
                context_stat.map_or((0, 0), |s| (s.chosen, s.dismissed));
            let context_raw = chosen_ctx
                .saturating_mul(2)
                .saturating_sub(dismissed_ctx)
                .clamp(-6, 6);
            let global_stat = stat_for(stats, hit.pair, "", option);
            let (chosen_g, dismissed_g) = global_stat.map_or((0, 0), |s| (s.chosen, s.dismissed));
            let global_raw = chosen_g
                .saturating_mul(2)
                .saturating_sub(dismissed_g)
                .clamp(-10, 10);
            let typed_bias = i64::from(*option == hit.typed_lower);
            Scored {
                option,
                declaration,
                score: rule_points + context_raw * 10 + global_raw + typed_bias,
                context_raw,
                context_chosen: chosen_ctx,
                global_raw,
            }
        })
        .collect();
    scored.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(
                || match (a.option == hit.typed_lower, b.option == hit.typed_lower) {
                    (true, false) => std::cmp::Ordering::Less,
                    (false, true) => std::cmp::Ordering::Greater,
                    _ => std::cmp::Ordering::Equal,
                },
            )
            .then_with(|| a.declaration.cmp(&b.declaration))
    });
    let Some(top) = scored.first() else {
        return Vec::new();
    };
    let rule_predicts_top = rule.is_some_and(|(predicted, _, _)| predicted == top.option);
    let (tier, reason) = if rule_predicts_top && rule.is_some_and(|(_, t, _)| t == RuleTier::Strong)
    {
        (Confidence::Strong, rule.map(|(_, _, r)| r))
    } else if top.context_raw >= 6 && top.context_chosen >= 3 {
        (Confidence::Personal, Some(Reason::YourUsualChoiceHere))
    } else if rule_predicts_top {
        (Confidence::Weak, rule.map(|(_, _, r)| r))
    } else {
        let typed_score = scored
            .iter()
            .find(|entry| entry.option == hit.typed_lower)
            .map_or(0, |entry| entry.score);
        let personal_first = top.option != hit.typed_lower
            && (top.context_raw > 0 || top.global_raw > 0)
            && top.score > typed_score;
        if personal_first {
            (Confidence::PersonalOnly, Some(Reason::YourUsualChoiceHere))
        } else {
            (Confidence::None, None)
        }
    };
    scored
        .into_iter()
        .map(|entry| RankedOption {
            option: entry.option,
            score: entry.score,
            tier,
            reason,
        })
        .collect()
}

/// Records one choice or dismissal in a stats cache, in both the context
/// row and the global row, saturating the counts. The archive write is not
/// mirrored exactly: it evicts context rows past its 512-row cap, this
/// cache does not evict. That is fine, because the worker re-emits the full
/// stored list on every record and that list replaces this cache wholesale,
/// so the interface can rank the next word before the worker answers without
/// the cache ever being the authority.
pub fn apply_record(
    stats: &mut Vec<Stat>,
    pair: &str,
    context: &str,
    option: &str,
    dismissed: bool,
    at: i64,
) {
    fn upsert(
        stats: &mut Vec<Stat>,
        pair: &str,
        hash: &str,
        option: &str,
        dismissed: bool,
        at: i64,
    ) {
        if let Some(stat) = stats
            .iter_mut()
            .find(|s| s.pair == pair && s.context_hash == hash && s.option == option)
        {
            if dismissed {
                stat.dismissed = stat.dismissed.saturating_add(1);
            } else {
                stat.chosen = stat.chosen.saturating_add(1);
            }
            stat.updated_at = at;
        } else {
            stats.push(Stat {
                pair: pair.to_owned(),
                context_hash: hash.to_owned(),
                option: option.to_owned(),
                chosen: i64::from(!dismissed),
                dismissed: i64::from(dismissed),
                updated_at: at,
            });
        }
    }
    if !context.is_empty() {
        upsert(stats, pair, context, option, dismissed, at);
    }
    upsert(stats, pair, "", option, dismissed, at);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// (template with `__`, expected winner, tier of the winner's signal)
    const CORPUS: &[(&str, &str, Confidence)] = &[
        // e / é
        ("ele __ bom demais", "é", Confidence::Strong),
        ("isso __ verdade pura", "é", Confidence::Strong),
        ("o que __ isso mesmo", "é", Confidence::Strong),
        ("__ ele chegou tarde", "e", Confidence::Strong),
        ("um __ dois somam três", "e", Confidence::Strong),
        ("eu __ vou já", "e", Confidence::Weak),
        ("ela __ corajosa e forte", "é", Confidence::Strong),
        // a / à
        ("fui __ o mercado ontem", "a", Confidence::Strong),
        ("deu __ um presente a ele", "a", Confidence::Strong),
        ("entreguei __ ela ontem", "a", Confidence::Strong),
        ("cheguei __ tarde ontem", "à", Confidence::Weak),
        ("vou __ noite ao parque", "à", Confidence::Weak),
        ("quer ir __ praia amanhã", "à", Confidence::Weak),
        ("levou __ os livros dela", "a", Confidence::Strong),
        // esta / está
        ("ele __ cansado hoje", "está", Confidence::Strong),
        ("ela __ em casa agora", "está", Confidence::Strong),
        ("isso __ certo mesmo", "está", Confidence::Strong),
        ("em __ semana viajo", "esta", Confidence::Strong),
        ("com __ camisa azul saí", "esta", Confidence::Strong),
        ("__ vem amanhã cedo", "esta", Confidence::Weak),
        ("para __ casa vou agora", "esta", Confidence::Strong),
        // tem / têm
        ("eles __ razão nisso tudo", "têm", Confidence::Strong),
        ("vocês __ tempo hoje mesmo", "têm", Confidence::Strong),
        ("os meninos __ fome agora", "têm", Confidence::Weak),
        ("ele __ razão nisso tudo", "tem", Confidence::Strong),
        ("ela __ um carro novo", "tem", Confidence::Strong),
        ("__ uma festa hoje à noite", "tem", Confidence::Weak),
        // vem / vêm
        ("eles __ amanhã bem cedo", "vêm", Confidence::Strong),
        ("elas __ ao parque agora", "vêm", Confidence::Strong),
        ("os meninos __ brincar aqui", "vêm", Confidence::Weak),
        ("ele __ amanhã bem cedo", "vem", Confidence::Strong),
        ("ela __ ao parque agora", "vem", Confidence::Strong),
        ("__ amanhã cedo sem falta", "vem", Confidence::Weak),
        ("você __ aqui sempre conosco", "vem", Confidence::Strong),
        // mal / mau
        ("ele costuma falar __ dos outros", "mal", Confidence::Strong),
        ("o __ humor dele passou", "mau", Confidence::Strong),
        ("um __ cheiro ruim aqui", "mau", Confidence::Strong),
        ("ele se sente muito __ hoje", "mal", Confidence::Weak),
        ("estou __ hoje, obrigado", "mal", Confidence::Weak),
        ("ele está tão __ hoje", "mal", Confidence::Weak),
        ("meu __ humor mudou hoje", "mau", Confidence::Strong),
        // por family
        ("quero saber o __ da demora", "porquê", Confidence::Strong),
        ("você ligou __?", "por quê", Confidence::Strong),
        ("não sei __ ele atrasou", "por que", Confidence::Strong),
        (
            "a razão __ ele saiu continua",
            "por que",
            Confidence::Strong,
        ),
        (
            "o atraso foi __ ele saiu cedo",
            "porque",
            Confidence::Strong,
        ),
        (
            "__ ele saiu cedo, chegamos tarde",
            "porque",
            Confidence::Weak,
        ),
        ("passou __ o portão agora", "por", Confidence::Strong),
        (
            "o motivo __ ele saiu importa",
            "por que",
            Confidence::Strong,
        ),
        // concerto / conserto
        (
            "a música do __ foi bonita ontem",
            "concerto",
            Confidence::Weak,
        ),
        (
            "a orquestra, no __ de ontem, tocou bem",
            "concerto",
            Confidence::Weak,
        ),
        ("o show __ começou bem cedo", "concerto", Confidence::Weak),
        (
            "o preço do __ ficou alto demais",
            "conserto",
            Confidence::Weak,
        ),
        (
            "o orçamento do __ foi aprovado ontem",
            "conserto",
            Confidence::Weak,
        ),
        (
            "no show, o __ foi cancelado ontem",
            "concerto",
            Confidence::Weak,
        ),
        // sessão / seção
        (
            "no cinema, a __ das duas começou",
            "sessão",
            Confidence::Weak,
        ),
        ("no filme, a __ das três acabou", "sessão", Confidence::Weak),
        ("cinema __ às duas horas hoje", "sessão", Confidence::Weak),
        (
            "o documento, na __ do relatório, está claro",
            "seção",
            Confidence::Weak,
        ),
        (
            "o relatório, na __ da pasta, está claro",
            "seção",
            Confidence::Weak,
        ),
        (
            "no documento, a __ do índice sumiu",
            "seção",
            Confidence::Weak,
        ),
    ];

    /// Correctly typed words with no signal in context: tier stays None.
    const NO_SIGNAL: &[(&str, &str)] = &[
        ("pão __ queijo e vinho", "e"),
        ("começou __ chover cedo", "a"),
        ("__ casa é grande", "esta"),
        ("o menino __ fome agora", "tem"),
        ("o menino __ amanhã cedo", "vem"),
        ("ele dormiu __ ontem", "mal"),
        ("vou __ casa agora", "por"),
        ("o __ começou às oito", "concerto"),
        ("a __ começou às duas", "sessão"),
    ];

    fn marker_index(template: &str) -> usize {
        template
            .char_indices()
            .find(|(_, c)| *c == '_')
            .map(|(byte, _)| template[..byte].chars().count())
            .expect("the template marks its word")
    }

    #[test]
    fn the_corpus_ranks_the_expected_word_first_for_every_spelling() {
        let mut per_family: HashMap<&str, usize> = HashMap::new();
        let (mut correct, mut total, mut strong_correct, mut strong_total) = (0, 0, 0, 0);
        for &(template, expected, tier) in CORPUS {
            let pair = pair_for_single(expected)
                .filter(|_| !expected.contains(' '))
                .or_else(|| pair_by_id(PAIR_POR));
            let pair = if expected.contains(' ') || matches!(expected, "porque" | "porquê" | "por")
            {
                pair_by_id(PAIR_POR).expect("por family")
            } else {
                pair.expect("the expected word is in a pair")
            };
            *per_family.entry(pair.id).or_default() += 1;
            for spelling in pair.options {
                let sentence = template.replacen("__", spelling, 1);
                let found = at(&sentence, marker_index(template) + 1, &[])
                    .unwrap_or_else(|| panic!("no hit in {sentence:?} for {spelling:?}"));
                let ranked = rank(&found, &[]);
                total += 1;
                if tier == Confidence::Strong {
                    strong_total += 1;
                }
                let top = ranked.first().expect("options rank");
                if top.option == expected {
                    correct += 1;
                    if tier == Confidence::Strong {
                        strong_correct += 1;
                    }
                }
                assert_eq!(top.tier, tier, "{sentence:?} typed {spelling:?}");
                assert_eq!(top.option, expected, "{sentence:?} typed {spelling:?}");
            }
        }
        for pair in PAIRS {
            assert!(
                per_family.get(pair.id).copied().unwrap_or(0) >= 6,
                "{} has too few corpus sentences",
                pair.id
            );
        }
        assert_eq!(strong_correct, strong_total, "every Strong case is right");
        assert!(
            correct * 100 >= total * 90,
            "corpus accuracy {correct}/{total} is below 90%"
        );
    }

    #[test]
    fn no_signal_contexts_rank_at_the_none_tier() {
        for (template, typed) in NO_SIGNAL {
            let sentence = template.replacen("__", typed, 1);
            let found = at(&sentence, marker_index(template) + 1, &[])
                .unwrap_or_else(|| panic!("no hit in {sentence:?}"));
            let top = rank(&found, &[]).into_iter().next().expect("options rank");
            assert_eq!(top.tier, Confidence::None, "{sentence:?}");
            assert_eq!(top.reason, None, "{sentence:?}");
        }
    }

    #[test]
    fn skipped_contexts_produce_no_hit() {
        // (sentence, index of the pair-looking word inside it)
        let cases: &[(&str, usize)] = &[
            ("https://example.com/e bom", 21),
            ("veja e@example.com aqui", 5),
            ("#e bom dia", 1),
            ("/e bom dia", 1),
            ("`e` bom dia", 1),
            ("e2 bom dia", 0),
            ("2e bom dia", 1),
        ];
        for (sentence, index) in cases {
            assert!(at(sentence, *index, &[]).is_none(), "{sentence:?}");
        }
        let fenced = "```\ne bom\n```";
        assert!(at(fenced, 4, &[]).is_none(), "a fence hides its words");
        let mentions = vec!["Ele Silva".to_owned()];
        assert!(
            at("@Ele Silva bom", 1, &mentions).is_none(),
            "a selected mention is skipped whole"
        );
        assert!(marks("#e bom", &[], &[]).is_empty());
    }

    #[test]
    fn finished_words_cover_multiword_and_leave_unfinished_words() {
        let draft = "não sei por que ";
        let found = finished(draft, draft.chars().count(), Some(' ')).expect("por que finished");
        assert_eq!(found.typed_lower, "por que");
        assert_eq!(
            &draft.chars().collect::<Vec<_>>()[found.start..found.end],
            &['p', 'o', 'r', ' ', 'q', 'u', 'e']
        );
        let mid = "por que ele veio";
        let found = finished(mid, 4, Some(' ')).expect("por finished before que");
        assert_eq!(found.typed_lower, "por que");

        let draft = "ele e";
        assert!(finished(draft, draft.chars().count(), Some(' ')).is_none());
        assert!(finished("ele e ", 6, None).is_none());
        assert!(finished("ele e ", 6, Some('x')).is_none());
        assert!(finished("https://example.com/e ", 23, Some(' ')).is_none());
        let pasted = "ele e bom";
        assert!(finished(pasted, pasted.chars().count(), Some('m')).is_none());
    }

    #[test]
    fn case_follows_the_typed_word_and_rejects_mixed_case() {
        assert_eq!(cased("E", "é").as_deref(), Some("É"));
        assert_eq!(cased("e", "é").as_deref(), Some("é"));
        assert_eq!(cased("POR QUE", "por quê").as_deref(), Some("POR QUÊ"));
        assert_eq!(cased("Por que", "por quê").as_deref(), Some("Por quê"));
        assert!(cased("Por Que", "por quê").is_none());
        assert!(!case_acceptable("pOr"));
        assert!(case_acceptable("POR"));
    }

    #[test]
    fn personal_counts_flip_the_ranking_and_name_their_tier() {
        let sentence = "ele e bom";
        let found = at(sentence, 4, &[]).expect("e after ele");
        assert_eq!(
            rank(&found, &[]).first().expect("top").option,
            "é",
            "the rule puts é first"
        );
        let mut stats = Vec::new();
        for at_time in 1..=3 {
            apply_record(&mut stats, PAIR_E, &found.context_hash, "e", false, at_time);
        }
        let flipped = rank(&found, &stats).into_iter().next().expect("top");
        assert_eq!(flipped.option, "e", "three choices in this context flip it");
        assert_eq!(flipped.tier, Confidence::Personal);
        assert_eq!(flipped.reason, Some(Reason::YourUsualChoiceHere));

        // A global-only history with no rule in context is PersonalOnly.
        let sentence = "ele dormiu mal ontem";
        let found = at(sentence, 11, &[]).expect("mal after dormiu");
        let stats = vec![Stat {
            pair: PAIR_MAL.into(),
            context_hash: String::new(),
            option: "mau".into(),
            chosen: 4,
            dismissed: 0,
            updated_at: 1,
        }];
        let top = rank(&found, &stats).into_iter().next().expect("top");
        assert_eq!(top.option, "mau");
        assert_eq!(top.tier, Confidence::PersonalOnly);
    }

    #[test]
    fn the_context_hash_is_16_hex_and_depends_on_the_previous_word() {
        let first = context_hash(PAIR_E, "ele");
        assert_eq!(first.len(), 16);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(first, context_hash(PAIR_E, "ELE"));
        assert_ne!(first, context_hash(PAIR_E, "ela"));
        assert_ne!(first, context_hash(PAIR_A, "ele"));
    }

    #[test]
    fn apply_record_writes_context_and_global_rows_saturating() {
        let mut stats = vec![Stat {
            pair: PAIR_E.into(),
            context_hash: "ctx".into(),
            option: "é".into(),
            chosen: i64::MAX,
            dismissed: 0,
            updated_at: 1,
        }];
        apply_record(&mut stats, PAIR_E, "ctx", "é", false, 2);
        let context = stat_for(&stats, PAIR_E, "ctx", "é").expect("context row");
        assert_eq!(context.chosen, i64::MAX, "saturated, never wrapped");
        let global = stat_for(&stats, PAIR_E, "", "é").expect("global row");
        assert_eq!(global.chosen, 1);
        apply_record(&mut stats, PAIR_E, "ctx", "é", true, 3);
        assert_eq!(stat_for(&stats, PAIR_E, "ctx", "é").unwrap().dismissed, 1);
    }

    #[test]
    fn marks_only_offer_words_whose_top_differs_at_a_tier() {
        let found = marks("ele e bom, fui a", &[], &[]);
        assert_eq!(found.len(), 1, "only e differs; a has no signal");
        assert_eq!(found[0].typed_lower, "e");
        assert!(
            marks("ele é bom", &[], &[]).is_empty(),
            "already the top word"
        );
        assert!(
            marks("pão e queijo", &[], &[]).is_empty(),
            "no signal, no mark"
        );
    }

    #[test]
    fn mixed_case_words_are_never_marked() {
        assert!(
            marks("ele eSta cansado", &[], &[]).is_empty(),
            "no cased option can be offered for mixed case"
        );
        assert!(
            !marks("Ele e bom", &[], &[]).is_empty(),
            "lower and Title case still mark"
        );
    }

    #[test]
    fn marks_stop_at_the_spell_cap() {
        let long = "ele e bom ".repeat(250);
        let found = marks(&long, &[], &[]);
        assert_eq!(found.len(), crate::spell::MAX_MARKS);
    }

    #[test]
    fn a_question_mark_finishes_por_as_por_que_with_accent() {
        let draft = "você ligou por?";
        let found = finished(draft, draft.chars().count(), Some('?')).expect("por finished by ?");
        assert_eq!(found.typed_lower, "por");
        let top = rank(&found, &[]).into_iter().next().expect("options rank");
        assert_eq!(top.option, "por quê");
        assert_eq!(top.tier, Confidence::Strong);
        // Without the question mark a draft-final por suggests nothing.
        let bare = at("você ligou por", 13, &[]).expect("the final por");
        let top = rank(&bare, &[]).into_iter().next().expect("options rank");
        assert_eq!(top.tier, Confidence::None);
    }
}
