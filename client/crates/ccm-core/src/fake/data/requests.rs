//! Sessions parked on a card: Claude's multi-part `AskUserQuestion` with previews, an Agy `interaction_` question, an
//! Agy elicitation form whose fields arrive in lexical order, and permissions with a security warning and a safety check.

use ccm_domain::Provider;
use ccm_domain::backend::request::{RequestCard, SecurityWarning};
use ccm_domain::machines::request::{
    RawAgyOption, RawAgyOptionMeta, RawAgyToolCall, RawClaudePermission, RawFormChoice, RawFormField, RawOption, RawQuestion, RawToolInput,
    agy_form, agy_request_permission, claude_permission, claude_question as question_card,
};

use super::ScenarioData;
use super::build::{Scene, chat};
use crate::fake::script::{Beat, DriverScript, Reply};

/// A reply that asks `card` (when it built) between two texts.
fn asking(card: Option<RequestCard>, before: &str, after: &str) -> Reply {
    let mut beats = vec![Beat::text(before)];
    beats.extend(card.map(Beat::Ask));
    beats.push(Beat::text(after));
    Reply::new(beats)
}

pub(super) fn claude_question() -> ScenarioData {
    let mut scene = Scene::new("claude-question");
    let book = chat(0x501, &[("Set up persistence for the todo app.", "I can do that once a few choices are made.")]);
    let id = scene.session(0x501, Provider::Claude, "Choose the storage", "web-app", book.turns());
    let option = |label: &str, description: &str, preview: Option<&str>| RawOption::Object {
        label: label.into(),
        description: Some(description.into()),
        preview: preview.map(str::to_owned),
    };
    let questions = vec![
        RawQuestion {
            question: "Which database should the app use?".into(),
            header: Some("Database".into()),
            options: vec![
                option("SQLite", "One file, no server", Some("```sql\nCREATE TABLE todos (id INTEGER PRIMARY KEY, title TEXT);\n```")),
                option(
                    "Postgres",
                    "A server, for many writers",
                    Some("```sql\nCREATE TABLE todos (id SERIAL PRIMARY KEY, title TEXT);\n```"),
                ),
            ],
            ..RawQuestion::default()
        },
        RawQuestion {
            question: "Which features do you want?".into(),
            header: Some("Features".into()),
            multi_select: Some(true),
            options: vec![
                option("Due dates", "A date per todo", None),
                option("Tags", "Free-form labels", None),
                option("Sync", "Across devices", None),
            ],
            ..RawQuestion::default()
        },
    ];
    let card = question_card("req-storage", questions, None);
    scene.script(&id, DriverScript::claude(vec![asking(card, "Two questions first.", "Setting it up now.")]));
    scene.live(0x501, &[], &["Go ahead."]);
    scene.finish()
}

pub(super) fn agy_interaction_question() -> ScenarioData {
    let mut scene = Scene::new("agy-interaction-question");
    let book = chat(0x601, &[("Scaffold a frontend.", "Sure.")]);
    let id = scene.session(0x601, Provider::Agy, "Pick a framework", "web-app", book.turns());
    let call = RawAgyToolCall {
        tool_call_id: "interaction_choose_framework".into(),
        title: Some("Which framework should the frontend use?".into()),
        ..RawAgyToolCall::default()
    };
    let option = |id: &str, name: &str| RawAgyOption { option_id: id.into(), name: name.into(), kind: "allow_once".into(), meta: None };
    let options = vec![option("opt_react", "React"), option("opt_svelte", "Svelte"), option("opt_solid", "Solid")];
    let card = agy_request_permission("0", call, "{}".into(), options);
    scene.script(&id, DriverScript::agy(vec![asking(Some(card), "One choice first.", "Scaffolding it.")]));
    scene.live(0x601, &[], &["Scaffold it."]);
    scene.finish()
}

pub(super) fn agy_elicitation_form() -> ScenarioData {
    let mut scene = Scene::new("agy-elicitation-form");
    let book = chat(0x701, &[("Write the deploy script.", "A few questions first.")]);
    let id = scene.session(0x701, Provider::Agy, "Answer the deploy form", "web-app", book.turns());
    scene.script(&id, DriverScript::agy(vec![asking(agy_form("1", form_fields()), "Filling in the details.", "Writing the script.")]));
    scene.live(0x701, &[], &["Go."]);
    scene.finish()
}

/// q1, q2 and q10 with their `_other` fields, in the lexical order agy sends them (q1, q10, q10_other, q1_other, q2, …).
pub(super) fn form_fields() -> Vec<RawFormField> {
    let choice = |value: &str| RawFormChoice { value: value.into(), label: None };
    let field = |key: &str, title: Option<&str>, kind: &str, options: &[&str]| RawFormField {
        key: key.into(),
        title: title.map(str::to_owned),
        description: None,
        kind: kind.into(),
        options: options.iter().map(|o| choice(o)).collect(),
    };
    let mut fields = vec![
        field("q1", Some("Which environment?"), "string", &["staging", "production"]),
        field("q1_other", None, "string", &[]),
        field("q2", Some("Which checks run first?"), "array", &["lint", "unit tests", "smoke test"]),
        field("q2_other", None, "string", &[]),
        field("q10", Some("Who approves the deploy?"), "string", &["on-call", "team lead"]),
        field("q10_other", None, "string", &[]),
    ];
    fields.sort_by(|a, b| a.key.cmp(&b.key));
    fields
}

pub(super) fn permission_warning() -> ScenarioData {
    let mut scene = Scene::new("permission-warning");
    let book = chat(0x801, &[("Clean the build cache.", "I'll need to run a command.")]);
    let agy = scene.session(0x801, Provider::Agy, "Clean the build cache", "core", book.turns());
    // Real agy names the tool (`run_command`) beside ACP's generic kind.
    let call = RawAgyToolCall {
        tool_call_id: "call_rm".into(),
        name: Some("run_command".into()),
        title: Some("rm -rf target/".into()),
        kind: Some("execute".into()),
    };
    let warning = SecurityWarning {
        title: Some("Always allow shell commands?".into()),
        message: Some("Every later command in this project would run without asking, including ones that delete files.".into()),
    };
    let option = |id: &str, name: &str, kind: &str, warning: Option<SecurityWarning>| RawAgyOption {
        option_id: id.into(),
        name: name.into(),
        kind: kind.into(),
        meta: warning.map(|w| RawAgyOptionMeta { warning: Some(w) }),
    };
    let options = vec![
        option("allow_once", "Allow once", "allow_once", None),
        option("allow_always", "Always allow", "allow_always", Some(warning)),
        option("reject_once", "Reject", "reject_once", None),
    ];
    let card = agy_request_permission("2", call, r#"{"command":"rm -rf target/"}"#.into(), options);
    scene.script(&agy, DriverScript::agy(vec![asking(Some(card), "Removing target/.", "Cleaned.")]));
    scene.live(0x801, &[], &["Do it."]);

    let book = chat(0x802, &[("Reset the staging database.", "That drops every table.")]);
    let claude = scene.session(0x802, Provider::Claude, "Reset staging", "core", book.turns());
    let raw = RawClaudePermission {
        tool_name: "Bash".into(),
        decision_reason: Some("\u{1b}[1;33mSafety check:\u{1b}[0m this command drops a database and cannot be undone".into()),
        description: Some("psql -c 'DROP SCHEMA public CASCADE'".into()),
        default_to_no: true,
        requires_user_interaction: true,
        ..RawClaudePermission::default()
    };
    let input = RawToolInput { command: Some("psql -c 'DROP SCHEMA public CASCADE'".into()), ..RawToolInput::default() };
    let card = claude_permission("req-drop", raw, input, r#"{"command":"psql -c 'DROP SCHEMA public CASCADE'"}"#.into());
    scene.script(&claude, DriverScript::claude(vec![asking(Some(card), "Dropping the schema.", "Staging is reset.")]));
    scene.live(0x802, &[], &["Yes, reset it."]);
    scene.finish()
}
