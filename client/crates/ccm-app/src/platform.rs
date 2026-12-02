//! The desktop seams a headless run never touches: notification clicks.

use ccm_domain::SessionId;
use ccm_ui::State;
use rune::AppHandle;

/// A click on a notification posted under a session's id selects that session and brings the app forward.
/// rune-notify calls back off the UI thread, so the click travels through `AppHandle::update`.
pub fn on_notification_click(handle: AppHandle<State>) -> impl Fn(rune_notify::Click) + Send + Sync + 'static {
    move |click| {
        if let Ok(id) = SessionId::new(click.id) {
            handle.update(move |s, _| s.select(&id));
        }
        handle.open();
    }
}
