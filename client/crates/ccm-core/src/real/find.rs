//! `Command::GlobalFind`: the store's request for the query, its dates in the OS's local time, run over the listed
//! sessions.

use ccm_domain::Event;
use ccm_domain::backend::find::FindPage;

use crate::store::search_request;

use super::shared::Shared;

impl Shared {
    pub(super) fn global_find(&self, query: &str, page: u32) {
        let parsed = search_request(query, page, &*self.offset_at, || {
            self.meta.load().map(|s| s.doc).map_err(|e| format!("reading the tags and bookmarks: {e}"))
        });
        let found = match parsed {
            Ok(Some(request)) => {
                // Finds in a session written since the last pass too.
                self.refresh(false);
                self.store.search(&self.rows(), &request)
            }
            Ok(None) => FindPage { query: query.to_owned(), page, hits: Vec::new(), truncated: false },
            Err(errors) => return self.push([Event::FindRefused { errors }]),
        };
        self.push([Event::FindResults(found)]);
    }
}
