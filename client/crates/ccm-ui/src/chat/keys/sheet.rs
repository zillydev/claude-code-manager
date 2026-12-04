//! The ⌘/ sheet's rows (`lib/chatKeys.ts` `PANE_KEYS`), naming who answers.

use ccm_domain::Provider;

pub const KEYS_TITLE: &str = "Keys in a chat session";

/// Each row's keys and what they do, in the sheet's order. Agy from 1.5 steers the running reply rather than queueing.
pub fn pane_keys(provider: Provider) -> Vec<(&'static str, String)> {
    let w = provider.who();
    let enter = match provider {
        Provider::Claude => format!("Send, or queue while {w} works"),
        Provider::Agy => format!("Send, or steer the reply while {w} works"),
    };
    vec![
        ("Enter", enter),
        ("Shift+Enter, ⌥Enter, ⌃J", "A new line".into()),
        ("\\ then Enter", "A new line, in place of the \\".into()),
        ("↑ / ↓ in an empty box", "Take back queued messages, else step through your earlier messages".into()),
        ("⌃Enter", "Send now: stop the reply and send what is queued".into()),
        ("Esc, ⌘.", "Stop the reply; the box keeps its text".into()),
        ("⌃C", "Stop the reply, from the box, the transcript, a card or a queued message".into()),
        ("PageUp / PageDown", "Scroll the transcript from the box".into()),
        ("↑ / ↓, Enter with a card up", "Choose an answer".into()),
        ("A number on the card (Shift+Tab)", "Choose that option at once".into()),
        ("Enter with a permission up", format!("Take the highlighted choice: Allow, or Deny on a card {w} marks to start there")),
        ("Text, then Enter with a card up", "Answer in your own words, or deny and say what to do instead".into()),
        ("Shift+Tab with a card up", format!("Choose on {w}'s question, keeping what's in the box")),
        ("Shift+Tab with messages queued", "Go to the queued messages; Enter edits one, Backspace withdraws it".into()),
        ("/ at the start", "Open the command menu; Enter runs a command, Tab completes it".into()),
        ("⌥P", model_row(provider).into()),
        ("⌥T, ⌥O", "Thinking and fast mode, as far as chat allows".into()),
        ("Any letter", "Types into the box from the transcript".into()),
        ("⌘F", "Find in this session".into()),
        ("⌘/", "This list".into()),
    ]
}

fn model_row(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Choose the model and effort",
        Provider::Agy => "Choose the model and mode",
    }
}
