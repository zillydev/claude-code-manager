//! Element lookups shared by ccm-ui's in-process tests (over `Runtime::elements`) and ccm-app's binary tests (over
//! a `--tree` dump), so both read a laid-out tree by the same rules.

/// The parts of a laid-out element the lookups read.
pub struct Element {
    pub key: Option<String>,
    pub path: String,
    pub text: Option<String>,
    /// What it says to assistive tools: a dot's status, a glyph's meaning.
    pub label: Option<String>,
    /// The top edge and the width of its layout rect.
    pub top: f64,
    pub width: f64,
    /// Its first line's alphabetic baseline in window points, which only a `--tree` dump reports.
    #[allow(dead_code, reason = "only ccm-app's walks over a `--tree` dump read baselines")]
    pub baseline: Option<f64>,
    /// Still animating out, so no longer part of what the view shows.
    pub exiting: bool,
}

pub struct Elements(pub Vec<Element>);

impl Elements {
    fn live(&self) -> impl Iterator<Item = &Element> {
        self.0.iter().filter(|e| !e.exiting)
    }

    /// The live element whose own key is `key`.
    pub fn element(&self, key: &str) -> Option<&Element> {
        self.live().find(|e| e.key.as_deref() == Some(key))
    }

    pub fn has(&self, key: &str) -> bool {
        self.element(key).is_some()
    }

    /// The label of the element keyed `key` itself.
    pub fn label(&self, key: &str) -> Option<&str> {
        self.element(key)?.label.as_deref()
    }

    /// The text of the element keyed `key` itself.
    pub fn text(&self, key: &str) -> Option<&str> {
        self.element(key)?.text.as_deref()
    }

    /// Every live element below the element keyed `scope`, in tree order; none when nothing has that key.
    fn under(&self, scope: &str) -> impl Iterator<Item = &Element> {
        let inside = self.element(scope).map(|e| format!("{}/", e.path));
        self.live().filter(move |e| inside.as_ref().is_some_and(|p| e.path.starts_with(p)))
    }

    /// The text of the element keyed `child` under the element keyed `scope`.
    pub fn text_in(&self, scope: &str, child: &str) -> Option<&str> {
        self.under(scope).find(|e| e.key.as_deref() == Some(child))?.text.as_deref()
    }

    /// The first baseline of the element keyed `child` under the element keyed `scope`.
    #[allow(dead_code, reason = "only ccm-app's walks over a `--tree` dump read baselines")]
    pub fn baseline_in(&self, scope: &str, child: &str) -> Option<f64> {
        self.under(scope).find(|e| e.key.as_deref() == Some(child))?.baseline
    }

    /// The label of the element keyed `child` under the element keyed `scope`.
    pub fn label_in(&self, scope: &str, child: &str) -> Option<&str> {
        self.under(scope).find(|e| e.key.as_deref() == Some(child))?.label.as_deref()
    }

    pub fn width(&self, key: &str) -> Option<f64> {
        Some(self.element(key)?.width)
    }

    /// Every text drawn under the element keyed `scope`, in tree order.
    pub fn texts_under(&self, scope: &str) -> Vec<&str> {
        self.under(scope).filter_map(|e| e.text.as_deref()).collect()
    }

    /// The session rows' ids, top to bottom.
    pub fn session_rows(&self) -> Vec<String> {
        let mut rows: Vec<(f64, String)> =
            self.live().filter_map(|e| Some((e.top, e.key.as_deref()?.strip_prefix("session:")?.to_owned()))).collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        rows.into_iter().map(|(_, id)| id).collect()
    }
}
