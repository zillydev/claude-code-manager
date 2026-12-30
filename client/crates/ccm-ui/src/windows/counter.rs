//! A third headless kind with its own scalar codec and no catalog or session state.
use super::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Counter(pub u64);

impl Seed for Counter {
    type Controller = Self;
    fn build(self, _shared: Arc<Shared>, _key: WindowKey) -> Self {
        self
    }
    fn decode(value: &Value) -> Option<Self> {
        value.as_u64().map(Self)
    }
    fn encode(&self) -> Value {
        Value::from(self.0)
    }
}

impl WindowController for Counter {
    fn view(&self, _root: &WindowShell, _cx: &mut Cx<WindowShell>) -> El {
        rune::text(self.0.to_string()).key("count").on_press(|s: &mut WindowShell| s.counter_mut().0 = s.counter().0.saturating_add(1))
    }
    fn poll(&mut self, _now: f64, _tx: &mut Tx) -> bool {
        false
    }
    fn relaunch_state(&self) -> Option<Value> {
        Some(self.encode())
    }
}
