//! What every row builder draws with besides its row: the theme, the Markdown looks built from it, the appearance mode
//! and the reading column's width. Builders take a row and this, never the window's `State`, so a turn can be built
//! again in another runtime (Copy as image) from a snapshot of the two.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use ccm_domain::appearance::Mode;
use ccm_domain::backend::chat::ModelChoice;

use crate::state::transcript::Row;
use crate::tokens::markdown::{Styles, styles};
use crate::tokens::transcript::COUNT_MAX;
use crate::tokens::{Chat, Theme};
use crate::transcript::tables::Tables;

#[derive(Clone, Debug)]
pub struct RowCtx {
    pub t: Theme,
    pub c: Chat,
    pub md: Arc<Styles>,
    pub mode: &'static Mode,
    /// The reading column's width once the scroll has laid out: a wide table sizes its columns in it.
    pub text_w: Option<f32>,
    /// Each table-holding source's width-independent layout, kept across width changes.
    pub tables: Rc<Tables>,
    /// The shown session's CLI's listed models, so reply headers resolve wire ids to their display names.
    pub models: Arc<[ModelChoice]>,
    /// Changes whenever anything above but the width does.
    rev: u64,
}

impl RowCtx {
    pub fn new(t: &Theme, mode: &'static Mode, text_w: Option<f32>, tables: Rc<Tables>, models: &[ModelChoice]) -> RowCtx {
        let md = styles(t);
        let mut h = DefaultHasher::new();
        (md.theme_rev, mode).hash(&mut h);
        models.len().hash(&mut h);
        for m in models {
            (&m.id, &m.label, &m.resolved).hash(&mut h);
        }
        RowCtx { t: *t, c: t.chat(), md, mode, text_w, tables, models: Arc::from(models), rev: h.finish() }
    }

    /// The memo version `row`'s body builds under: the row's and the context's revisions, and the width only for a row
    /// that may hold a table, so dragging the sidebar or resizing the window rebuilds just those.
    pub fn version(&self, row: &Row) -> (u64, u64, Option<u32>) {
        (row.rev, self.rev, self.text_w.filter(|_| row.tables).map(|w| w.to_bits()))
    }
}

/// A small badge's count: past `COUNT_MAX` it says only that there are more.
pub fn count_label(n: usize) -> String {
    if n > COUNT_MAX { format!("{COUNT_MAX}+") } else { n.to_string() }
}
