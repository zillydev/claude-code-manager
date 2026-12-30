//! New todo (N): a title, details, files, tags and where it goes. A `#word` in the title becomes a tag once a space ends
//! it, or as the todo is created.

use ccm_domain::backend::todos::{TodoCommand, TodoOutcome, TodoScope};
use rune::TextEdit;

use super::acts::{Asked, tag_of};
use super::{TodosState, field};

#[derive(Clone, Debug, Default)]
pub struct NewTodo {
    pub title: TextEdit,
    pub body: TextEdit,
    pub scope: TodoScope,
    pub tags: Vec<String>,
    /// Files to attach once it exists, by name.
    pub files: Vec<(String, Vec<u8>)>,
    pub error: Option<String>,
    sent: Option<u64>,
    /// Escape was pressed over something typed: a second one drops it.
    pub dropping: bool,
}

pub const NEW_TITLE: &str = "new-title";
pub const NEW_BODY: &str = "new-body";

impl NewTodo {
    fn on(scope: TodoScope) -> NewTodo {
        NewTodo { scope, title: field(true), ..NewTodo::default() }
    }

    pub fn typed(&self) -> bool {
        !self.title.text.trim().is_empty() || !self.body.text.trim().is_empty() || !self.files.is_empty()
    }

    pub fn saving(&self) -> bool {
        self.sent.is_some()
    }

    /// Turns every finished `#word` of the title into a tag as part of the keystroke that ended it: a step of its own would
    /// bring the word back on ⌘Z, to be taken again at once.
    fn take_tags(&mut self) {
        while let Some((gone, tag)) = ended_tag(&self.title.text) {
            let mut rest = self.title.text.clone();
            rest.replace_range(gone, "");
            self.title.amend_text(rest);
            if !self.tags.contains(&tag) {
                self.tags.push(tag);
            }
        }
    }
}

/// The tag `word` stands for: a `#` and a name the store takes. Anything else is a word of the title.
fn tag_in(word: &str) -> Option<String> {
    word.strip_prefix('#').filter(|name| name.starts_with(char::is_alphabetic)).and_then(tag_of)
}

/// The first `#word` of `typed` that a space ends: where it and that space stand, and its tag.
fn ended_tag(typed: &str) -> Option<(std::ops::Range<usize>, String)> {
    let mut at = 0;
    for piece in typed.split_inclusive(char::is_whitespace) {
        let word = piece.trim_end();
        if word.len() < piece.len()
            && let Some(tag) = tag_in(word)
        {
            return Some((at..at + piece.len(), tag));
        }
        at += piece.len();
    }
    None
}

/// `typed` without its `#words`, and those as tags.
pub(super) fn title_and_tags(typed: &str) -> (String, Vec<String>) {
    let (tags, words): (Vec<&str>, Vec<&str>) = typed.split_whitespace().partition(|word| tag_in(word).is_some());
    (words.join(" "), tags.into_iter().filter_map(tag_in).collect())
}

impl TodosState {
    pub fn open_new(&mut self) {
        self.close_menus();
        if self.new.is_none() {
            self.new = Some(NewTodo::on(self.filing_scope()));
        }
    }

    pub fn new_edited(&mut self) {
        if let Some(new) = &mut self.new {
            new.error = None;
            new.dropping = false;
            // Text an input method is still composing is not typed yet.
            if !new.title.is_composing() {
                new.take_tags();
            }
        }
    }

    /// Takes `tag` off the new todo.
    pub fn untag_new(&mut self, tag: &str) {
        if let Some(new) = self.new.as_mut().filter(|n| !n.saving()) {
            new.tags.retain(|t| t != tag);
        }
    }

    /// The new todo is on its way: what its dialog holds is what was sent, until the store answers.
    pub(super) fn adding(&self) -> bool {
        self.new.as_ref().is_some_and(NewTodo::saving)
    }

    /// Escape and a press outside: asked once before something typed goes.
    pub fn drop_new(&mut self) {
        match &mut self.new {
            Some(new) if new.saving() => {}
            Some(new) if new.typed() && !new.dropping => new.dropping = true,
            _ => self.new = None,
        }
    }

    /// Files it; `more` starts another in the same place.
    pub fn create(&mut self, more: bool) {
        let Some(new) = self.new.as_mut().filter(|n| n.sent.is_none()) else { return };
        let (title, typed) = title_and_tags(&new.title.text);
        if title.is_empty() {
            new.error = Some("Give it a title".to_owned());
            return;
        }
        let mut tags = new.tags.clone();
        tags.extend(typed.into_iter().filter(|t| !new.tags.contains(t)));
        let body = Some(new.body.text.trim().to_owned()).filter(|b| !b.is_empty());
        let command = TodoCommand::Add { parent: None, scope: new.scope.clone(), title, body, tags, after: Vec::new(), claim: false };
        let ask = self.ask(command, Asked::Add { more });
        if let Some(new) = &mut self.new {
            new.sent = Some(ask);
            new.error = None;
            new.dropping = false;
        }
    }

    pub(super) fn added(&mut self, ask: u64, more: bool, outcome: TodoOutcome) {
        let Some(new) = self.new.take_if(|n| n.sent == Some(ask)) else { return };
        match outcome {
            TodoOutcome::Saved { id, .. } => {
                self.filed = Some(new.scope.clone());
                for (name, bytes) in new.files {
                    self.attach_bytes(&id, name, bytes);
                }
                self.own_change(&id);
                self.say(format!("Added {id}"), false);
                // The store can answer before the snapshot that lists it: it is selected all the same, and shows once it is in.
                if !self.done {
                    self.select_listed(&id);
                    self.awaited = Some(id.clone()).filter(|id| self.item(id).is_none());
                }
                if more {
                    self.new = Some(NewTodo { tags: new.tags, ..NewTodo::on(new.scope) });
                }
            }
            TodoOutcome::Failed { error } => self.new = Some(NewTodo { sent: None, error: Some(error), ..new }),
            _ => self.new = Some(NewTodo { sent: None, ..new }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NewTodo, ended_tag, title_and_tags};

    #[test]
    fn words_after_a_hash_are_tags_and_the_rest_is_the_title() {
        let tagged = |typed: &str| title_and_tags(typed);
        assert_eq!(tagged("Fix the #Bug in resize #client"), ("Fix the in resize".to_owned(), vec!["bug".to_owned(), "client".to_owned()]));
        assert_eq!(tagged("Close #12 and C# work"), ("Close #12 and C# work".to_owned(), vec![]), "a number and a lone # are words");
    }

    /// A `#word` the store would refuse is a word of the title, typed or created, and stops none after it.
    #[test]
    fn a_word_that_is_no_tag_stays_in_the_title() {
        let typed = "Review #alpha, then #beta ";
        assert_eq!(ended_tag(typed).map(|(at, tag)| (&typed[at], tag)), Some(("#beta ", "beta".to_owned())));
        assert_eq!(title_and_tags("Review #alpha, then #beta"), ("Review #alpha, then".to_owned(), vec!["beta".to_owned()]));
    }

    #[test]
    fn a_tag_a_space_ends_leaves_the_title_and_the_caret_in_place() {
        assert_eq!(ended_tag("Fix #bu"), None, "still being typed");
        assert_eq!(ended_tag("Close #12 now"), None);
        let mut new = NewTodo { title: rune::TextEdit::new("Fix the #Bug tray #ui #bug "), ..NewTodo::default() };
        new.title.set_caret("Fix the #Bug tr".len());
        new.take_tags();
        assert_eq!((new.title.text.as_str(), new.title.range().1), ("Fix the tray ", "Fix the tr".len()));
        assert_eq!(new.tags, ["bug", "ui"], "each once");
    }
}
