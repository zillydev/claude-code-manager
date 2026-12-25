//! `Command::GlobalFind`: the store's request for the query, its dates in the OS's local time, run over the listed
//! sessions.

use ccm_domain::Event;
use ccm_domain::backend::find::FindPage;

use crate::store::search_request;

use super::client::Shared;

impl Shared {
    pub(super) fn global_find(&self, query: &str, page: u32, resolved: Option<(u64, Option<i64>, Option<i64>)>) {
        let parsed = search_request(
            query,
            page,
            |at| if resolved.is_some() { 0 } else { (self.offset_at)(at) },
            || self.meta.load().map(|s| s.doc).map_err(|e| format!("reading the tags and bookmarks: {e}")),
        );
        let found = match parsed {
            Ok(Some(mut request)) => {
                if let Some((_, after, before)) = resolved {
                    request.newest_first = true;
                    request.after = after;
                    request.before = before;
                }
                if request.select.project.is_some() {
                    request.select.registry = self.sync_projects();
                }
                // Finds in a session written since the last pass too.
                self.refresh(false);
                self.store.search(&self.rows(), &request)
            }
            Ok(None) => FindPage { query: query.to_owned(), page, hits: Vec::new(), truncated: false },
            Err(errors) => {
                return self.push([match resolved {
                    Some((request_id, ..)) => Event::MachineFind { request_id, result: Err(errors) },
                    None => Event::FindRefused { errors },
                }]);
            }
        };
        self.push([match resolved {
            Some((request_id, ..)) => Event::MachineFind { request_id, result: Ok(found) },
            None => Event::FindResults(found),
        }]);
    }
}
