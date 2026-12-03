//! Opening a session: its rendered `Transcript`, and the tail that carries on from exactly what the render covered.

use ccm_domain::backend::transcript::Transcript;
use ccm_domain::{Provider, SessionId};
use claude_code_manager_core::session::render::{render_session, tail_seam};
use claude_code_manager_core::session::summary::Naming;
use claude_code_manager_core::session::tree;
use claude_code_manager_core::store::{agy, open_session};

use super::SessionFile;
use super::tail::{AgyTail, ClaudeTail, Tail};
use super::turns;

/// A rendered session and, unless it shows a rewound branch, the tail to follow it with.
#[derive(Debug)]
pub struct Opened {
    pub transcript: Transcript,
    /// `None` for a branch view: new lines extend the live branch, and splicing them in would join diverged histories.
    pub tail: Option<Tail>,
}

pub(super) fn open(file: &SessionFile, branch: Option<&str>) -> Result<Opened, String> {
    match file.provider {
        Provider::Claude => open_claude(file, branch),
        // An Agy session has one branch.
        Provider::Agy => open_agy(file),
    }
}

fn open_claude(file: &SessionFile, branch: Option<&str>) -> Result<Opened, String> {
    let mut session = open_session(file.path.clone(), file.project.clone()).map_err(|e| format!("{e:#}"))?;
    // An unknown or malformed branch falls back to the live one: showing the session beats refusing to open it.
    let leaf = branch.and_then(|b| uuid::Uuid::parse_str(b).ok()).and_then(|b| tree::branch_leaf(&session.events, b));
    let rewound = leaf.is_some() && leaf != session.leaf;
    if rewound {
        session.leaf = leaf;
    }
    let rendered = render_session(&session);
    let compact = turns::compact_summaries(&session.events);
    let shown = turns::map_all(&rendered.turns, &compact);
    let transcript = Transcript {
        session: session_id(&rendered.id)?,
        provider: Provider::Claude,
        title: rendered.title.clone(),
        latest_prompt: rendered.latest_prompt.clone(),
        branch: rewound.then(|| branch.map(str::to_owned)).flatten(),
        stats: turns::stats(&rendered.stats, rendered.event_count),
        turns: shown,
    };
    let tail = (!rewound).then(|| {
        Tail::Claude(Box::new(ClaudeTail {
            path: file.path.clone(),
            offset: session.bytes_read,
            naming: Naming::of(&session.events),
            seam: tail_seam(&session, &rendered),
            stats: rendered.stats.clone(),
            events: rendered.event_count,
            count: transcript.turns.len(),
            last: transcript.turns.last().cloned(),
        }))
    });
    Ok(Opened { transcript, tail })
}

fn open_agy(file: &SessionFile) -> Result<Opened, String> {
    let rendered = agy::transcript::open(&file.path, file.project.clone()).map_err(|e| format!("{e:#}"))?;
    let transcript = Transcript {
        session: session_id(&rendered.id)?,
        provider: Provider::Agy,
        title: rendered.title.clone(),
        latest_prompt: rendered.latest_prompt.clone(),
        branch: None,
        stats: turns::stats(&rendered.stats, rendered.event_count),
        turns: turns::map_all(&rendered.turns, &Default::default()),
    };
    let tail = Tail::Agy(AgyTail {
        db: file.path.clone(),
        project: file.project.clone(),
        shown: transcript.turns.clone(),
        heading: (transcript.title.clone(), transcript.latest_prompt.clone()),
        stats: transcript.stats.clone(),
    });
    Ok(Opened { transcript, tail: Some(tail) })
}

fn session_id(id: &str) -> Result<SessionId, String> {
    SessionId::new(id).map_err(|e| e.to_string())
}
