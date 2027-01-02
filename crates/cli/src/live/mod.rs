//! `ccm session`'s live verbs: spawn, fork, send, wait, answer, stop, close, archive, unarchive, ls and watch, served by the orchestrator's
//! daemon (`ccm _daemon`, started on first use, gone a minute after its last host). Every verb takes `--json` for the
//! daemon's own lines; `wait` exits 0 (turn done), 2 (awaiting input or a note), 3 (failed or host died) or 124
//! (quiet or timed out); a refusal exits 1 and a command line `ccm` cannot read exits 64.

mod input;
mod render;
#[cfg(test)]
mod spawn_tests;

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use anyhow::{anyhow, bail, Context, Result};
use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Args, Subcommand};
use claude_code_manager_core::store;
use claude_code_manager_orch::protocol::{code, line, LsSpec, Request, Response, WaitSpec};
use claude_code_manager_orch::{client, daemon, OrchConfig, Provider};

use crate::term::for_stdout;
pub(crate) use input::own_sessions;
use input::{check_spawn_cwd, duration_ms, session_ids, spawn_parent, AnswerFlags, PromptArgs};

/// The names of the live verbs, for a usage error's exit code.
const VERBS: [&str; 11] = [
    "spawn",
    "fork",
    "send",
    "wait",
    "answer",
    "stop",
    "close",
    "archive",
    "unarchive",
    "ls",
    "watch",
];

/// Whether a command line, from its command on, runs a live verb (`session <verb>`).
pub fn is_live_verb(words: &[String]) -> bool {
    matches!(words, [command, verb, ..] if command == "session" && VERBS.contains(&verb.as_str()))
}

#[derive(Subcommand, Debug)]
pub enum LiveOp {
    /// Start a session and print its ID after the CLI handshake.
    Spawn {
        #[arg(long, value_parser = provider())]
        provider: Provider,
        /// Model alias or resolved ID. With a nonempty model list, `spawn` rejects unlisted models (exit 1).
        /// Claude can list a typo as a custom model, so the first turn may still fail (`wait` exits 3).
        #[arg(long)]
        model: Option<String>,
        /// An effort level the model takes.
        #[arg(long)]
        effort: Option<String>,
        /// The working folder (default: here). Use the registered workspace root when spaces are configured.
        #[arg(long, value_name = "DIR")]
        cwd: Option<PathBuf>,
        /// Allow a linked git worktree when the working folder is unregistered.
        #[arg(long)]
        allow_worktree: bool,
        /// Allow an unregistered folder outside spaces.
        #[arg(long)]
        allow_unregistered: bool,
        #[command(flatten)]
        prompt: PromptArgs,
        /// The session this one works for: its id, a unique prefix of it or its file (default: the session this command
        /// runs in, from `OPENCODE_SESSION_ID`, `CCM_SESSION_ID`, `CLAUDE_CODE_SESSION_ID`,
        /// `ANTIGRAVITY_CONVERSATION_ID` or `CODEX_THREAD_ID`, first set wins).
        #[arg(long, value_name = "SESSION")]
        parent: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Copy a session up to a turn into a new one and print its ID. The copy is cold: `ccm session send` starts it, on
    /// the model and effort of the last reply it keeps. The source is only read, so it may be running.
    Fork {
        /// The session to copy: its ID, a unique prefix of it or its file.
        session: String,
        /// Keep everything through this turn, by its number or ID in `ccm session outline` (default: the last finished
        /// one). A reply is kept whole. On a prompt (Claude Code and Antigravity CLI only) the fork ends unanswered, and
        /// the next `send` adds to that prompt: use --before to replace it.
        #[arg(long, value_name = "TURN", conflicts_with = "before")]
        at: Option<String>,
        /// Keep only what comes before this turn: on a prompt, to ask something else in its place. Works on every CLI.
        #[arg(long, value_name = "TURN")]
        before: Option<String>,
        /// Name the copy, as a rename in the app does.
        #[arg(long, value_name = "TITLE")]
        name: Option<String>,
        /// The session this one works for: its id, a unique prefix of it or its file (default: the session this command
        /// runs in, as for `spawn`). The app lists it under that session.
        #[arg(long, value_name = "SESSION", conflicts_with = "no_parent")]
        parent: Option<String>,
        /// Make it a session of its own, even from inside another session.
        #[arg(long)]
        no_parent: bool,
        #[arg(long)]
        json: bool,
    },
    /// Send a prompt; a cold session resumes. Mid-turn it queues (Claude, Codex, OpenCode) or steers (agy); --now
    /// interrupts Claude's turn or steers Codex's and OpenCode's.
    Send {
        session: String,
        #[command(flatten)]
        prompt: PromptArgs,
        #[arg(long)]
        now: bool,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Sleep until a session needs you: its turn ended (0), it asks or posted a note (2), it failed (3), or it went
    /// quiet or --timeout passed (124). Answers at once if that is already so.
    Wait {
        /// Session IDs, or `-` to read whitespace/newline-separated IDs from stdin (`#` comments ignored).
        #[arg(required_unless_present = "file")]
        sessions: Vec<String>,
        /// Read whitespace/newline-separated session IDs from this file (`#` comments ignored).
        #[arg(long, value_name = "FILE", conflicts_with = "sessions")]
        file: Option<PathBuf>,
        /// Wait for every session. A failure or any other eligible alert still wakes at once.
        #[arg(long)]
        all: bool,
        /// Also wait for background commands the turn left running and, on OpenCode, for the turn their results start.
        /// Claude may start a follow-up turn when a background command ends; a later `wait` reports it.
        #[arg(long)]
        idle: bool,
        /// Wait for a settled turn, leaving questions and notes for another waiter.
        #[arg(long)]
        until_done: bool,
        #[arg(long, value_name = "DURATION")]
        timeout: Option<String>,
        /// Wake after this much silence in a running turn (default 5m).
        #[arg(long, value_name = "DURATION")]
        quiet: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Answer the question or permission a session waits on: option numbers or labels (one per question), --text,
    /// --stdin (a secret), --answers JSON, --allow, --deny or --dismiss.
    Answer {
        session: String,
        /// The request id `wait` printed; an answer to any other is refused.
        request: String,
        picks: Vec<String>,
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        stdin: bool,
        #[arg(long, value_name = "JSON")]
        answers: Option<String>,
        #[arg(long)]
        allow: bool,
        #[arg(long)]
        deny: bool,
        #[arg(long, requires = "deny")]
        reason: Option<String>,
        #[arg(long)]
        dismiss: bool,
        #[arg(long)]
        json: bool,
    },
    /// Interrupt the running turn or, between turns, end the background work it left; the session stays resumable.
    /// Its host ends if the CLI ignores that.
    Stop {
        session: String,
        #[arg(long)]
        json: bool,
    },
    /// End warm hosts, freeing memory and the session's lock (the app may then open it); files are never deleted.
    Close {
        /// Session IDs, or `-` to read whitespace/newline-separated IDs from stdin (`#` comments ignored).
        #[arg(required_unless_present_any = ["all", "file"])]
        sessions: Vec<String>,
        /// Read whitespace/newline-separated session IDs from this file (`#` comments ignored).
        #[arg(long, value_name = "FILE", conflicts_with_all = ["sessions", "all"])]
        file: Option<PathBuf>,
        #[arg(long, conflicts_with = "sessions")]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Put sessions out of the app's list and `ccm sessions list`, ending their idle hosts. Their files stay, every reader
    /// still opens them, and a new turn brings one back. One that works or waits for an answer, or whose worker does, is
    /// refused, and then none is archived.
    Archive {
        #[command(flatten)]
        sessions: SessionArgs,
        #[arg(long)]
        json: bool,
    },
    /// Bring archived sessions back to the list.
    Unarchive {
        #[command(flatten)]
        sessions: SessionArgs,
        #[arg(long)]
        json: bool,
    },
    /// Every session the daemon knows: state, CLI, model, time, step, background work, memory, folder.
    Ls {
        /// Only sessions with a live host, including idle hosts.
        #[arg(long)]
        live: bool,
        /// Return the first N matches in state order (default unlimited).
        #[arg(long, value_name = "N")]
        limit: Option<usize>,
        #[arg(long)]
        json: bool,
    },
    /// Follow sessions' tool calls, steps and replies as they happen (every session when none is named). Needs a
    /// running daemon: with none, it exits 1 without starting one.
    Watch {
        sessions: Vec<String>,
        #[arg(long)]
        tools_only: bool,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args, Debug)]
pub struct SessionArgs {
    /// Session IDs or unique prefixes, or `-` to read whitespace/newline-separated IDs from stdin (`#` comments ignored).
    #[arg(required_unless_present = "file")]
    sessions: Vec<String>,
    /// Read whitespace/newline-separated session IDs from this file (`#` comments ignored).
    #[arg(long, value_name = "FILE", conflicts_with = "sessions")]
    file: Option<PathBuf>,
}

impl SessionArgs {
    fn archive(&self, archived: bool) -> Result<Request> {
        let sessions = session_ids(&self.sessions, self.file.as_deref())?;
        Ok(Request::Archive { sessions, archived })
    }
}

/// Every provider by the name the readers show its sessions under.
fn provider() -> impl TypedValueParser<Value = Provider> {
    PossibleValuesParser::new(store::Provider::ALL.map(store::Provider::as_str)).try_map(|name| {
        store::Provider::parse(&name)
            .map(claude_code_manager_orch::provider)
            .ok_or_else(store::Provider::one_of)
    })
}

pub fn config() -> Result<OrchConfig> {
    OrchConfig::from_env().map_err(|e| anyhow!(e))
}

#[derive(Args, Debug)]
pub struct ServeArgs {
    #[arg(long)]
    pub config: Option<String>,
    #[arg(long, conflicts_with = "config")]
    pub persist: bool,
    #[arg(long, conflicts_with = "config")]
    pub login_env: bool,
    #[arg(long, hide = true, conflicts_with_all = ["config", "persist", "login_env"])]
    pub recover_reload: Option<i32>,
}

pub fn helper(run: bool) -> Result<ExitCode> {
    let input = std::io::stdin();
    if run {
        claude_code_manager_orch::serve_run(input.lock())?;
    } else {
        claude_code_manager_orch::serve_shim(input.lock())?;
    }
    Ok(ExitCode::SUCCESS)
}

pub fn daemon(args: &ServeArgs) -> Result<ExitCode> {
    if let Some(pid) = args.recover_reload {
        claude_code_manager_orch::service::recovery::recover(&config()?, pid)
            .map_err(|e| anyhow!(e))?;
    } else if let Some(json) = args.config.as_deref() {
        let cfg: OrchConfig = serde_json::from_str(json).context("the daemon's --config")?;
        daemon::serve_detached(cfg).map_err(|e| anyhow!(e))?;
    } else {
        let mut cfg = config()?;
        cfg.timers.persist = args.persist;
        if args.login_env {
            cfg.desktop = true;
        }
        daemon::serve(cfg, |_| {}).map_err(|e| anyhow!(e))?;
    }
    Ok(ExitCode::SUCCESS)
}

/// Runs a live verb. With `--json` every failure, the client's own included (a bad flag value, no daemon), is a
/// JSON error line on stdout too, so a caller parsing stdout never meets plain text.
pub fn run(op: &LiveOp, root_flags: &[RootFlag]) -> Result<ExitCode> {
    match refuse_root_flags(root_flags).and_then(|()| serve(op)) {
        Err(e) if json(op) => {
            println!("{}", line(&Response::error(format!("{e:#}"))));
            Ok(ExitCode::from(1))
        }
        done => done,
    }
}

/// A reader's root flag a live verb was given, and the variable that names that root instead.
pub struct RootFlag {
    pub flag: &'static str,
    pub var: &'static str,
}

/// One daemon serves every caller on its socket, so its roots come from its environment, never one command's flags.
fn refuse_root_flags(given: &[RootFlag]) -> Result<()> {
    if given.is_empty() {
        return Ok(());
    }
    let flags: Vec<_> = given.iter().map(|g| g.flag).collect();
    let vars: Vec<_> = given.iter().map(|g| g.var).collect();
    bail!(
        "live verbs take no {} (reader flags, for `ccm session read` and `ccm sessions`): the daemon's session \
         roots come from its environment. Set {} instead, with CCM_ORCH_RUNTIME_DIR naming a separate directory so \
         a daemon of its own serves those roots",
        flags.join(" or "),
        vars.join(", "),
    )
}

/// Whether `op` prints the daemon's lines (`--json`).
fn json(op: &LiveOp) -> bool {
    match op {
        LiveOp::Spawn { json, .. }
        | LiveOp::Fork { json, .. }
        | LiveOp::Send { json, .. }
        | LiveOp::Wait { json, .. }
        | LiveOp::Answer { json, .. }
        | LiveOp::Stop { json, .. }
        | LiveOp::Close { json, .. }
        | LiveOp::Archive { json, .. }
        | LiveOp::Unarchive { json, .. }
        | LiveOp::Ls { json, .. }
        | LiveOp::Watch { json, .. } => *json,
    }
}

pub(crate) fn starter(cfg: &OrchConfig) -> Result<impl Fn() -> Command + use<>> {
    let exe = std::env::current_exe().context("finding this ccm to start its daemon")?;
    let config = serde_json::to_string(&cfg)?;
    Ok(move || {
        let mut command = Command::new(&exe);
        command.args(["_daemon", "--config", &config]);
        command
    })
}

/// Resolve the desktop socket only after the daemon verifies the helper's roots and protocol.
pub fn attach(probe: bool) -> Result<ExitCode> {
    let mut cfg = config()?;
    cfg.desktop = true;
    verify_duplex(&cfg, probe)?;
    println!("{}", cfg.socket().display());
    Ok(ExitCode::SUCCESS)
}

pub fn bridge() -> Result<ExitCode> {
    let cfg = config()?;
    verify_duplex(&cfg, false)?;
    let socket = client::duplex(&cfg)?;
    if std::env::var_os("CCM_BRIDGE_READY").is_some() {
        std::io::stdout().write_all(client::BRIDGE_READY)?;
        std::io::stdout().flush()?;
    }
    client::relay(socket)?;
    Ok(ExitCode::SUCCESS)
}

fn verify_duplex(cfg: &OrchConfig, probe: bool) -> Result<()> {
    if probe && !client::running(cfg).map_err(|e| anyhow!(e))? {
        return Ok(());
    }
    let start = starter(cfg)?;
    let mut responses = client::request(
        cfg,
        &Request::Hello,
        (!probe).then_some(&start as client::Starter<'_>),
    )
    .map_err(|e| anyhow!(e))?;
    match responses.next().transpose().map_err(|e| anyhow!(e))? {
        Some(Response::Hello {
            checks_roots: true,
            protocol: client::PROTOCOL,
            duplex: true,
            ..
        }) => {}
        Some(Response::Hello { duplex: true, protocol, .. }) if protocol != client::PROTOCOL => bail!(
            "Incompatible CCM duplex protocol {protocol}. This client requires {}. Let running sessions finish before restarting the daemon.",client::PROTOCOL
        ),
        Some(Response::Hello { busy: true, .. }) => bail!(
            "An older ccm daemon is running sessions and cannot connect to the desktop app. Check `ccm session ls`, let those sessions finish, then reopen Claude Code Manager."
        ),
        Some(Response::Hello { .. }) => bail!(
            "The running ccm daemon does not support desktop connections. Wait for it to exit, then reopen Claude Code Manager."
        ),
        Some(Response::Error { message, .. }) => bail!("{message}"),
        _ => bail!(client::NO_ANSWER),
    }
    Ok(())
}

fn serve(op: &LiveOp) -> Result<ExitCode> {
    let cfg = config()?;
    let var = |k: &str| std::env::var(k).ok();
    let json = json(op);
    let (request, starts) = request(op, &cfg, &var)?;
    if let Request::Ls(spec) = request {
        return ls(&cfg, spec, json);
    }
    let starter = starter(&cfg)?;
    let responses = client::request(
        &cfg,
        &request,
        starts.then_some(&starter as client::Starter<'_>),
    )
    .map_err(|e| anyhow!(e))?;
    let cwd = if let Request::Spawn { cwd, .. } = &request {
        cwd.clone()
    } else {
        String::new()
    };
    let mut exit = code::DONE;
    let mut answered = false;
    let mut stdout = std::io::stdout().lock();
    for response in responses {
        let response = response.map_err(|e| anyhow!(e))?;
        answered = true;
        exit = response.exit_code();
        if json {
            writeln!(stdout, "{}", for_stdout(&line(&response)))?;
        } else if let Response::Error { message, .. } = &response {
            eprintln!("error: {message}");
        } else {
            write!(stdout, "{}", for_stdout(&render::human(&response)))?;
            if let Some(note) =
                render::spawned_note(&response, &cwd).or_else(|| render::forked_note(&response))
            {
                eprint!("{note}");
            }
        }
        stdout.flush()?;
    }
    if !answered {
        bail!(client::NO_ANSWER);
    }
    // A watch ends only when its daemon does: that is no success.
    if matches!(request, Request::Watch { .. }) && exit == code::DONE {
        bail!("the daemon stopped; the watch ended");
    }
    Ok(ExitCode::from(u8::try_from(exit).unwrap_or(1)))
}

/// The request `op` makes, and whether it may start a daemon (all but `ls`, and `watch`, which a fresh daemon
/// would only keep alive until its idle exit).
fn request(
    op: &LiveOp,
    cfg: &OrchConfig,
    var: &dyn Fn(&str) -> Option<String>,
) -> Result<(Request, bool)> {
    Ok(match op {
        LiveOp::Spawn {
            provider,
            model,
            effort,
            cwd,
            allow_worktree,
            allow_unregistered,
            prompt,
            parent,
            ..
        } => {
            let cwd = match cwd {
                Some(dir) => dir.clone(),
                None => std::env::current_dir().map_err(|e| crate::output::folder_error(e.into()))?,
            };
            let cwd = cwd
                .canonicalize()
                .with_context(|| format!("{} is not a folder", cwd.display()))?;
            check_spawn_cwd(&cwd, &cfg.config_dir, *allow_worktree, *allow_unregistered)?;
            let parent = spawn_parent(parent.as_deref(), cfg, var)?;
            let request = Request::Spawn {
                automation: claude_code_manager_orch::protocol::Attempt::from_vars(var)
                    .map_err(|e| anyhow!(e))?,
                provider: *provider,
                cwd: cwd.display().to_string(),
                prompt: prompt.read()?,
                model: model.clone(),
                effort: effort.clone(),
                parent,
            };
            (request, true)
        }
        LiveOp::Fork {
            session,
            at,
            before,
            name,
            parent,
            no_parent,
            ..
        } => {
            if name.as_deref().is_some_and(|n| n.trim().is_empty()) {
                bail!("--name is blank: give the fork a title, or leave --name out");
            }
            let request = Request::Fork {
                session: session.clone(),
                at: at.clone(),
                before: before.clone(),
                name: name.clone(),
                parent: if *no_parent {
                    None
                } else {
                    spawn_parent(parent.as_deref(), cfg, var)?
                },
            };
            (request, true)
        }
        LiveOp::Send {
            session,
            prompt,
            now,
            model,
            effort,
            ..
        } => {
            let request = Request::Send {
                session: session.clone(),
                prompt: prompt.read()?,
                now: *now,
                model: model.clone(),
                effort: effort.clone(),
            };
            (request, true)
        }
        LiveOp::Wait {
            sessions,
            file,
            all,
            idle,
            until_done,
            timeout,
            quiet,
            ..
        } => {
            let spec = WaitSpec {
                sessions: session_ids(sessions, file.as_deref())?,
                all: *all,
                idle: *idle,
                until_done: *until_done,
                timeout_ms: timeout.as_deref().map(duration_ms).transpose()?,
                quiet_ms: quiet.as_deref().map(duration_ms).transpose()?,
            };
            (Request::Wait(spec), true)
        }
        LiveOp::Answer {
            session,
            request,
            picks,
            text,
            stdin,
            answers,
            allow,
            deny,
            reason,
            dismiss,
            ..
        } => {
            let flags = AnswerFlags {
                picks,
                text: text.as_deref(),
                answers: answers.as_deref(),
                allow: *allow,
                deny: *deny,
                reason: reason.as_deref(),
                dismiss: *dismiss,
                stdin: *stdin,
            };
            (
                Request::Answer {
                    session: session.clone(),
                    request: request.clone(),
                    answer: flags.spec()?,
                },
                true,
            )
        }
        LiveOp::Stop { session, .. } => (
            Request::Stop {
                session: session.clone(),
            },
            true,
        ),
        LiveOp::Close {
            sessions,
            file,
            all,
            ..
        } => (
            Request::Close {
                sessions: if *all {
                    Vec::new()
                } else {
                    session_ids(sessions, file.as_deref())?
                },
                all: *all,
            },
            true,
        ),
        LiveOp::Archive { sessions, .. } => (sessions.archive(true)?, true),
        LiveOp::Unarchive { sessions, .. } => (sessions.archive(false)?, true),
        LiveOp::Ls { live, limit, .. } => (
            Request::Ls(LsSpec {
                live: *live,
                limit: *limit,
            }),
            false,
        ),
        LiveOp::Watch {
            sessions,
            tools_only,
            ..
        } => (
            Request::Watch {
                sessions: sessions.clone(),
                tools_only: *tools_only,
            },
            false,
        ),
    })
}

/// `ls`: the daemon's listing, or the journal's when no daemon runs (it never starts one).
fn ls(cfg: &OrchConfig, spec: LsSpec, json: bool) -> Result<ExitCode> {
    let response = if client::running(cfg).map_err(|e| anyhow!(e))? {
        client::listing(cfg, spec, None).map_err(|e| anyhow!(e))?
    } else {
        let now = claude_code_manager_orch::clock::system_epoch_ms();
        Response::Listing(
            claude_code_manager_orch::journal::Journal::new(&cfg.state_dir).offline(now, spec),
        )
    };
    if json {
        println!("{}", line(&response));
    } else if let Response::Error { message, .. } = &response {
        eprintln!("error: {message}");
    } else {
        print!("{}", render::human(&response));
    }
    Ok(ExitCode::from(
        u8::try_from(response.exit_code()).unwrap_or(1),
    ))
}
