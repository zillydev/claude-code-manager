//! What a fake driver plays for one session: how its CLI starts, and the reply each turn streams. A script names beats,
//! not events: the driver turns them into the `ChatEvent`s and file lines its provider's real driver and store produce.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{Applied, SlashCommand, TurnFailure};
use ccm_domain::backend::request::RequestCard;

/// How a provider's scripted CLI answers a probe of what it offers (`DriverFactory::probe`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FakeProbe {
    /// At once: Claude all it says at a start, Agy its models alone (as `agy models` lists them).
    #[default]
    Answer,
    /// It cannot say, for this reason.
    Fail(String),
    /// Not until a test's `BackendHooks::answer_probe` or `fail_probe`.
    Hold,
}

/// One session's scripted CLI.
#[derive(Clone, Debug, PartialEq)]
pub struct DriverScript {
    pub provider: Provider,
    /// What `ChatInfo.version` reports; an Agy older than 1.5.0 refuses a steer.
    pub version: String,
    pub start: Start,
    /// The settings it starts on; a `DriverSpec`'s own win. Claude offers ultracode, off; Agy none.
    pub settings: Applied,
    /// One reply per turn, oldest first, shared by every host of the session; past the last, a turn echoes its prompt.
    pub replies: Vec<Reply>,
    /// Agy's `session/new` names a conversation it starts afresh: a session `NewSession` minted is renamed (its
    /// `ChatInfo.session` differs), and its file is written under the new id.
    pub rekeys: bool,
    /// The slash commands its `ChatInfo` lists in place of the provider's usual few.
    pub commands: Vec<SlashCommand>,
}

impl DriverScript {
    /// Claude Code 2.1.332 playing `replies`.
    pub fn claude(replies: Vec<Reply>) -> DriverScript {
        DriverScript {
            provider: Provider::Claude,
            version: "2.1.332".to_owned(),
            start: Start::Live,
            settings: Applied {
                model: Some("claude-opus-4-5".to_owned()),
                effort: Some("high".to_owned()),
                mode: Some("default".to_owned()),
                ultracode: Some(false),
            },
            replies,
            rekeys: false,
            commands: Vec::new(),
        }
    }

    /// agy 1.5.22 (it steers) playing `replies`.
    pub fn agy(replies: Vec<Reply>) -> DriverScript {
        DriverScript {
            provider: Provider::Agy,
            version: "1.5.22".to_owned(),
            start: Start::Live,
            settings: Applied {
                model: Some("gemini-3-pro-high".to_owned()),
                effort: Some("high".to_owned()),
                mode: Some("default".to_owned()),
                ultracode: None,
            },
            replies,
            rekeys: false,
            commands: Vec::new(),
        }
    }

    /// The echo-only script a session with none plays.
    pub fn echo(provider: Provider) -> DriverScript {
        match provider {
            Provider::Claude => DriverScript::claude(Vec::new()),
            Provider::Agy => DriverScript::agy(Vec::new()),
        }
    }

    pub fn starting(self, start: Start) -> DriverScript {
        DriverScript { start, ..self }
    }

    /// This script with `version` (an Agy older than 1.5.0 holds mid-turn prompts client-side).
    pub fn at_version(self, version: &str) -> DriverScript {
        DriverScript { version: version.to_owned(), ..self }
    }

    pub fn rekeying(self) -> DriverScript {
        DriverScript { rekeys: true, ..self }
    }

    /// This script listing `commands` (name, description, argument hint) as its slash commands: the CLI's own (a
    /// `initialize` list's builtins), so a session never hosted is offered them from the provider's cached list.
    pub fn with_commands(self, commands: &[(&str, &str, Option<&str>)]) -> DriverScript {
        let commands = commands
            .iter()
            .map(|(name, description, hint)| SlashCommand {
                name: (*name).to_owned(),
                description: (*description).to_owned(),
                argument_hint: hint.map(str::to_owned),
                aliases: Vec::new(),
                builtin: true,
            })
            .collect();
        DriverScript { commands, ..self }
    }
}

/// How the CLI starts.
#[derive(Clone, Debug, PartialEq)]
pub enum Start {
    Live,
    /// `DriverFactory::start` fails with `DriverError::Spawn` and this text.
    SpawnError(String),
    /// The CLI exits before it is live; Agy reports a `session_start` failure first.
    ExitAtStart {
        code: Option<i32>,
        stderr_tail: Vec<String>,
    },
}

/// One turn's reply.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub beats: Vec<Beat>,
}

impl Reply {
    pub fn new(beats: Vec<Beat>) -> Reply {
        Reply { beats }
    }

    /// The reply a turn with no scripted one gets.
    pub fn echo(prompt: &str) -> Reply {
        Reply::new(vec![Beat::text(&format!("Echo: {prompt}"))])
    }
}

/// One step of a reply, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Beat {
    /// A thinking block streamed as these deltas.
    Thinking(Vec<String>),
    /// A text block streamed as these deltas.
    Text(Vec<String>),
    /// A tool call and its result. Claude ends the API message with it, so the next block starts a new one.
    Tool { name: String, input_json: String, output: String, is_error: bool },
    /// The next block starts a new API message.
    NewMessage,
    /// Claude takes every waiting prompt into the running turn, one `queued_command` line each.
    TakeQueued,
    /// The CLI asks and parks (`hooks::ASK`) until the card is answered, cancelled or the turn stopped.
    Ask(RequestCard),
    /// A named point a test can hold (`FakeHooks::hold`).
    Point(String),
    /// The turn fails; later beats never play.
    Fail(TurnFailure),
    /// The CLI dies mid-turn.
    Crash { code: Option<i32>, stderr_tail: Vec<String> },
    /// The prompt is a local slash command that prints `output` with no model turn (Claude). Only as a reply's first beat.
    Command { output: String },
    /// Agy work that outlives the turn (a background command, a subagent): played after the turn settles and ended on
    /// a `usage_update`.
    Detached(Vec<Beat>),
    /// The API call failed and is retried after `delay_ms`, as Claude's `api_retry` reports it; `cause` is `server`,
    /// `rate_limited`, `unreachable` or `other`.
    Retry { attempt: u32, max: u32, delay_ms: i64, cause: String },
    /// The model is thinking, with this many tokens so far (Claude's `thinking_tokens`).
    Tokens(u64),
}

impl Beat {
    pub fn text(text: &str) -> Beat {
        Beat::Text(chunks(text))
    }

    pub fn thinking(text: &str) -> Beat {
        Beat::Thinking(chunks(text))
    }

    pub fn tool(name: &str, input_json: &str, output: &str) -> Beat {
        Beat::Tool { name: name.to_owned(), input_json: input_json.to_owned(), output: output.to_owned(), is_error: false }
    }

    pub fn point(name: &str) -> Beat {
        Beat::Point(name.to_owned())
    }
}

/// How many words a delta carries.
const WORDS_PER_DELTA: usize = 4;

/// `text` as stream deltas of a few words each; they join back to exactly `text` (none for an empty one).
pub fn chunks(text: &str) -> Vec<String> {
    let words: Vec<&str> = text.split_inclusive(' ').collect();
    words.chunks(WORDS_PER_DELTA).map(|c| c.concat()).collect()
}
