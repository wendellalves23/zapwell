//! The composer's `/` commands: the ten the interface offers, how a typed
//! `/` finds them, and what a finished line asks for.
//!
//! Commands are typed, never hidden: the popup only completes the text the
//! person is already writing, and a line is only a command when its first word
//! is one of [`COMMANDS`] or one of their aliases.

use crate::settings::ChatAutoReplyMode;

/// One `/` command the composer offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlashCommand {
    /// The word after `/`, without the slash.
    pub name: &'static str,
    /// How the popup shows the command's shape.
    pub usage: &'static str,
    /// A short description, as the msgid the interface translates.
    pub description: &'static str,
    /// Other words that invoke the same command, without the slash.
    pub aliases: &'static [&'static str],
}

impl SlashCommand {
    /// Whether the command reads text after its name.
    pub fn takes_argument(self) -> bool {
        !matches!(self.name, "audio" | "corrigir" | "responder")
    }
}

/// Every command, in the order the popup lists them.
pub const COMMANDS: [SlashCommand; 10] = [
    SlashCommand {
        name: "pesquisa",
        usage: "/pesquisa <termo>",
        description: "Pesquisar na web",
        aliases: &["busca", "buscar", "search", "web"],
    },
    SlashCommand {
        name: "link",
        usage: "/link <url>",
        description: "Ler um link",
        aliases: &["abrir", "fetch", "ler"],
    },
    SlashCommand {
        name: "resumo",
        usage: "/resumo [N | texto]",
        description: "Resumir a conversa, as últimas N mensagens, ou o texto digitado",
        aliases: &["resumir", "summarize"],
    },
    SlashCommand {
        name: "audio",
        usage: "/audio",
        description: "Transcrever o áudio",
        aliases: &["transcrever", "transcribe", "voz"],
    },
    SlashCommand {
        name: "traduzir",
        usage: "/traduzir <idioma>",
        description: "Traduzir o texto",
        aliases: &["traduza", "traducao", "translate"],
    },
    SlashCommand {
        name: "tom",
        usage: "/tom <tom>",
        description: "Mudar o tom do texto",
        aliases: &["tone"],
    },
    SlashCommand {
        name: "corrigir",
        usage: "/corrigir",
        description: "Corrigir o texto",
        aliases: &["correcao", "corrige", "fix"],
    },
    SlashCommand {
        name: "responder",
        usage: "/responder",
        description: "Sugerir uma resposta",
        aliases: &["reply", "responde", "sugerir"],
    },
    SlashCommand {
        name: "auto",
        usage: "/auto <modo|pausar|retomar>",
        description: "Auto-resposta neste chat",
        aliases: &["automatico", "auto_resposta"],
    },
    SlashCommand {
        name: "persona",
        usage: "/persona [ver|modelo|caminho]",
        description: "Ver a persona",
        aliases: &["personalidade", "pessoa"],
    },
];

/// A `/` being typed at the composer cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashTrigger {
    /// The byte where the `/` starts, as the composer text reports offsets.
    pub start: usize,
    /// The byte where the typed query ends, which is the cursor.
    pub end: usize,
    /// What was typed after the `/`, without the slash.
    pub query: String,
}

/// Whether `c` can appear in a command name someone is typing.
///
/// Rejecting every other character keeps a path (`/usr/bin`), a link
/// (`//host`) and a fraction (`1/2`) from opening the popup.
fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_')
}

/// Finds the `/` command being typed at `cursor_byte`, when the cursor is at
/// the end of it.
///
/// The slash must begin the composer or a line, after whitespace alone, so a
/// link's `//`, a path and a slash mid-sentence never open the popup. The
/// cursor must end the word: a caret placed back inside a finished command
/// leaves it as ordinary text.
pub fn detect_trigger(composer: &str, cursor_byte: usize) -> Option<SlashTrigger> {
    if cursor_byte > composer.len() || !composer.is_char_boundary(cursor_byte) {
        return None;
    }
    let before = &composer[..cursor_byte];
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let line = &before[line_start..];
    let word_start = line.rfind(char::is_whitespace).map_or(0, |at| at + 1);
    // Everything before the word that holds the slash must be indentation.
    if !line[..word_start].chars().all(char::is_whitespace) {
        return None;
    }
    let word = &line[word_start..];
    let query = word.strip_prefix('/')?;
    // The caret sits at the word's end, so a slash inside a longer word
    // (a path, a URL) is never a command being typed.
    if composer[cursor_byte..]
        .chars()
        .next()
        .is_some_and(|c| !c.is_whitespace())
    {
        return None;
    }
    if !query.chars().all(is_name_char) {
        return None;
    }
    Some(SlashTrigger {
        start: line_start + word_start,
        end: cursor_byte,
        query: query.to_owned(),
    })
}

/// The commands `query` still matches, nearest first.
///
/// The query goes through [`crate::util::search_key`], so an accent or a
/// different case never hides a command. Names are listed before a command
/// reached only through one of its aliases.
pub fn filter_commands(query: &str) -> Vec<SlashCommand> {
    let needle = crate::util::search_key(query.trim().trim_start_matches('/'));
    if needle.is_empty() {
        return COMMANDS.to_vec();
    }
    let mut matched: Vec<SlashCommand> = COMMANDS
        .iter()
        .copied()
        .filter(|command| crate::util::search_key(command.name).starts_with(&needle))
        .collect();
    for command in COMMANDS {
        if matched.contains(&command) {
            continue;
        }
        if command
            .aliases
            .iter()
            .any(|alias| crate::util::search_key(alias).starts_with(&needle))
        {
            matched.push(command);
        }
    }
    matched
}

/// The text that replaces the typed `/` when `command` is picked: a trailing
/// space when the command reads an argument, so the person types it next.
pub fn completion_text(command: SlashCommand) -> String {
    if command.takes_argument() {
        format!("/{} ", command.name)
    } else {
        format!("/{}", command.name)
    }
}

/// What a `/persona` line asks the interface to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonaTarget {
    /// The persona in force, which an argument-less `/persona` means too.
    Current,
    /// The document's model, ready to copy.
    Template,
    /// The file the persona is read from.
    Path,
}

/// What a subcommand of `/auto` or `/persona` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subcommand {
    /// `/auto` with no mode, or `status`: the chat's current rule.
    AutoStatus,
    /// `/auto off`, `/auto draft` or `/auto auto_send`.
    AutoMode(ChatAutoReplyMode),
    /// `/auto pausar` or `/auto retomar`: the account-wide switch.
    AutoPaused(bool),
    /// `/persona`, `/persona modelo` or `/persona caminho`.
    Persona(PersonaTarget),
}

/// Reads a bare `/auto` argument as a subcommand, or `None` when it names
/// nothing the command offers.
fn parse_auto(argument: &str) -> Option<Subcommand> {
    let Some(word) = argument.split_whitespace().next() else {
        return Some(Subcommand::AutoStatus);
    };
    match crate::util::search_key(word).as_str() {
        "status" | "estado" => Some(Subcommand::AutoStatus),
        "off" | "desligar" | "desligada" | "parar" => {
            Some(Subcommand::AutoMode(ChatAutoReplyMode::Off))
        }
        "draft" | "rascunho" => Some(Subcommand::AutoMode(ChatAutoReplyMode::Draft)),
        "auto_send" | "autosend" | "send" | "enviar" => {
            Some(Subcommand::AutoMode(ChatAutoReplyMode::AutoSend))
        }
        "pause" | "pausar" | "pausa" => Some(Subcommand::AutoPaused(true)),
        "resume" | "retomar" | "continuar" => Some(Subcommand::AutoPaused(false)),
        _ => None,
    }
}

/// Reads a bare `/persona` argument as a subcommand, or `None` when it names
/// nothing the command offers.
fn parse_persona(argument: &str) -> Option<Subcommand> {
    let Some(word) = argument.split_whitespace().next() else {
        return Some(Subcommand::Persona(PersonaTarget::Current));
    };
    let target = match crate::util::search_key(word).as_str() {
        "ver" | "status" | "estado" | "show" | "atual" => PersonaTarget::Current,
        "modelo" | "template" | "exemplo" => PersonaTarget::Template,
        "caminho" | "path" | "arquivo" => PersonaTarget::Path,
        _ => return None,
    };
    Some(Subcommand::Persona(target))
}

/// One command a whole line asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    /// The command named, by its canonical name.
    pub command: SlashCommand,
    /// The text after the command's name, trimmed; empty when none was typed.
    pub argument: String,
    /// The typed subcommand, for the commands that have one.
    pub subcommand: Option<Subcommand>,
}

/// Reads `text` as one of the commands, or `None` when it is ordinary text or
/// names nothing the composer offers.
///
/// `/auto` and `/persona` keep their subcommand in [`Invocation::subcommand`];
/// an argument that names no subcommand leaves that field `None`, so the
/// interface can show the command's usage instead of hiding the line.
pub fn parse_invocation(text: &str) -> Option<Invocation> {
    let text = text.trim();
    let rest = text.strip_prefix('/')?;
    let (name, argument) = match rest.split_once(char::is_whitespace) {
        Some((name, argument)) => (name, argument.trim()),
        None => (rest, ""),
    };
    let command = COMMANDS
        .iter()
        .copied()
        .find(|command| command.name == name || command.aliases.contains(&name))?;
    let subcommand = match command.name {
        "auto" => parse_auto(argument),
        "persona" => parse_persona(argument),
        _ => None,
    };
    Some(Invocation {
        command,
        argument: argument.to_owned(),
        subcommand,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(query: &str) -> Vec<&'static str> {
        filter_commands(query)
            .iter()
            .map(|command| command.name)
            .collect()
    }

    #[test]
    fn the_popup_offers_every_command_in_order() {
        assert_eq!(
            COMMANDS
                .iter()
                .map(|command| command.name)
                .collect::<Vec<_>>(),
            [
                "pesquisa",
                "link",
                "resumo",
                "audio",
                "traduzir",
                "tom",
                "corrigir",
                "responder",
                "auto",
                "persona",
            ]
        );
        assert_eq!(names(""), names("/"));
        assert_eq!(names("").len(), 10);
    }

    #[test]
    fn every_alias_names_a_command_and_never_shadows_one() {
        for command in COMMANDS {
            for alias in command.aliases {
                assert!(
                    !COMMANDS.iter().any(|other| other.name == *alias),
                    "alias {alias} shadows a command name"
                );
                let resolved = parse_invocation(&format!("/{alias}")).unwrap();
                assert_eq!(resolved.command.name, command.name);
            }
        }
        let mut seen = std::collections::HashSet::new();
        for command in COMMANDS {
            for alias in command.aliases {
                assert!(seen.insert(*alias), "alias {alias} is listed twice");
            }
        }
    }

    #[test]
    fn a_slash_at_the_start_of_a_word_opens_the_popup() {
        let trigger = detect_trigger("/pes", 4).unwrap();
        assert_eq!(trigger.start, 0);
        assert_eq!(trigger.end, 4);
        assert_eq!(trigger.query, "pes");

        let trigger = detect_trigger("/", 1).unwrap();
        assert_eq!(trigger.start, 0);
        assert_eq!(trigger.query, "");

        // The start of a line after whitespace alone, on every newline style.
        let trigger = detect_trigger("oi\n/tra", 7).unwrap();
        assert_eq!(trigger.start, 3);
        assert_eq!(trigger.query, "tra");
        let trigger = detect_trigger("oi\r\n  /tra", 10).unwrap();
        assert_eq!(trigger.start, 6);
        assert_eq!(trigger.query, "tra");
        let trigger = detect_trigger("\t/tra", 5).unwrap();
        assert_eq!(trigger.start, 1);
        assert_eq!(trigger.query, "tra");
    }

    #[test]
    fn urls_paths_and_mid_sentence_slashes_do_not_open_the_popup() {
        for (text, cursor) in [
            ("https://exemplo.com", 8),
            ("https://exemplo.com", 19),
            ("veja https://exemplo.com", 24),
            ("//host/share", 12),
            ("/usr/bin", 8),
            ("/etc/hosts", 10),
            ("  /usr/local", 13),
            ("/a/b", 4),
            ("1/2", 3),
            ("/arquivo.txt", 12),
            ("oi /pes", 7),
            ("/pesquisa clima", 15),
            ("/pes ", 5),
            ("", 0),
            ("   ", 3),
        ] {
            assert_eq!(detect_trigger(text, cursor), None, "{text:?} @ {cursor}");
        }
    }

    #[test]
    fn the_caret_must_end_the_command_word() {
        // A caret placed back inside a word leaves it as ordinary text.
        assert_eq!(detect_trigger("/pesquisa", 4), None);
        assert_eq!(detect_trigger("/pesquisa", 6), None);
        // Beyond the text is never a command, and neither is a split character.
        assert_eq!(detect_trigger("/pes", 5), None);
        assert_eq!(detect_trigger("olá", 3), None);
        assert_eq!(detect_trigger("ção", 4), None);
        // The end of the word still is.
        assert_eq!(detect_trigger("/pesquisa", 9).unwrap().query, "pesquisa");
    }

    #[test]
    fn unicode_before_the_slash_keeps_byte_offsets_correct() {
        let text = "olá, tudo bem?\n/pes";
        let start = text.find('/').unwrap();
        let trigger = detect_trigger(text, text.len()).unwrap();
        assert_eq!(trigger.start, start);
        assert_eq!(trigger.end, text.len());
        assert_eq!(trigger.query, "pes");

        let text = "ação\n  /traduzír";
        let trigger = detect_trigger(text, text.len()).unwrap();
        assert_eq!(trigger.query, "traduzír");
        assert_eq!(trigger.start, text.find('/').unwrap());
    }

    #[test]
    fn the_popup_narrows_to_prefixes_and_ignores_accents_and_case() {
        assert_eq!(names("pesq"), ["pesquisa"]);
        assert_eq!(names("/TRADU"), ["traduzir"]);
        assert_eq!(names("pe"), ["pesquisa", "persona"]);
        assert_eq!(names("áudio"), ["audio"]);
        assert_eq!(names("  audio  "), ["audio"]);
        assert_eq!(names("zzz"), Vec::<&str>::new());
    }

    #[test]
    fn an_alias_finds_its_command_after_the_names_that_match() {
        assert_eq!(names("busca"), ["pesquisa"]);
        assert_eq!(names("bus"), ["pesquisa"]);
        assert_eq!(names("ler"), ["link"]);
        assert_eq!(names("traduza"), ["traduzir"]);
        assert_eq!(names("transcreve"), ["audio"]);
        assert_eq!(names("pessoa"), ["persona"]);
    }

    #[test]
    fn every_command_completes_with_room_for_its_argument() {
        for command in COMMANDS {
            let completion = completion_text(command);
            assert!(completion.starts_with('/'));
            assert_eq!(completion.trim_end(), format!("/{}", command.name));
            if command.takes_argument() {
                assert!(completion.ends_with(' '), "{}", command.name);
            } else {
                assert!(!completion.ends_with(' '), "{}", command.name);
            }
            let reparsed = parse_invocation(completion.trim());
            assert_eq!(reparsed.unwrap().command, command);
        }
        assert_eq!(completion_text(COMMANDS[0]), "/pesquisa ");
        assert_eq!(completion_text(COMMANDS[3]), "/audio");
        assert_eq!(completion_text(COMMANDS[6]), "/corrigir");
        assert_eq!(completion_text(COMMANDS[9]), "/persona ");
    }

    #[test]
    fn only_audio_correction_and_reply_take_no_argument() {
        let argumentless = COMMANDS
            .iter()
            .filter(|command| !command.takes_argument())
            .map(|command| command.name)
            .collect::<Vec<_>>();
        assert_eq!(argumentless, ["audio", "corrigir", "responder"]);
    }

    #[test]
    fn every_command_parses_with_its_argument() {
        let cases = [
            ("/pesquisa clima hoje", "pesquisa", "clima hoje"),
            ("/link https://e.com/a", "link", "https://e.com/a"),
            ("/resumo 20", "resumo", "20"),
            ("/resumo um texto", "resumo", "um texto"),
            ("/audio", "audio", ""),
            ("/traduzir inglês", "traduzir", "inglês"),
            ("/tom profissional", "tom", "profissional"),
            ("/corrigir", "corrigir", ""),
            ("/responder", "responder", ""),
            ("/auto", "auto", ""),
            ("/persona", "persona", ""),
        ];
        for (text, name, argument) in cases {
            let invocation = parse_invocation(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(invocation.command.name, name);
            assert_eq!(invocation.argument, argument);
        }
        let invocation = parse_invocation("/traduzir  inglês ").unwrap();
        assert_eq!(invocation.command.name, "traduzir");
        assert_eq!(invocation.argument, "inglês");
    }

    #[test]
    fn aliases_parse_as_their_command() {
        let cases = [
            ("/busca clima", "pesquisa"),
            ("/web clima", "pesquisa"),
            ("/ler https://e.com", "link"),
            ("/resumir", "resumo"),
            ("/transcrever", "audio"),
            ("/translate espanhol", "traduzir"),
            ("/tone calmo", "tom"),
            ("/corrige", "corrigir"),
            ("/reply", "responder"),
            ("/automatico rascunho", "auto"),
            ("/personalidade", "persona"),
        ];
        for (text, name) in cases {
            assert_eq!(
                parse_invocation(text)
                    .unwrap_or_else(|| panic!("{text}"))
                    .command
                    .name,
                name
            );
        }
    }

    #[test]
    fn unknown_commands_are_ordinary_text() {
        for text in [
            "",
            "oi",
            "/",
            "/ ",
            "/outro",
            "/desconhecido",
            "/Pesquisa",
            "/a/b",
            "texto /pesquisa",
            "/pesquisa/extra",
        ] {
            assert_eq!(parse_invocation(text), None, "{text:?}");
        }
        // A command first word still parses when the rest is not one of its
        // subcommands; the interface shows its usage.
        assert!(parse_invocation("/link https://e.com/x").is_some());
    }

    #[test]
    fn auto_reads_its_modes_pause_and_status() {
        let subcommand = |text: &str| parse_invocation(text).unwrap().subcommand;

        assert_eq!(subcommand("/auto"), Some(Subcommand::AutoStatus));
        assert_eq!(subcommand("/auto status"), Some(Subcommand::AutoStatus));
        assert_eq!(
            subcommand("/auto off"),
            Some(Subcommand::AutoMode(ChatAutoReplyMode::Off))
        );
        assert_eq!(
            subcommand("/auto desligada"),
            Some(Subcommand::AutoMode(ChatAutoReplyMode::Off))
        );
        assert_eq!(
            subcommand("/auto draft"),
            Some(Subcommand::AutoMode(ChatAutoReplyMode::Draft))
        );
        assert_eq!(
            subcommand("/auto rascunho"),
            Some(Subcommand::AutoMode(ChatAutoReplyMode::Draft))
        );
        assert_eq!(
            subcommand("/auto auto_send"),
            Some(Subcommand::AutoMode(ChatAutoReplyMode::AutoSend))
        );
        assert_eq!(
            subcommand("/auto enviar"),
            Some(Subcommand::AutoMode(ChatAutoReplyMode::AutoSend))
        );
        assert_eq!(
            subcommand("/auto pausar"),
            Some(Subcommand::AutoPaused(true))
        );
        assert_eq!(
            subcommand("/auto PAUSA"),
            Some(Subcommand::AutoPaused(true))
        );
        assert_eq!(
            subcommand("/auto retomar"),
            Some(Subcommand::AutoPaused(false))
        );
        assert_eq!(
            subcommand("/auto continuar"),
            Some(Subcommand::AutoPaused(false))
        );
        assert_eq!(subcommand("/auto talvez"), None);
        assert_eq!(subcommand("/busca auto rascunho"), None);
    }

    #[test]
    fn persona_reads_its_views() {
        let subcommand = |text: &str| parse_invocation(text).unwrap();

        assert_eq!(
            subcommand("/persona").subcommand,
            Some(Subcommand::Persona(PersonaTarget::Current))
        );
        assert_eq!(
            subcommand("/persona ver").subcommand,
            Some(Subcommand::Persona(PersonaTarget::Current))
        );
        assert_eq!(
            subcommand("/persona status").subcommand,
            Some(Subcommand::Persona(PersonaTarget::Current))
        );
        assert_eq!(
            subcommand("/persona estado").subcommand,
            Some(Subcommand::Persona(PersonaTarget::Current))
        );
        assert_eq!(
            subcommand("/persona modelo").subcommand,
            Some(Subcommand::Persona(PersonaTarget::Template))
        );
        assert_eq!(
            subcommand("/persona template").subcommand,
            Some(Subcommand::Persona(PersonaTarget::Template))
        );
        assert_eq!(
            subcommand("/persona caminho").subcommand,
            Some(Subcommand::Persona(PersonaTarget::Path))
        );
        assert_eq!(subcommand("/persona tudo").subcommand, None);
        assert_eq!(subcommand("/persona tudo").argument, "tudo");
    }

    #[test]
    fn commands_without_subcommands_never_carry_one() {
        for text in [
            "/pesquisa /auto",
            "/link https://e.com",
            "/resumo 10",
            "/audio",
            "/traduzir inglês",
            "/tom calmo",
            "/corrigir rascunho",
            "/responder ver",
        ] {
            assert_eq!(parse_invocation(text).unwrap().subcommand, None, "{text}");
        }
    }

    #[test]
    fn usage_and_description_name_the_command() {
        for command in COMMANDS {
            assert!(command.usage.starts_with('/'));
            assert!(command.usage.contains(command.name));
            assert!(!command.description.is_empty());
            for alias in command.aliases {
                assert!(!alias.starts_with('/'));
                assert!(!alias.is_empty());
            }
        }
    }
}
