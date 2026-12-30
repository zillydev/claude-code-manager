//! What `answering`, `waiting_line` and `keys_line` say for each card, its focus and the box's text, with Antigravity
//! named for its cards.

use ccm_domain::backend::request::{
    Permission, PermissionKind, PermissionOption, Question, QuestionOption, RequestBody, RequestCard, RequestSource,
};
use ccm_domain::machines::request::CardState;

use super::*;

fn option(label: &str) -> QuestionOption {
    QuestionOption { value: label.into(), label: label.into(), description: None, preview: None }
}

fn ask(text: &str, labels: &[&str], multi: bool, other: bool) -> Question {
    Question {
        key: text.into(),
        header: None,
        text: text.into(),
        options: labels.iter().map(|l| option(l)).collect(),
        multi_select: multi,
        other: other.then(|| text.to_string()),
        secret: false,
    }
}

fn questions(source: RequestSource, questions: Vec<Question>) -> RequestCard {
    RequestCard::new("q", source, RequestBody::Questions { questions }, None)
}

fn color() -> RequestCard {
    questions(RequestSource::ClaudeQuestion, vec![ask("Which color?", &["Red", "Green", "Blue"], false, true)])
}

fn fruit() -> RequestCard {
    questions(RequestSource::ClaudeQuestion, vec![ask("Which fruit?", &["First", "Second", "Third"], true, true)])
}

fn opt(id: &str, kind: PermissionKind) -> PermissionOption {
    PermissionOption { id: id.into(), label: id.into(), kind, warning: None }
}

fn perm(source: RequestSource, strict: bool, options: Vec<PermissionOption>) -> RequestCard {
    let permission =
        Permission { tool: "Bash".into(), summary: "ls".into(), input_json: "{}".into(), reason: None, default_deny: strict, options };
    RequestCard::new("p", source, RequestBody::Permission(permission), None)
}

fn claude_perm(strict: bool) -> RequestCard {
    perm(RequestSource::ClaudePermission, strict, vec![opt("allow", PermissionKind::AllowOnce), opt("deny", PermissionKind::RejectOnce)])
}

fn agy_perm() -> RequestCard {
    let kinds = [PermissionKind::AllowOnce, PermissionKind::AllowAlways, PermissionKind::RejectOnce, PermissionKind::RejectAlways];
    perm(RequestSource::AgyPermission, false, kinds.iter().enumerate().map(|(i, k)| opt(&i.to_string(), *k)).collect())
}

fn state(card: &RequestCard) -> CardState {
    CardState::new(card)
}

#[test]
fn answering_names_the_button_and_placeholder_and_when_enter_answers() {
    let c = color();
    let s = state(&c);
    assert_eq!(
        answering(&c, &s, ""),
        Answering { label: "Answer".into(), placeholder: "Type your own answer…".into(), ready: false, parked: true }
    );
    for typed in ["2", "7", "teal"] {
        assert!(answering(&c, &s, typed).ready, "{typed}");
    }
    let p = claude_perm(false);
    let ps = state(&p);
    let deny =
        Answering { label: "Deny".into(), placeholder: "Or say what Claude should do instead…".into(), ready: false, parked: true };
    assert_eq!(answering(&p, &ps, ""), deny);
    for typed in ["1", "2", "3", "use a temp dir"] {
        assert!(answering(&p, &ps, typed).ready, "{typed}");
    }
    let strict = claude_perm(true);
    assert!(answering(&strict, &state(&strict), "1").ready);
    let f = fruit();
    let mut fs = state(&f);
    fs.picks[0].push(0);
    assert!(answering(&f, &fs, "").ready, "a tick answers with an empty box");
    let a = agy_perm();
    assert_eq!(answering(&a, &state(&a), "").placeholder, "Choose one of the options above");
}

#[test]
fn a_question_taking_only_its_options_is_never_ready_on_text() {
    let interaction = questions(RequestSource::AgyInteraction, vec![ask("Proceed?", &["Yes", "No"], false, false)]);
    let a = answering(&interaction, &state(&interaction), "maybe");
    assert_eq!((a.placeholder.as_str(), a.ready), ("Choose one of the options above", false));
    assert_eq!(keys_line(&interaction, &state(&interaction), "maybe", false), format!("↑ / ↓ and Enter to choose · {NUMBERS} · {ESC}"));
}

#[test]
fn the_waiting_line_says_what_enter_does_with_the_text() {
    assert_eq!(
        waiting_line(&color(), &state(&color())),
        "Claude is waiting for your answer: Enter answers with your text, Esc stops the reply."
    );
    assert_eq!(
        waiting_line(&claude_perm(false), &state(&claude_perm(false))),
        "Claude is waiting for your answer: Enter denies the call with your text, Esc stops the reply."
    );
    assert!(waiting_line(&agy_perm(), &state(&agy_perm())).starts_with("Antigravity takes no words"));
}

#[test]
fn codex_and_agy_permissions_never_invite_words_their_answer_cannot_carry() {
    let codex = perm(
        RequestSource::CodexApproval,
        false,
        vec![opt("accept", PermissionKind::AllowOnce), opt("cancel", PermissionKind::RejectOnce)],
    );
    for card in [agy_perm(), codex] {
        let s = state(&card);
        let who = asker(&card);
        let a = answering(&card, &s, "use a temp dir");
        assert_eq!((a.placeholder.as_str(), a.ready), ("Choose one of the options above", false), "{who}: Enter never sends the words");
        assert_eq!(keys_line(&card, &s, "use a temp dir", false), format!("{who} takes no words here: empty the box to choose · {ESC}"));
        assert!(waiting_line(&card, &s).contains("your text stays in the box"), "{}", waiting_line(&card, &s));
        assert!(keys_line(&card, &s, "", false).contains(NUMBERS), "{who}: numbers are the focused card's");
    }
    let claude = claude_perm(false);
    assert_eq!(answering(&claude, &state(&claude), "x").label, "Deny");
    assert_eq!(keys_line(&claude, &state(&claude), "x", false), "Enter denies with your text");
}

#[test]
fn keys_lines_follow_the_card_its_focus_and_the_box() {
    let p = claude_perm(false);
    let ps = state(&p);
    assert_eq!(
        keys_line(&p, &ps, "", false),
        "Enter to allow · ↓ then Enter to deny · Shift+Tab to the card for numbers · Esc to stop the reply"
    );
    assert_eq!(
        keys_line(&p, &ps, "", true),
        "Enter or 1 to allow · ↓ then Enter, or 2, to deny · Esc to stop the reply · Tab to go back to the box"
    );
    let strict = claude_perm(true);
    let ss = state(&strict);
    assert_eq!(keys_line(&strict, &ss, "", false), "Enter to deny · ↑ then Enter to allow · Esc to stop the reply");
    assert_eq!(
        keys_line(&strict, &ss, "", true),
        "Enter or 2 to deny · ↑ then Enter to allow · Esc to stop the reply · Tab to go back to the box"
    );
    assert_eq!(keys_line(&p, &ps, "x", false), "Enter denies with your text");
    assert_eq!(keys_line(&strict, &ss, "x", false), "Enter denies with your text");
    assert!(keys_line(&p, &ps, "x", true).ends_with("Tab to go back to the box"), "focused keeps the card's keys");
    let c = color();
    let cs = state(&c);
    assert_eq!(keys_line(&c, &cs, "", false), "↑ / ↓ and Enter to choose · Shift+Tab to the card for numbers · Esc to stop the reply");
    assert_eq!(keys_line(&c, &cs, "", true), "↑ / ↓ and Enter, or a number, to choose · Esc to stop the reply · Tab to go back to the box");
    assert_eq!(keys_line(&c, &cs, "teal", false), "Enter answers with your text");
    let f = fruit();
    let fs = state(&f);
    assert_eq!(
        keys_line(&f, &fs, "", false),
        "↑ / ↓ and Space to tick, then Enter · type to add your own · Shift+Tab to the card for numbers · Esc to stop the reply"
    );
    assert_eq!(
        keys_line(&f, &fs, "", true),
        "↑ / ↓ and Space, or a number, to tick, then Enter · type to add your own · Esc to stop the reply · Tab to go back to the box"
    );
    let two = questions(RequestSource::ClaudeQuestion, vec![ask("Which color?", &["Red"], false, true), ask("Size?", &["S"], false, true)]);
    assert_eq!(
        keys_line(&two, &state(&two), "", false),
        "← / → for other questions · ↑ / ↓ and Enter to choose · Shift+Tab to the card for numbers · Esc to stop the reply"
    );
}

#[test]
fn agys_many_options_are_chosen_by_arrow_or_number() {
    let a = agy_perm();
    let s = state(&a);
    assert_eq!(keys_line(&a, &s, "", false), format!("↑ / ↓ and Enter to choose · {NUMBERS} · {ESC}"));
    assert_eq!(keys_line(&a, &s, "", true), format!("↑ / ↓ and Enter, or a number, to choose · {ESC} · {BACK}"));
}

#[test]
fn row_words() {
    let p = claude_perm(false);
    let strict = claude_perm(true);
    assert_eq!((row_hint(&p, &state(&p), 0), row_hint(&p, &state(&p), 1)), ("Allow (Enter)", "Deny (↓ then Enter)"));
    assert_eq!((row_hint(&strict, &state(&strict), 0), row_hint(&strict, &state(&strict), 1)), ("Allow (↑ then Enter)", "Deny (Enter)"));
    assert_eq!(row_hint(&fruit(), &state(&fruit()), 0), "Tick (Space)");
    assert_eq!(row_hint(&color(), &state(&color()), 0), "Choose (Enter)");
    let RequestBody::Permission(bash) = &p.body else { panic!("a permission") };
    assert_eq!(permission_title(bash), "Allow Bash?");
    assert_eq!(kept_row("teal"), "Your answer: teal");
    let mut token = ask("Token?", &[], false, true);
    assert_eq!(shown_answer(&token, "hunter2"), "hunter2");
    token.secret = true;
    assert_eq!(kept_row(shown_answer(&token, "hunter2")), format!("Your answer: {SECRET_MASK}"), "a kept secret is masked");
}

#[test]
fn text_in_the_box_says_what_enter_does_without_the_parts_hint() {
    let two = questions(
        RequestSource::ClaudeQuestion,
        vec![ask("Which color?", &["Red", "Blue"], false, true), ask("Which fruit?", &["Fig", "Kiwi"], false, true)],
    );
    let s = state(&two);
    assert_eq!(keys_line(&two, &s, "teal", false), "Enter answers with your text");
    assert!(keys_line(&two, &s, "", false).starts_with("← / → for other questions · "));
    assert!(keys_line(&two, &s, "teal", true).starts_with("← / → for other questions · "), "focused: the card's keys");
}

#[test]
fn agys_wider_permissions_name_no_key_on_their_rows_and_mcp_titles_read_pretty() {
    let p = agy_perm();
    assert!((0..4).all(|row| row_hint(&p, &state(&p), row) == "Choose (Enter)"));
    let mcp = Permission {
        tool: "mcp__github__create_issue".into(),
        summary: String::new(),
        input_json: "{}".into(),
        reason: None,
        default_deny: false,
        options: Vec::new(),
    };
    assert_eq!(permission_title(&mcp), "Allow github · create_issue?");
}

#[test]
fn a_secret_part_says_its_answer_stays_hidden() {
    let mut token = ask("Paste your API token", &[], false, true);
    token.secret = true;
    let card = questions(RequestSource::CodexQuestion, vec![token]);
    let a = answering(&card, &state(&card), "");
    assert_eq!((a.placeholder.as_str(), a.label.as_str()), (SECRET_PLACEHOLDER, "Answer"));
    assert!(answering(&card, &state(&card), "hunter2").ready);
}
