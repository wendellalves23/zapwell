//! The conversation's character budget.
//!
//! The archive hands a reply draft its newest messages first; this keeps only
//! the newest of those whose final prompt lines fit whole inside the reader's
//! budget. The cost is measured after escaping, because a message of `<` or
//! `&` occupies several times its own length once the direct prompt escapes
//! it. A message is never cut mid-line unless it is the newest one and it
//! alone overflows: then the direct prompt cuts its final escaped line to the
//! budget, so a draft still reads the latest turn instead of nothing.

use crate::ai::AiContextMessage;
use crate::settings::{AI_CONTEXT_CHARS_MAX, AI_CONTEXT_CHARS_MIN};

/// The opening and closing tags of the conversation block.
pub const CONVERSATION_OPEN: &str = "<conversa>\n";
pub const CONVERSATION_CLOSE: &str = "</conversa>";
/// The most characters one message body contributes before escaping.
pub const MAX_MESSAGE_CHARS: usize = 4_000;

/// What one fitting pass kept, dropped, and cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContextFit {
    /// The characters the kept conversation block holds, after any cut.
    pub chars: usize,
    /// The messages let go from the start of the list.
    pub dropped: usize,
    /// Whether the newest message alone overflowed and its line was cut.
    pub truncated: bool,
}

/// The configured character budget, kept inside the bounds Settings offers.
pub fn budget(chars: u32) -> usize {
    usize::try_from(chars.clamp(AI_CONTEXT_CHARS_MIN, AI_CONTEXT_CHARS_MAX))
        .unwrap_or(AI_CONTEXT_CHARS_MIN as usize)
}

/// The characters `text` occupies once its markup characters are escaped as
/// the direct prompt escapes them.
pub fn escaped_chars(text: &str) -> usize {
    text.chars()
        .map(|character| match character {
            '&' => 5,
            '<' | '>' => 4,
            _ => 1,
        })
        .sum()
}

/// The header line of the conversation block, escaped and with the chat name
/// bounded as the prompt writes it.
pub fn conversation_header(chat_name: Option<&str>) -> String {
    match chat_name {
        Some(name) => format!(
            "Conversa: {}\n",
            escape_untrusted(&truncate_chars(name, 120))
        ),
        None => "Conversa do WhatsApp\n".to_owned(),
    }
}

/// The characters the block's tags and header occupy.
pub fn conversation_overhead(chat_name: Option<&str>) -> usize {
    CONVERSATION_OPEN.chars().count()
        + conversation_header(chat_name).chars().count()
        + CONVERSATION_CLOSE.chars().count()
}

/// One conversation line as the direct prompt writes it: the time and sender
/// prefix, the body cleaned and escaped, and its line breaks indented.
pub fn message_line(message: &AiContextMessage) -> String {
    let sender = if message.from_me {
        "Você".to_owned()
    } else {
        let sender = message.sender.trim();
        if sender.is_empty() {
            "Contato".to_owned()
        } else {
            escape_untrusted(&truncate_chars(sender, 80))
        }
    };
    let body = clean_text(&message.body, MAX_MESSAGE_CHARS);
    let body = body.replace('\n', "\n  ");
    format!("[{}] {sender}: {body}", clock(message.timestamp))
}

/// The characters one message occupies in the final block, its newline
/// included.
pub fn message_cost(message: &AiContextMessage) -> usize {
    message_line(message).chars().count() + 1
}

/// Escapes text that must never be read as markup outside its own tags.
pub(crate) fn escape_untrusted(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `text` cut to at most `limit` characters, the cut marked with an ellipsis.
pub(crate) fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    if limit == 0 {
        return String::new();
    }
    let mut clipped: String = text.chars().take(limit - 1).collect();
    clipped.push('…');
    clipped
}

/// Prompt text normalized and escaped: line endings and controls made safe,
/// markup escaped, and cut at `limit` characters before escaping.
pub(crate) fn clean_text(text: &str, limit: usize) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text: String = text
        .chars()
        .map(|character| {
            if character == '\n' || character == '\t' {
                character
            } else if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    escape_untrusted(&truncate_chars(&text, limit))
}

/// The local clock time a message was sent at, as a prompt line prefix.
fn clock(timestamp: i64) -> String {
    jiff::Timestamp::from_second(timestamp)
        .ok()
        .map(|at| {
            at.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// How many messages from the newest end of `lengths` fit whole inside
/// `budget`, and whether the newest one alone had to be cut.
///
/// `lengths` is oldest first. A budget of zero keeps nothing; a positive
/// budget on a non-empty list keeps at least the newest message.
pub fn newest_fit(lengths: &[usize], budget: usize) -> (usize, bool) {
    if budget == 0 || lengths.is_empty() {
        return (0, false);
    }
    let newest = lengths[lengths.len() - 1];
    if newest > budget {
        return (1, true);
    }
    let mut chars = 0usize;
    let mut kept = 0usize;
    for length in lengths.iter().rev() {
        if chars + length > budget {
            break;
        }
        chars += length;
        kept += 1;
    }
    (kept, false)
}

/// How many of `messages` (oldest first) fit the final conversation block
/// inside `budget`, and whether the newest one alone overflows.
pub fn conversation_fit(
    messages: &[AiContextMessage],
    chat_name: Option<&str>,
    budget: usize,
) -> (usize, bool) {
    let costs: Vec<usize> = messages.iter().map(message_cost).collect();
    newest_fit(
        &costs,
        budget.saturating_sub(conversation_overhead(chat_name)),
    )
}

/// Drops the oldest messages whose final lines do not fit `budget`, keeping
/// the newest that do. The newest is kept even when it alone overflows; the
/// direct prompt cuts its escaped line.
pub fn fit_conversation(
    messages: &mut Vec<AiContextMessage>,
    chat_name: Option<&str>,
    budget: usize,
) -> ContextFit {
    let (kept, truncated) = conversation_fit(messages, chat_name, budget);
    let dropped = messages.len() - kept;
    if dropped > 0 {
        messages.drain(..dropped);
    }
    let chars = messages.iter().map(message_cost).sum::<usize>() + conversation_overhead(chat_name);
    ContextFit {
        chars,
        dropped,
        truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(body: &str) -> AiContextMessage {
        AiContextMessage {
            sender: "Fulano".into(),
            from_me: false,
            timestamp: 0,
            body: body.into(),
        }
    }

    fn bodies(messages: &[AiContextMessage]) -> Vec<&str> {
        messages
            .iter()
            .map(|message| message.body.as_str())
            .collect()
    }

    #[test]
    fn budget_keeps_the_settings_bounds() {
        assert_eq!(budget(0), AI_CONTEXT_CHARS_MIN as usize);
        assert_eq!(budget(499), AI_CONTEXT_CHARS_MIN as usize);
        assert_eq!(budget(8_000), 8_000);
        assert_eq!(budget(40_001), AI_CONTEXT_CHARS_MAX as usize);
    }

    #[test]
    fn escaped_chars_counts_the_expanded_markup() {
        assert_eq!(escaped_chars("abc"), 3);
        assert_eq!(escaped_chars("<<<"), 12);
        assert_eq!(escaped_chars("&&"), 10);
        assert_eq!(escaped_chars("<&>"), 13);
        // Escaping here and in the prompt use the same rules.
        assert_eq!(escaped_chars("<"), escape_untrusted("<").chars().count());
    }

    #[test]
    fn message_cost_measures_the_final_escaped_line() {
        let plain = message("oi");
        assert_eq!(
            message_cost(&plain),
            message_line(&plain).chars().count() + 1
        );
        let expanded = message(&"<".repeat(10));
        assert_eq!(
            message_cost(&expanded),
            message_line(&expanded).chars().count() + 1
        );
        assert!(message_cost(&expanded) > message_cost(&message(&"x".repeat(10))));
    }

    #[test]
    fn newest_fit_keeps_the_newest_messages_that_fit_whole() {
        assert_eq!(newest_fit(&[5, 5, 5], 10), (2, false));
        assert_eq!(newest_fit(&[5, 5, 5], 15), (3, false));
        assert_eq!(newest_fit(&[5, 5, 5], 100), (3, false));
        assert_eq!(newest_fit(&[5, 5, 5], 0), (0, false));
        assert_eq!(newest_fit(&[], 100), (0, false));
        assert_eq!(newest_fit(&[5, 20], 10), (1, true));
    }

    #[test]
    fn fit_conversation_drops_old_messages_and_keeps_newest_first() {
        let mut messages = vec![message("antiga"), message("meio"), message("nova")];
        let costs: Vec<usize> = messages.iter().map(message_cost).collect();
        let budget = conversation_overhead(None) + costs[2] + costs[1];
        let fit = fit_conversation(&mut messages, None, budget);
        assert_eq!(bodies(&messages), ["meio", "nova"]);
        assert_eq!(fit.dropped, 1);
        assert!(!fit.truncated);
    }

    #[test]
    fn a_budget_of_zero_empties_the_list() {
        let mut messages = vec![message("uma"), message("duas")];
        let fit = fit_conversation(&mut messages, None, 0);
        assert!(messages.is_empty());
        assert_eq!(fit.dropped, 2);
    }

    #[test]
    fn an_oversized_newest_is_kept_and_marked_for_cutting() {
        let mut messages = vec![message("antiga"), message(&"<".repeat(2_000))];
        let fit = fit_conversation(&mut messages, None, 500);
        assert_eq!(messages.len(), 1);
        assert!(fit.truncated);
        assert_eq!(fit.dropped, 1);
    }
}
