//! The desktop seams a headless run never touches: notification clicks.

use ccm_domain::SessionId;
use ccm_ui::Shared;
use std::sync::Arc;

/// A click on a notification posted under a session's id selects that session and brings the app forward.
/// rune-notify calls back off the UI thread, so the click travels through the live window registry.
pub fn on_notification_click(shared: Arc<Shared>) -> impl Fn(rune_notify::Click) + Send + Sync + 'static {
    move |click| {
        if let Ok(id) = SessionId::new(click.id) {
            shared.route_notification(id);
        }
    }
}
