//! Who owns the composer while a card with a secret question (Codex `isSecret`) waits. The box answers one secret
//! question at a time, masked; the text it held before (the draft, and any prompt handed back meanwhile) is parked for
//! the card and comes back only once the card is gone, so it is never masked, wiped or sent as an answer.
//!
//! | Now                     | The head card shows                        | Then                     | The box                        |
//! |-------------------------|--------------------------------------------|--------------------------|--------------------------------|
//! | Plain                   | a secret question `q` of card `c`          | Secret(`q`), parked: `c` | its text parked; empty, masked |
//! | Secret(`q`)             | another secret question `q'` (same card)   | Secret(`q'`)             | wiped, still masked            |
//! | Secret(`q`)             | a plain question of `c`                    | Parked(`c`)              | wiped, plain                   |
//! | Parked(`c`)             | a secret question of `c`                   | Secret(`q`)              | its text parked too; masked    |
//! | Secret or Parked(`c`)   | another card, or none                      | Plain (then as above)    | the parked text back ahead of what a plain box held |
//! | Secret or Parked(`c`)   | (texts handed back: a queue row's Edit)    | unchanged                | untouched; the texts parked    |
//! | Secret or Parked(`c`)   | (the session is left)                      | Plain                    | the parked text back           |

use crate::machines::queue::return_to_box;

/// The question on screen: the head card's id, its part, and whether that part takes a secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnScreen<'a> {
    pub card: &'a str,
    pub part: usize,
    pub secret: bool,
}

/// What the box becomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoxSet {
    pub text: String,
    pub secure: bool,
}

/// The parked text, and the card it waits out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Parked {
    card: String,
    text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SecretBox {
    /// The secret question the box answers: its card and part.
    secret: Option<(String, usize)>,
    parked: Option<Parked>,
}

impl SecretBox {
    /// The box answers a secret question, masked.
    pub fn masked(&self) -> bool {
        self.secret.is_some()
    }

    /// A card holds the box: its draft is parked.
    pub fn holds(&self) -> bool {
        self.parked.is_some()
    }

    /// What is stored as the box's draft: the parked text while a card holds it, else the box's own.
    pub fn draft<'a>(&'a self, box_text: &'a str) -> &'a str {
        self.parked.as_ref().map_or(box_text, |p| p.text.as_str())
    }

    /// The head card changed, or moved to another part; `box_text` is the box's text now.
    pub fn follow(&mut self, on: Option<OnScreen<'_>>, box_text: &str) -> Option<BoxSet> {
        let mut set = None;
        if self.parked.as_ref().is_some_and(|p| on.is_none_or(|o| o.card != p.card)) {
            set = self.leave(box_text);
        }
        let want = on.filter(|o| o.secret).map(|o| (o.card.to_owned(), o.part));
        if want == self.secret {
            return set;
        }
        if let Some((card, _)) = &want {
            // Plain text in the box as a secret question comes on screen waits with the draft.
            let plain = if self.masked() { String::new() } else { set.as_ref().map_or(box_text, |s| s.text.as_str()).to_owned() };
            let parked = self.parked.get_or_insert_with(|| Parked { card: card.clone(), text: String::new() });
            parked.text = return_to_box(&plain, &[std::mem::take(&mut parked.text)]);
        }
        self.secret = want;
        Some(BoxSet { text: String::new(), secure: self.masked() })
    }

    /// Texts handed back to the box (a queue row's Edit, a host's last prompts) while a card holds it are parked with
    /// the draft; `false` when nothing is parked and the box takes them itself.
    pub fn give_back(&mut self, texts: &[String]) -> bool {
        let Some(parked) = self.parked.as_mut() else { return false };
        parked.text = return_to_box(&parked.text, texts);
        true
    }

    /// The session is left, or its card is gone: the secret is wiped and the parked text comes back ahead of what a
    /// plain box held. `None` when nothing was parked.
    pub fn leave(&mut self, box_text: &str) -> Option<BoxSet> {
        let parked = self.parked.take()?;
        let plain = if self.secret.take().is_some() { "" } else { box_text };
        Some(BoxSet { text: return_to_box(plain, &[parked.text]), secure: false })
    }
}
