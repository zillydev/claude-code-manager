//! The Bookmarks tab: every listed session's bookmarks from the meta, with previews the shared catalog asks for once
//! (only for bookmarks it has none of or whose ask failed, and dropped with the bookmark). Opening one, like opening a find hit, shows its
//! session here and leaves the message to scroll to once the transcript draws.

use ccm_domain::SessionId;

use super::State;
use super::sidebar::Tab;

impl State {
    /// Shows `session` in this window, to be scrolled to `message`; the sidebar stays on its tab. Like any open, it shows
    /// the current branch, so a rewound branch's view of the session goes back to the tip first.
    pub fn open_at(&mut self, session: &SessionId, message: String) {
        let shown = self.active.as_ref() == Some(session);
        self.select(session);
        if shown && self.transcript.branched() {
            self.open_transcript();
        }
        self.scroll_target = Some((session.clone(), message.clone()));
        self.jump_to(message);
    }

    /// The message the open session should scroll to once its transcript draws.
    pub fn scroll_target(&self) -> Option<(&SessionId, &str)> {
        self.scroll_target.as_ref().map(|(s, m)| (s, m.as_str()))
    }

    /// While the Bookmarks tab shows, the previews it lacks are asked for, and on `retry` those whose ask failed.
    pub(super) fn want_previews(&self, retry: bool) {
        if self.sidebar.tab == Tab::Bookmarks {
            self.shared.want_previews(None, retry);
        }
    }
}
