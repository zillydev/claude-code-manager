//! A headless controller exercising native lifecycle, text input and lazy row remounts.
use super::*;
use rune::{TextEdit, col, text};
use std::borrow::Cow;

#[derive(Default, Clone, Debug, PartialEq)]
pub struct InspectorSeed(pub String);

pub struct Inspector {
    shared: Arc<Shared>,
    query: TextEdit,
    pub selected: Option<usize>,
    pub width: f32,
    version: u64,
    pub catalog: crate::state::TodoCatalog,
    pub redraws: std::cell::Cell<u64>,
}

impl Seed for InspectorSeed {
    type Controller = Inspector;
    fn decode(v: &Value) -> Option<Self> {
        Some(Self(v.get("query")?.as_str()?.to_owned()))
    }
    fn encode(&self) -> Value {
        serde_json::json!({"query":self.0})
    }
    fn build(self, shared: Arc<Shared>, _: WindowKey) -> Inspector {
        Inspector {
            shared,
            query: TextEdit::new(self.0),
            selected: None,
            width: 0.,
            version: 0,
            catalog: Default::default(),
            redraws: Default::default(),
        }
    }
}

impl WindowController for Inspector {
    fn view(&self, _root: &WindowShell, cx: &mut Cx<WindowShell>) -> El {
        self.redraws.set(self.redraws.get() + 1);
        let t = crate::tokens::theme(&self.shared.config(), cx.system_dark());
        let input = rune::text_input(&self.query, t.font.control)
            .key("query")
            .label("Filter")
            .on_edit(|w: &mut WindowShell| &mut w.inspector_mut().query)
            .on_input_change(|w: &mut WindowShell, _| w.inspector_mut().version += 1);
        let rows = col()
            .key("inspector-rows")
            .w_full()
            .growth(crate::tokens::motion::STILL_GROWTH)
            .virtual_rows(
                300,
                t.row_h,
                |_: &WindowShell, i| Cow::Owned(format!("entry-{i}")),
                |w: &WindowShell, i| {
                    let title = format!("{} {i}", w.inspector().query.text);
                    text(title).key(format!("entry-{i}")).on_press(move |w: &mut WindowShell| w.inspector_mut().selected = Some(i))
                },
            )
            .virtual_rows_version(self.version);
        col()
            .key("inspector")
            .w_full()
            .h_full()
            .fill(t.p.bg)
            .on_key_preview(WindowShell::preview)
            .on_layout_tx(|w: &mut WindowShell, [_, _, width, _], tx| {
                w.inspector_mut().width = width;
                tx.live_only();
            })
            .child(input)
            .child(crate::views::parts::scrolling(
                col().key("inspector-list").w_full().grow(crate::tokens::size::FILL).min_h(crate::tokens::size::ZERO).child(rows),
                &t,
            ))
    }
    fn poll(&mut self, _now: f64, _tx: &mut Tx) -> bool {
        self.catalog.refresh(&self.shared)
    }
    fn relaunch_state(&self) -> Option<Value> {
        Some(InspectorSeed(self.query.text.clone()).encode())
    }
}

impl Inspector {
    pub fn relaunch_query(&self) -> &str {
        &self.query.text
    }
}
