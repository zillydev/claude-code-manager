//! A new session's model menu before its first send, on the installed CLIs: showing a session on a cold cache asks the
//! provider (`claude -p` answering `initialize`, `agy models` under the sandbox's HOME, `codex app-server`'s
//! `model/list`, OpenCode's service) with no host and no session file, and the first turn's own list holds every id
//! the probe gave, so a pick replays as the CLI expects. Claude's alias rows (`opus`, `default`) name the versioned
//! model they resolve to, which the chip reads (`Opus 5.5`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ccm_core::opencode::Locator;
use ccm_core::real::agy_store;
use ccm_domain::backend::chat::{ChatEvent, ModelChoice};
use ccm_domain::details::model_name;
use ccm_domain::{Command, Event, Provider};
use claude_code_manager_core::store::opencode::sessions;

use crate::rig::Rig;
use crate::scenarios::OK;

/// Every file under `dir`, recursively; none if it does not exist.
fn files_under(dir: &Path) -> BTreeSet<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return BTreeSet::new() };
    let paths = entries.filter_map(Result::ok).map(|e| e.path());
    paths.flat_map(|p| if p.is_dir() { files_under(&p) } else { BTreeSet::from([p]) }).collect()
}

/// Where a session of the provider writes its file: Claude's `projects/`, Agy's `conversations/`, Codex's `sessions/`,
/// OpenCode's rows.
fn session_store(rig: &Rig) -> BTreeSet<PathBuf> {
    match rig.provider {
        Provider::Claude => files_under(&rig.claude_dir.join("projects")),
        Provider::Agy => files_under(&agy_store(&rig.agy_home).join("conversations")),
        Provider::Codex => files_under(&rig.codex_home.join("sessions")),
        Provider::OpenCode => sessions(&rig.opencode().home.db).iter().map(Locator::path).collect(),
    }
}

pub fn cold_models(provider: Provider) {
    let mut rig = Rig::new("cold models", provider);
    let before = session_store(&rig);
    let from = rig.mark();
    let session = rig.session();
    assert_eq!(rig.snapshot(&session).info, None, "a fresh config dir caches nothing");
    if provider == Provider::OpenCode {
        // Showing it only asks a service that runs; choosing its tab starts one.
        rig.send(Command::ChooseProvider { provider });
    }
    let at = rig.wait(from, "the provider's info", |e| matches!(e, Event::ProviderInfo { info } if info.provider == provider));
    let Event::ProviderInfo { info: probed } = rig.seen[at].clone() else { panic!("not a ProviderInfo") };
    assert!(!probed.models.is_empty(), "{} listed its models: {probed:#?}", provider.as_str());
    let hosted = rig.chats(from).into_iter().filter(|env| matches!(env.event, ChatEvent::Phase { .. })).count();
    assert_eq!(hosted, 0, "asking started no host: {:#?}", rig.chats(from));
    assert_eq!(rig.cached_infos().get(&provider).map(|i| &i.models), Some(&probed.models), "chat-info.json keeps them");
    let written: Vec<_> = session_store(&rig).difference(&before).cloned().collect();
    assert!(written.is_empty(), "asking wrote a session file: {written:#?}");
    eprintln!("live: {} listed {} models before a send", provider.as_str(), probed.models.len());

    let turn = rig.mark();
    rig.prompt(OK);
    let end = rig.turn_end(turn);
    assert!(end.ok, "the turn failed: {:#?}", rig.chats(turn));
    rig.note_group();
    let info = rig.chat_wait(turn, "the host's models", |e| matches!(e, ChatEvent::Info { info } if !info.models.is_empty()));
    let ChatEvent::Info { info } = info.event else { panic!("not an Info") };
    let own: BTreeSet<&str> = info.models.iter().map(|m| m.id.as_str()).collect();
    let unknown: Vec<&str> = probed.models.iter().map(|m| m.id.as_str()).filter(|id| !own.contains(id)).collect();
    assert!(unknown.is_empty(), "the probe listed ids the host does not offer: {unknown:?}, host: {own:?}");
    if provider == Provider::Claude {
        aliases_resolve("probe", &probed.models);
        aliases_resolve("host", &info.models);
    }
    rig.finish();
}

/// Claude's `opus` and `default` rows carry `resolvedModel`, read as a versioned name: the chip never shows a bare alias.
fn aliases_resolve(said: &str, models: &[ModelChoice]) {
    let aliases: Vec<&ModelChoice> = models.iter().filter(|m| m.id == "opus" || m.id == "default").collect();
    assert!(!aliases.is_empty(), "{said}: no opus or default row: {models:#?}");
    for alias in aliases {
        let resolved = alias.resolved.as_deref().unwrap_or_else(|| panic!("{said}: {} names no resolvedModel: {alias:#?}", alias.id));
        let name = model_name(resolved);
        assert!(name.chars().any(|c| c.is_ascii_digit()) && !name.eq_ignore_ascii_case(&alias.id), "{said}: {resolved} reads {name:?}");
        eprintln!("live: claude's {said} resolves {} to {resolved} ({name})", alias.id);
    }
}
