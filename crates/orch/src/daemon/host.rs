//! The daemon's side of ccm-core's `Hosts`: the one manager the app also runs, so wire protocols, mid-turn queue policy
//! and the request lock exist once. The daemon drives it from one window it opens and never closes (so the router never
//! releases a host), carries out the machine's `HostCmd`s as `Command::Chat`s, and reduces what the hosts report to
//! the machine's facts.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use ccm_core::driver::DriverFactory;
use ccm_core::hosts::{EventSink, HostStores, Hosts, Launch, new_prompt_id};
use ccm_domain::backend::chat::{BlockKind, ChatCommand, ChatEvent, PromptStage, RunState};
use ccm_domain::session::SessionId;
use ccm_domain::{Command, Event, ansi};

use crate::machine::{Fact, HostCmd, Input};

/// The window every command comes from.
const WINDOW: &str = "ccm-session#1";

pub struct Host {
    hosts: Hosts,
    heard: Arc<Mutex<VecDeque<Event>>>,
}

impl Host {
    /// Hosts over `factory` and `launch`; `wake` is called (under the hosts' lock, so it only signals) whenever events
    /// are queued for `drain`.
    pub fn new(
        factory: Arc<dyn DriverFactory>,
        launch: Launch,
        stores: HostStores,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Host {
        let heard: Arc<Mutex<VecDeque<Event>>> = Arc::default();
        let queue = Arc::clone(&heard);
        let sink: EventSink = Arc::new(move |events: Vec<Event>| {
            queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend(events);
            wake();
        });
        let hosts = Hosts::new(factory, launch, sink, stores);
        hosts.load_infos();
        for command in [
            Command::WindowOpened {
                key: WINDOW.into(),
                window_number: None,
            },
            Command::WindowListening { key: WINDOW.into() },
        ] {
            hosts.handle(command);
        }
        Host { hosts, heard }
    }

    /// The events reported since the last drain, oldest first.
    pub fn drain(&self) -> Vec<Event> {
        self.heard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect()
    }

    pub fn pgid(&self, session: &str) -> Option<i32> {
        SessionId::new(session)
            .ok()
            .and_then(|s| self.hosts.pgid(&s))
    }

    /// Ends every host and waits (bounded) for their CLIs to exit.
    pub fn shutdown(&self) {
        self.hosts.shutdown();
    }

    pub fn execute(&self, cmd: HostCmd) {
        match cmd {
            HostCmd::Start {
                session,
                provider,
                cwd,
                model,
                effort,
                env,
                prompt,
            } => {
                let Ok(id) = SessionId::new(&session) else {
                    return;
                };
                self.hosts.mint(id.clone(), provider, cwd);
                self.hosts.set_env(&id, env);
                self.settings(&id, model, effort);
                self.send(&id, prompt, false);
            }
            HostCmd::Resume {
                session,
                provider,
                cwd,
                model,
                effort,
                env,
                prompt,
            } => {
                let Ok(id) = SessionId::new(&session) else {
                    return;
                };
                if self.hosts.provider(&id).is_none() {
                    self.hosts.know(id.clone(), provider, cwd);
                }
                self.hosts.set_env(&id, env);
                self.settings(&id, model, effort);
                self.send(&id, prompt, false);
            }
            HostCmd::Send {
                session,
                prompt,
                now,
                model,
                effort,
            } => {
                let Ok(id) = SessionId::new(&session) else {
                    return;
                };
                self.settings(&id, model, effort);
                self.send(&id, prompt, now);
            }
            HostCmd::Answer {
                session,
                request,
                answer,
            } => self.chat(&session, ChatCommand::Answer { request, answer }),
            HostCmd::Stop { session } => self.chat(&session, ChatCommand::Stop),
            HostCmd::Close { session } => self.chat(&session, ChatCommand::Close { force: true }),
        }
    }

    fn settings(&self, id: &SessionId, model: Option<String>, effort: Option<String>) {
        if let Some(model) = model {
            self.chat(id.as_str(), ChatCommand::SetModel { model: Some(model) });
        }
        if let Some(effort) = effort {
            self.chat(
                id.as_str(),
                ChatCommand::SetEffort {
                    effort: Some(effort),
                },
            );
        }
    }

    /// A prompt; with `now`, armed so it runs at once (`SendNow`): Claude interrupts, Codex steers, Agy steers anyway.
    fn send(&self, id: &SessionId, text: String, now: bool) {
        let prompt = new_prompt_id();
        self.chat(
            id.as_str(),
            ChatCommand::Send {
                prompt: prompt.clone(),
                text,
                images: Vec::new(),
            },
        );
        if now {
            self.chat(
                id.as_str(),
                ChatCommand::SendNow {
                    prompt: Some(prompt),
                },
            );
        }
    }

    fn chat(&self, session: &str, command: ChatCommand) {
        let Ok(session) = SessionId::new(session) else {
            return;
        };
        self.hosts.handle(Command::Chat {
            session,
            window: WINDOW.into(),
            command,
        });
    }
}

/// Reduces hosts events to machine inputs, keeping what no single event says: each session's last streamed text block,
/// the reply a Claude turn's `TurnEnded` leaves out (it carries text only for a local command).
#[derive(Default)]
pub struct Reduce {
    /// The text blocks streaming now, by session, message and index.
    text_blocks: BTreeSet<(String, String, u32)>,
    last_text: BTreeMap<String, String>,
}

impl Reduce {
    pub fn inputs(&mut self, event: Event) -> Vec<Input> {
        match event {
            Event::Chat(envelope) => {
                let session = envelope.session.as_str().to_owned();
                let event = self.text(&session, envelope.event);
                let facts = facts(event);
                facts
                    .into_iter()
                    .map(|fact| Input::Host {
                        session: session.clone(),
                        fact,
                    })
                    .collect()
            }
            Event::SessionRekeyed { from, to } => {
                let (from, to) = (from.as_str().to_owned(), to.as_str().to_owned());
                if let Some(text) = self.last_text.remove(&from) {
                    self.last_text.insert(to.clone(), text);
                }
                vec![Input::Rekeyed { from, to }]
            }
            _ => Vec::new(),
        }
    }

    /// Follows the turn's text blocks, and gives a `TurnEnded` without text the last one's.
    fn text(&mut self, session: &str, event: ChatEvent) -> ChatEvent {
        match event {
            ChatEvent::BlockStart {
                block: BlockKind::Text,
                ref message_id,
                index,
                ..
            } => {
                self.text_blocks
                    .insert((session.to_owned(), message_id.clone(), index));
                self.last_text.insert(session.to_owned(), String::new());
                event
            }
            ChatEvent::Delta {
                ref message_id,
                index,
                ref text,
            } => {
                if self
                    .text_blocks
                    .contains(&(session.to_owned(), message_id.clone(), index))
                {
                    self.last_text
                        .entry(session.to_owned())
                        .or_default()
                        .push_str(text);
                }
                event
            }
            ChatEvent::TurnEnded {
                ok,
                interrupted,
                local,
                text,
            } => {
                self.text_blocks.retain(|(s, ..)| s != session);
                let streamed = self
                    .last_text
                    .remove(session)
                    .filter(|t| !t.trim().is_empty());
                ChatEvent::TurnEnded {
                    ok,
                    interrupted,
                    local,
                    text: text.filter(|t| !t.trim().is_empty()).or(streamed),
                }
            }
            ChatEvent::Exit { .. } => {
                self.text_blocks.retain(|(s, ..)| s != session);
                self.last_text.remove(session);
                event
            }
            other => other,
        }
    }
}

fn facts(event: ChatEvent) -> Vec<Fact> {
    match event {
        ChatEvent::Info { info } => vec![Fact::Info {
            native: info.session.map(|s| s.as_str().to_owned()),
            models: info.models,
        }],
        ChatEvent::Run {
            run: RunState::Running,
        }
        | ChatEvent::Prompt {
            stage: PromptStage::Started | PromptStage::Steered,
            ..
        } => vec![Fact::Running],
        ChatEvent::Withdrawable { prompts } => {
            vec![Fact::Waiting(
                u32::try_from(prompts.len()).unwrap_or(u32::MAX),
            )]
        }
        ChatEvent::TurnEnded {
            ok,
            interrupted,
            text,
            ..
        } => vec![Fact::TurnEnded {
            ok,
            interrupted,
            text,
        }],
        ChatEvent::Failure { failure } => vec![Fact::Failure {
            message: failure.message,
        }],
        ChatEvent::Request { card } => vec![Fact::Card(card)],
        ChatEvent::RequestCancelled { request }
        | ChatEvent::RequestSettled {
            request, ok: true, ..
        } => vec![Fact::CardGone { request }],
        ChatEvent::AsyncNote { text, questions } => vec![Fact::Note { text, questions }],
        ChatEvent::Activity { activity } => vec![
            Fact::Background(activity.background),
            Fact::Step(activity.label),
        ],
        ChatEvent::BlockStart {
            block: BlockKind::ToolUse,
            tool_name: Some(name),
            ..
        } => vec![Fact::Tool { name }],
        // A prompt the host would not take (its last host still closing) ends the turn the machine started for it.
        ChatEvent::Refused { what, reason } if what == "send" => {
            vec![
                Fact::Failure { message: reason },
                Fact::TurnEnded {
                    ok: false,
                    interrupted: false,
                    text: None,
                },
            ]
        }
        ChatEvent::Exit { exit } => {
            let why = ansi::last_drawn_line(&exit.stderr_tail)
                .or_else(|| exit.code.map(|c| format!("exit status {c}")));
            vec![Fact::Exit {
                closed: exit.closed,
                at_start: exit.at_start || exit.spawn_failed,
                why,
            }]
        }
        ChatEvent::StreamStart { .. }
        | ChatEvent::BlockStart { .. }
        | ChatEvent::Delta { .. }
        | ChatEvent::ToolInput { .. }
        | ChatEvent::BlockStop { .. }
        | ChatEvent::ToolOutputDelta { .. }
        | ChatEvent::ToolOutput { .. }
        | ChatEvent::ToolDone { .. }
        | ChatEvent::Settled { .. } => vec![Fact::Wire],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use ccm_domain::backend::chat::HostExit;

    use super::*;

    fn exit_why(code: Option<i32>, stderr: &[&str]) -> Option<String> {
        let exit = HostExit {
            code,
            stderr_tail: stderr.iter().map(|l| (*l).to_owned()).collect(),
            closed: false,
            at_start: false,
            during_turn: true,
            spawn_failed: false,
        };
        match facts(ChatEvent::Exit { exit }).as_slice() {
            [Fact::Exit { why, .. }] => why.clone(),
            other => panic!("one Exit fact, got {other:?}"),
        }
    }

    #[test]
    fn exit_why_skips_trailing_blank_stderr_lines() {
        assert_eq!(
            exit_why(Some(1), &["boom: bad config", "", "   \t"]),
            Some("boom: bad config".to_owned())
        );
        assert_eq!(
            exit_why(Some(1), &["  padded  ", " "]),
            Some("padded".to_owned())
        );
    }

    #[test]
    fn exit_why_falls_back_to_exit_status_when_stderr_is_blank() {
        assert_eq!(
            exit_why(Some(3), &["", "  ", "\t"]),
            Some("exit status 3".to_owned())
        );
        assert_eq!(exit_why(Some(3), &[]), Some("exit status 3".to_owned()));
        assert_eq!(exit_why(None, &["", " "]), None);
    }

    #[test]
    fn exit_why_reads_stderr_as_drawn() {
        let why = |stderr: &[&str]| exit_why(Some(2), stderr);
        assert_eq!(
            why(&["bad config", "\x1b[0m"]),
            Some("bad config".to_owned())
        );
        assert_eq!(why(&["\x1b[31m\x1b[0m"]), Some("exit status 2".to_owned()));
        assert_eq!(
            why(&["\x1b[31mbad config\x1b[0m"]),
            Some("bad config".to_owned())
        );
    }
}
