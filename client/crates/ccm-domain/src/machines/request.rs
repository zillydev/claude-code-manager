//! The unified request lock: every question and permission either CLI asks becomes one `RequestCard` (`build`), each
//! session keeps its cards in a `RequestLock` that takes the user's keys, clicks and composer text, and an answer leaves
//! as a `RequestAnswer` that `payload` turns into what the CLI's wire expects.
//!
//! The lock holds three promises: no answer is sent within `ARRIVAL_DWELL_MS` of a card being shown; one answer is in
//! flight at a time and nothing else is sent until it settles; and while a card pends or an answer is in flight the
//! composer's Enter never becomes a prompt and Close-idle never ends the host (`may_close_idle`). A question the CLI does not
//! wait on is no part of that: `OpenAsks` keeps it on a card of its own, answered by a prompt.

mod asks;
mod build;
mod card;
mod codex;
mod lock;
mod payload;
mod question;
mod secret_box;

pub use asks::{OpenAsk, OpenAsks, ask_line, ask_prompt};
pub use build::{
    CLAUDE_ALLOW, CLAUDE_DENY, RawAgyOption, RawAgyOptionMeta, RawAgyToolCall, RawClaudePermission, RawFormChoice, RawFormField, RawOption,
    RawQuestion, RawToolInput, agy_form, agy_request_permission, claude_permission, claude_question, strip_ansi,
};
pub use card::{
    ARRIVAL_DWELL_MS, CardInput, CardKey, CardState, CardStep, REFUSE_ALLOW, REFUSE_TYPED, asker, early_draft_line, no_words_line,
    send_failure_line, step_card, takes_box_text, takes_secret,
};
pub use codex::{
    CODEX_ACCEPT, CODEX_ACCEPT_FOR_SESSION, CODEX_CANCEL, CODEX_DECISIONS, CODEX_DECLINE, RawCodexApproval, RawCodexOption,
    RawCodexQuestion, codex_permission, codex_questions,
};
pub use lock::{ANSWER_IN_FLIGHT, ANSWER_UNKNOWN, ComposerEnter, LockEffect, LockInput, LockStep, RequestLock};
pub use payload::{AnswerPayload, FormValue, PERMISSION_DENIED, PayloadError, QUESTION_DISMISSED, deny_message, payload};
pub use secret_box::{BoxSet, OnScreen, SecretBox};

#[cfg(test)]
mod tests;
