//! The ⌘/ sheet's rows (`pane_keys`), naming who answers.

use ccm_domain::Provider;

pub const KEYS_TITLE: &str = "Keys in a chat session";

/// Each row's keys and what they do, in the sheet's order; the same for every CLI (an Agy before 1.5 queues a steer).
pub fn pane_keys(provider: Provider) -> Vec<(&'static str, String)> {
    let w = provider.who();
    vec![
        ("Enter", format!("Send, or steer the running reply: {w} reads it at its next step")),
        ("⌘Enter", format!("Queue while {w} works")),
        ("⌃Enter", "Interrupt and send now, or run the queued messages".into()),
        ("Shift+Enter, ⌥Enter, ⌃J", "A new line".into()),
        ("\\ then Enter", "A new line, in place of the \\".into()),
        ("↑ / ↓ in an empty box", "Take back queued messages, else step through your earlier messages".into()),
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
        ("⌥P", "Choose the model and effort".into()),
        ("⌘S", "Stash draft, or recall stashed prompts when empty".into()),
        ("⌥J", format!("Show what {w} runs in the background; ↑ / ↓ choose one, ⌘⌫ stops it")),
        ("⌥T, ⌥O", "Thinking and fast mode, as far as chat allows".into()),
        ("Any letter, ↑", "From the transcript: type or recall into the box".into()),
        ("⌘F", "Find in this session".into()),
        ("⌘J", "Show the workers this session spawned".into()),
        ("⇧⌘T", "Show this workspace's todos".into()),
        ("⌘T", "New Todos window".into()),
        ("⌘/", "This list".into()),
    ]
}
