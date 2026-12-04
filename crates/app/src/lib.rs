mod activity;
mod agent_bridge;
mod agy_terminal;
mod cache_dir;
mod chat;
mod clipboard;
mod close_guard;
mod commands;
mod config;
mod dev_reload;
mod dock_name;
mod program_status;
mod session_link;
mod session_meta;
mod shared;
mod status_file;
mod terminal;
mod text_input;
mod win_id;
mod zed;
mod window;

use std::sync::Mutex;
use std::time::Duration;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{Emitter, Manager, WindowEvent};
use tauri_plugin_deep_link::DeepLinkExt;

/// Build the application menu: the standard macOS App/Edit/Window items
/// (installing a custom menu replaces the OS default, so the standard
/// clipboard/edit shortcuts must be re-declared) plus a custom New Window item.
fn build_menu(handle: &tauri::AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let app_menu = Submenu::with_items(
        handle,
        "App",
        true,
        &[
            &PredefinedMenuItem::about(handle, None, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::services(handle, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::hide(handle, None)?,
            &PredefinedMenuItem::hide_others(handle, None)?,
            &PredefinedMenuItem::show_all(handle, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &MenuItem::with_id(
                handle,
                "quit",
                format!("Quit {}", handle.package_info().name),
                true,
                Some("CmdOrCtrl+Q"),
            )?,
        ],
    )?;

    let new_window =
        MenuItem::with_id(handle, "new_window", "New Window", true, Some("CmdOrCtrl+N"))?;
    let file_menu = Submenu::with_items(
        handle,
        "File",
        true,
        &[&new_window, &PredefinedMenuItem::close_window(handle, None)?],
    )?;

    let edit_menu = Submenu::with_items(
        handle,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(handle, None)?,
            &PredefinedMenuItem::redo(handle, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::cut(handle, None)?,
            &PredefinedMenuItem::copy(handle, None)?,
            &PredefinedMenuItem::paste(handle, None)?,
            &PredefinedMenuItem::select_all(handle, None)?,
        ],
    )?;

    let window_menu = Submenu::with_items(
        handle,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(handle, None)?,
            &PredefinedMenuItem::fullscreen(handle, None)?,
        ],
    )?;

    let develop_menu;
    let mut menus: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> =
        vec![&app_menu, &file_menu, &edit_menu, &window_menu];
    if dev_reload::available() {
        develop_menu = dev_reload::menu(handle)?;
        menus.push(&develop_menu);
    }
    Menu::with_items(handle, &menus)
}

pub fn run() {
    text_input::plain_typing();
    let mode = agent_bridge::mode();
    let bridge = mode != agent_bridge::Mode::Off;
    let mut context = tauri::generate_context!();
    if bridge {
        agent_bridge::prepare(&mut context, mode);
    }
    let (poller_wake, poller_rx) = terminal::PollerWake::new();
    let mut builder = tauri::Builder::default();
    if bridge {
        builder = builder.plugin(agent_bridge::plugin(mode));
    }
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_deep_link::init())
        .manage(Mutex::new(session_link::LinkState::default()))
        .manage(Mutex::new(commands::WatcherState::default()))
        .manage(Mutex::new(terminal::TerminalState::default()))
        .manage(poller_wake)
        .manage(terminal::TeardownBarrier::default())
        .manage(terminal::PoolReleased::default())
        .manage(shared::Shared::new(claude_code_manager_core::store::DiscoverCache::from_dir(cache_dir::discover_cache_dir())))
        .manage(dev_reload::DevReloadState::default())
        .setup(move |app| {
            if bridge {
                agent_bridge::start(app, mode);
            }
            // Links arrive through the plugin; one that launched the app is also readable once here.
            let link_handle = app.handle().clone();
            app.deep_link().on_open_url(move |event| {
                for url in event.urls() {
                    session_link::handle_url(&link_handle, url.as_str());
                }
            });
            if let Ok(Some(urls)) = app.deep_link().get_current() {
                for url in urls {
                    session_link::handle_url(app.handle(), url.as_str());
                }
            }
            // Unbundled dev runs would otherwise show the binary name in the
            // Dock; no-op in release bundles and off macOS.
            if let Some(name) = app.config().product_name.as_deref() {
                dock_name::set_dev_dock_name(name);
            }
            // Before any window loads its metadata: a tab still pending when the app last stopped never bound.
            session_meta::drop_pending();
            agy_terminal::sweep_logs();
            dev_reload::restore_windows(app.handle());
            // One app-wide poller: every 3s, or sooner when a terminal changes, it refreshes the shared activity scan
            // and (only when the project dir's signature changes) re-discovers,
            // then broadcasts to ALL windows. Replaces each window polling on its
            // own, so N windows cost the same as one. Idle when no windows exist.
            let handle = app.handle().clone();
            // Last published status, so the file is rewritten only on change.
            let mut last_status: Option<status_file::StatusFile> = None;
            std::thread::spawn(move || loop {
                terminal::PollerWake::wait(&poller_rx, Duration::from_secs(3));
                if handle.webview_windows().is_empty() {
                    continue;
                }
                let Ok(roots) = commands::session_roots() else { continue };
                let now = terminal::now_secs();
                let mut outcome = handle.state::<shared::Shared>().poll(&roots, now);

                // Which sessions ccm is running itself. Known here (the poller
                // owns no state but can reach both pools), and nowhere else:
                // the activity scan only sees files, not processes.
                let (hosted_now, exits, closing) = handle
                    .state::<Mutex<terminal::TerminalState>>()
                    .lock()
                    .map(|mut g| (g.hosted(), g.exits(now), g.tearing_down()))
                    .unwrap_or_default();

                let cache = handle.state::<shared::Shared>();
                if !hosted_now.is_empty() || !exits.is_empty() {
                    activity::stamp_hosted(
                        &mut outcome.activity,
                        &hosted_now,
                        &exits,
                        || cache.sessions(&roots).unwrap_or_default(),
                        &roots,
                    );
                }
                activity::stamp_closing(&mut outcome.activity, &closing);
                cache.set_activity(outcome.activity);
                let sessions = cache.sessions(&roots).unwrap_or_default();
                let rows = cache.derive(&sessions, now);

                let _ = handle.emit("activity-updated", &rows);
                if outcome.sessions_changed {
                    let _ = handle.emit("sessions-changed", ());
                }

                // Publish the status file (opt-in). Here because this thread
                // already holds the freshest activity for the whole app;
                // `publish` no-ops unless the content actually changed.
                let path = status_file::status_path();
                if config::load().integrations.publish_status {
                    let hosted: std::collections::BTreeMap<String, Option<i64>> = hosted_now
                        .iter()
                        .map(|h| (h.session_id.clone(), win_id::window_id(&handle, &h.owner)))
                        .collect();
                    let next = status_file::desired_state(status_file::Inputs {
                        activity: &rows,
                        sessions: &sessions,
                        hosted: &hosted,
                        last_viewed: &cache.last_viewed(),
                        now,
                    });
                    if let Some(published) = status_file::publish(&path, next, last_status.as_ref())
                    {
                        last_status = Some(published);
                    }
                } else if last_status.take().is_some() {
                    // Just switched off — don't leave a snapshot behind that
                    // can no longer change.
                    status_file::unpublish(&path);
                }
            });
            Ok(())
        })
        .menu(build_menu)
        .on_menu_event(|app, event| {
            if event.id().as_ref() == "new_window" {
                window::spawn_window(app);
            } else if event.id().as_ref() == "quit" {
                close_guard::request_quit(app);
            } else if event.id().as_ref() == dev_reload::MENU_ID {
                dev_reload::start_rebuild(app);
            }
        })
        .on_window_event(|win, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                close_guard::on_close_requested(win, api);
            }
            if let WindowEvent::Focused(true) = event {
                session_link::focused(win.app_handle(), win.label());
            }
            // When a window is destroyed, drop its live-tail watcher (the tail
            // thread exits when the channel sender is dropped). A backstop for
            // hard closes where the frontend's stop_watching may not run.
            if let WindowEvent::Destroyed = event {
                session_link::forget_window(win.app_handle(), win.label());
                if let Some(state) = win.try_state::<Mutex<commands::WatcherState>>() {
                    if let Ok(mut guard) = state.lock() {
                        guard.forget_window(win.label());
                    }
                }
                // Kept before the lock goes, so a window that sees the host gone finds its texts.
                let handles = win
                    .try_state::<Mutex<terminal::TerminalState>>()
                    .and_then(|ts| {
                        ts.lock().ok().map(|mut g| {
                            let handles = g.take_window(win.label());
                            chat::returned::keep(&handles);
                            handles
                        })
                    })
                    .unwrap_or_default();
                if !handles.is_empty() {
                    let app = win.app_handle().clone();
                    let in_flight = app.state::<terminal::TeardownBarrier>().enter();
                    std::thread::spawn(move || {
                        let _in_flight = in_flight;
                        terminal::teardown(handles, Some(&app), std::time::Instant::now() + terminal::CLOSE_GRACE);
                    });
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::sessions::list_sessions,
            commands::files::folder_branch,
            commands::sessions::tool_names,
            commands::sessions::refresh_sessions,
            commands::sessions::resolve_branch_messages,
            commands::open::open_session,
            commands::open::stop_watching,
            commands::find::search_messages,
            commands::sessions::fork_session,
            commands::sessions::message_previews,
            commands::sessions::agent_efforts,
            commands::sessions::delete_session,
            commands::sessions::new_session,
            commands::files::path_exists,
            commands::files::read_image_file,
            commands::settings::get_config,
            commands::settings::set_config,
            commands::settings::get_session_meta,
            commands::settings::set_session_meta,
            commands::sessions::session_activity,
            commands::settings::set_last_viewed,
            commands::focus_window,
            commands::terminal::terminal_open,
            commands::terminal::terminal_input,
            commands::terminal::terminal_resize,
            commands::terminal::terminal_close,
            chat::commands::chat_send,
            chat::commands::chat_interrupt,
            chat::commands::chat_answer,
            chat::commands::chat_dismiss,
            chat::commands::chat_snapshot,
            chat::commands::chat_last_exit,
            chat::commands::chat_control,
            chat::commands::chat_info,
            chat::settings::chat_save_default,
            chat::commands::chat_take_returned,
            agy_terminal::check_agy_binary,
            zed::open_in_zed,
            clipboard::copy_text,
            clipboard::copy_image_png,
            close_guard::confirm_close,
            close_guard::confirm_quit,
            session_link::link_listener_ready,
            dev_reload::dev_rebuild,
            dev_reload::dev_take_view,
            dev_reload::dev_set_view,
        ])
        .build(context)
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            // Backstop for every exit path Tauri runs its loop for: no CLI is orphaned, and a window's teardown
            // already under way is waited for, all within one quit deadline.
            if let tauri::RunEvent::Exit = event {
                let quit_deadline = std::time::Instant::now() + Duration::from_millis(3500);
                let handles = app_handle
                    .try_state::<Mutex<terminal::TerminalState>>()
                    .and_then(|s| {
                        s.lock().ok().map(|mut g| {
                            let handles = g.take_all();
                            chat::returned::keep(&handles);
                            handles
                        })
                    })
                    .unwrap_or_default();
                terminal::teardown(handles, None, quit_deadline);
                app_handle.state::<terminal::TeardownBarrier>().wait_until(quit_deadline);
                // A status file outliving the app is worse than none: consumers
                // would keep believing a snapshot that can no longer change.
                status_file::unpublish(&status_file::status_path());
                // Tauri would exit 0 after this callback; scripts/dev.sh needs
                // the relaunch code, so run Tauri's cleanup and exit with it here.
                if app_handle.state::<dev_reload::DevReloadState>().relaunch_requested() {
                    app_handle.cleanup_before_exit();
                    std::process::exit(dev_reload::RELAUNCH_EXIT_CODE);
                }
            }
        });
}
