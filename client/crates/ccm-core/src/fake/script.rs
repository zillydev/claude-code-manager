//! What a fake driver plays for one session: how its CLI starts, and the reply each turn streams. A script names beats,
//! not events: the driver turns them into the `ChatEvent`s and file lines its provider's real driver and store produce.

use ccm_domain::Provider;
use ccm_domain::backend::chat::TurnFailure;
use ccm_domain::backend::request::RequestCard;

/// One session's scripted CLI.
#[derive(Clone, Debug, PartialEq)]
pub struct DriverScript {
    pub provider: Provider,
    /// What `ChatInfo.version` reports; an Agy older than 1.5.0 refuses a steer.
    pub version: String,
    pub start: Start,
    /// The model, effort and mode it starts on; a `DriverSpec`'s own win.
    pub settings: (Option<String>, Option<String>, Option<String>),
    /// One reply per turn, oldest first, shared by every host of the session; past the last, a turn echoes its prompt.
    pub replies: Vec<Reply>,
}

impl DriverScript {
    /// Claude Code 2.1.332 playing `replies`.
    pub fn claude(replies: Vec<Reply>) -> DriverScript {
        DriverScript {
            provider: Provider::Claude,
            version: "2.1.332".to_owned(),
            start: Start::Live,
            settings: (Some("claude-opus-4-5".to_owned()), Some("high".to_owned()), Some("default".to_owned())),
            replies,
        }
    }

    /// agy 1.5.22 (it steers) playing `replies`.
    pub fn agy(replies: Vec<Reply>) -> DriverScript {
        DriverScript {
            provider: Provider::Agy,
            version: "1.5.22".to_owned(),
            start: Start::Live,
            settings: (Some("gemini-3-pro-high".to_owned()), Some("high".to_owned()), Some("default".to_owned())),
            replies,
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
