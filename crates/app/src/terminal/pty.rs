use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use base64::Engine;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use super::launch::Launch;
use super::pool::{is_pending, TerminalState};
use super::teardown::teardown;
use super::{now_secs, wake_poller};
use crate::program_status::{self, Osc, ProgramStatus};
use claude_code_manager_core::store::Provider;

/// A live PTY: master (resize), writer (input), child (kill), and the window
/// label that owns it. Keyed by `pty_key`, which never changes; the session it
/// runs can (a pending `agy` binds to its conversation).
pub struct PtyHandle {
    pub(super) pty_key: String,
    pub(super) session_id: String,
    /// The reader's copy of `session_id`, for the exit it reports. Lock order: `TerminalState` first.
    pub(super) shared_session_id: Arc<Mutex<String>>,
    /// The `pending:<nonce>` it was started under, so a close by that id still finds it after the bind.
    pub(super) pending_id: Option<String>,
    pub(super) provider: Provider,
    /// A fresh `agy`'s `--log-file`, removed once the process is reaped.
    pub(super) log_file: Option<PathBuf>,
    /// Stops the bind watch of a pending `agy`.
    pub(super) bind_stop: Arc<AtomicBool>,
    pub(super) master: Box<dyn MasterPty + Send>,
    /// Shared with the reader, which answers claude's terminal probes on it.
    pub(super) writer: Arc<Mutex<Box<dyn Write + Send>>>,
    pub(super) child: Box<dyn Child + Send + Sync>,
    pub(super) owner: String,
    /// Epoch seconds the CLI last produced output that was its own doing (a
    /// `BUSY_MIN_BYTES` burst not caused by user input). Stamped by the reader.
    pub(super) last_busy: Arc<AtomicI64>,
    /// Epoch seconds of the user's last keystroke or resize on this PTY, so the
    /// reader can tell an echo repaint from the CLI actually saying something.
    pub(super) last_input: Arc<AtomicI64>,
    /// Epoch seconds of the user's last Esc / Ctrl-C — the keystroke Claude
    /// Code defines as "stop". Esc before the first token leaves no trace in
    /// the session file; this is the only witness.
    pub(super) last_interrupt: Arc<AtomicI64>,
    /// Epoch seconds of the first Enter, after which a pending `agy` has a conversation to bind to.
    pub(super) first_enter: Arc<AtomicI64>,
    /// The CLI's own state report (`OSC 7501`), once it has sent one.
    pub(super) program: Arc<Mutex<Option<ProgramStatus>>>,
    pub(super) cwd: String,
    /// Epoch seconds of the spawn.
    pub(super) started_at: i64,
}

/// Bytes within a second that mean "claude is working", not "the TUI twitched".
///
/// A parked TUI is not silent: it repaints its footer now and then, measured at
/// 42 and 79 bytes, twice in 75 seconds of sitting at the prompt. Treating any
/// output as work therefore left a session parked on a question reading as busy
/// forever. Working output is an order of magnitude bigger — a spinner with a
/// ticking elapsed counter, plus streamed text — so volume, not mere presence,
/// is what separates them. 256 leaves ~3x headroom over the loudest idle
/// repaint and ~4x under the quietest working second.
pub const BUSY_MIN_BYTES: usize = 256;

/// Output within this window after a keystroke or resize is the TUI answering
/// the user (echo, a question card repaint), not claude working.
pub const INPUT_ECHO_SECS: i64 = 2;

/// Rolling per-second byte count behind the busy stamp: a burst split across
/// several reads still counts as one, since reads arrive in chunks of whatever
/// the kernel had, not in tidy seconds.
struct BusyWindow {
    second: i64,
    bytes: usize,
}

impl BusyWindow {
    fn new(now: i64) -> Self {
        BusyWindow { second: now, bytes: 0 }
    }

    /// Feed one read. True once this second's output looks like claude working:
    /// loud enough to be more than a footer twitch, and not an echo of input.
    fn feed(&mut self, now: i64, n: usize, last_input: i64) -> bool {
        if now.saturating_sub(last_input) < INPUT_ECHO_SECS {
            return false; // the user caused this repaint, whatever its size
        }
        if now != self.second {
            *self = BusyWindow::new(now);
        }
        self.bytes += n;
        self.bytes >= BUSY_MIN_BYTES
    }
}

/// A bare Esc or Ctrl-C. xterm.js delivers each key event as one write, so
/// an arrow key (`ESC [ A`) or Alt-chord (`ESC x`) never matches.
pub fn is_interrupt_keystroke(data: &[u8]) -> bool {
    data == b"\x1b" || data == b"\x03"
}

/// One terminal to start: which window, under what key, for which session, and what to run.
pub struct Spawn {
    pub label: String,
    pub pty_key: String,
    pub session_id: String,
    pub provider: Provider,
    pub cwd: String,
    pub rows: u16,
    pub cols: u16,
    pub launch: Launch,
}

/// Spawn a CLI under a PTY; stream its output to the window as base64 `terminal-output` events; emit
/// `terminal-exit` on EOF, and release the session if the process ended on its own.
pub fn spawn_terminal(app: AppHandle, spec: Spawn) -> std::io::Result<PtyHandle> {
    let Spawn { label, pty_key, session_id, provider, cwd, rows, cols, launch } = spec;
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
        .map_err(|e| std::io::Error::other(e.to_string()))?;

    let mut cmd = CommandBuilder::new(&launch.argv[0]);
    for a in &launch.argv[1..] {
        cmd.arg(a);
    }
    cmd.cwd(&cwd);
    // Repair PATH for Finder/Dock launches (see `find_program`); overrides
    // only PATH, leaving HOME and the rest of the inherited env intact.
    if let Some(path) = &launch.path {
        cmd.env("PATH", path);
    }
    // Pin TERM/COLORTERM to the frontend emulator (xterm.js). A Finder/Dock launch
    // inherits neither, so CLIs fall back to little/no color; xterm-256color
    // terminfo is universally present and xterm.js renders 24-bit truecolor.
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    for k in &launch.env_remove {
        cmd.env_remove(k);
    }
    for (k, v) in &launch.env {
        cmd.env(k, v);
    }

    let started_at = now_secs();
    let child =
        pair.slave.spawn_command(cmd).map_err(|e| std::io::Error::other(e.to_string()))?;
    drop(pair.slave);

    let mut reader =
        pair.master.try_clone_reader().map_err(|e| std::io::Error::other(e.to_string()))?;
    let writer = pair.master.take_writer().map_err(|e| std::io::Error::other(e.to_string()))?;
    let writer = Arc::new(Mutex::new(writer));

    let owner = label.clone();
    // The TUI repaints both when the CLI talks and when the user pokes it, so
    // work = a loud burst NOT attributable to recent input (see BusyWindow).
    let last_busy = Arc::new(AtomicI64::new(0));
    // Spawn counts as input: the boot paint answers the user opening the tab.
    let last_input = Arc::new(AtomicI64::new(now_secs()));
    let last_interrupt = Arc::new(AtomicI64::new(0));
    let stamp = Arc::clone(&last_busy);
    let input_at = Arc::clone(&last_input);
    let program = Arc::new(Mutex::new(None));
    let reported = Arc::clone(&program);
    let replies = Arc::clone(&writer);
    let shared_session_id = Arc::new(Mutex::new(session_id.clone()));
    let exiting_id = Arc::clone(&shared_session_id);
    let key = pty_key.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut window = BusyWindow::new(now_secs());
        let mut scanner = program_status::Scanner::default();
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let now = now_secs();
                    if window.feed(now, n, input_at.load(Ordering::Relaxed)) {
                        stamp.store(now, Ordering::Relaxed);
                    }
                    for osc in scanner.feed(&buf[..n]) {
                        match osc {
                            Osc::Probe => {
                                if let Ok(mut w) = replies.lock() {
                                    let _ = w.write_all(program_status::PROBE_REPLY);
                                    let _ = w.flush();
                                }
                            }
                            Osc::Report(r) => {
                                if let Ok(mut p) = reported.lock() {
                                    program_status::apply(&mut p, &r, now);
                                }
                                wake_poller(&app);
                            }
                        }
                    }
                    let data = base64::engine::general_purpose::STANDARD.encode(&buf[..n]);
                    let _ = app.emit_to(label.as_str(), "terminal-output", json!({ "ptyKey": key, "data": data }));
                }
            }
        }
        let sid = exiting_id.lock().map(|s| s.clone()).unwrap_or_default();
        let _ = app.emit_to(label.as_str(), "terminal-exit", json!({ "ptyKey": key, "sessionId": sid }));
        // Still pooled: the CLI exited on its own, so nothing else will reap it. A PTY a close took out of
        // the pool is reaped and released by that close.
        let own_exit = app
            .try_state::<Mutex<TerminalState>>()
            .and_then(|s| s.lock().ok().and_then(|mut g| g.take(&key)));
        if let Some(h) = own_exit {
            teardown(vec![h], Some(&app), Instant::now());
        }
    });

    let pending_id = is_pending(&session_id).then(|| session_id.clone());
    Ok(PtyHandle {
        pty_key,
        session_id,
        shared_session_id,
        pending_id,
        provider,
        log_file: launch.log_file,
        bind_stop: Arc::new(AtomicBool::new(false)),
        master: pair.master,
        writer,
        child,
        owner,
        last_busy,
        last_input,
        last_interrupt,
        first_enter: Arc::new(AtomicI64::new(0)),
        program,
        cwd,
        started_at,
    })
}

impl PtyHandle {
    /// What a pending `agy`'s bind watch reads: its log, its first Enter, and when to stop.
    pub fn bind_inputs(&self) -> (Option<PathBuf>, Arc<AtomicI64>, Arc<AtomicBool>) {
        (self.log_file.clone(), Arc::clone(&self.first_enter), Arc::clone(&self.bind_stop))
    }
    pub fn started_at(&self) -> i64 {
        self.started_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_code_manager_core::session::status::BUSY_QUIET_SECS;

    /// Per-second byte counts measured off a real `claude` TUI under a PTY.
    /// A turn is bursty — kilobyte repaints separated by seconds of silence —
    /// and once it ends the TUI only repaints its footer, twice in 75 seconds.
    const WORKING_TRACE: &[usize] = &[81, 2618, 0, 0, 1374, 264, 120, 1950, 0, 0, 1024, 1457];
    const IDLE_TRACE: &[usize] = &[0, 0, 0, 42, 0, 79, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    /// Seconds at which a trace would stamp the session busy. `inputs` are the
    /// seconds the user typed (or resized) — output near them is echo.
    fn busy_seconds(trace: &[usize], from: i64, inputs: &[i64]) -> Vec<i64> {
        let mut w = BusyWindow::new(from);
        (0..trace.len() as i64)
            .filter(|i| {
                let now = from + i;
                let last_input = inputs.iter().copied().filter(|t| *t <= now).max().unwrap_or(i64::MIN);
                trace[*i as usize] > 0 && w.feed(now, trace[*i as usize], last_input)
            })
            .map(|i| from + i)
            .collect()
    }

    #[test]
    fn an_idle_tui_never_looks_busy() {
        assert!(busy_seconds(IDLE_TRACE, 0, &[]).is_empty(), "a footer repaint read as work");
        // Worst case: a whole idle stretch arriving inside one second.
        let total: usize = IDLE_TRACE.iter().sum();
        assert!(!BusyWindow::new(0).feed(0, total, i64::MIN), "{total}B of idle repaints read as work");
    }

    #[test]
    fn a_working_tui_stays_busy_across_its_silent_gaps() {
        let busy = busy_seconds(WORKING_TRACE, 0, &[]);
        assert!(!busy.is_empty(), "a whole turn went unnoticed");
        // Not every working second crosses the bar (that 120B repaint doesn't);
        // what matters is that no gap between stamps outlasts the hold, or the
        // indicator would blink out mid-turn.
        let longest = busy.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
        assert!(longest < BUSY_QUIET_SECS, "{longest}s between stamps drops the dot mid-turn");
        // And the turn's end is what clears it, within the hold.
        assert_eq!(*busy.last().unwrap(), 11);
    }

    #[test]
    fn a_burst_split_across_reads_still_counts() {
        let mut w = BusyWindow::new(7);
        // 1kB arriving as four reads inside one second: reads are chunks, not seconds.
        let quiet = i64::MIN;
        assert!(w.feed(7, 64, quiet) || w.feed(7, 64, quiet) || w.feed(7, 64, quiet) || w.feed(7, 64, quiet));
        // …and the count does not leak into the next second.
        assert!(!w.feed(8, 79, quiet));
    }

    #[test]
    fn toggling_a_parked_question_never_looks_like_work() {
        // Arrow keys through an AskUserQuestion card: every kilobyte repaint
        // lands the same second as the keystroke that caused it. However long
        // the user browses the options, claude is still just waiting.
        let inputs: Vec<i64> = (0..30).step_by(2).collect();
        let mut trace = [0usize; 30];
        for t in inputs.iter() {
            trace[*t as usize] = 1500;
        }
        assert!(busy_seconds(&trace, 0, &inputs).is_empty(), "an echo repaint read as work");
    }

    #[test]
    fn answering_a_question_reads_as_work_once_the_echo_window_passes() {
        // Enter at t=0, claude streams from t=0 on. The first INPUT_ECHO_SECS
        // are indistinguishable from echo; everything after must count.
        let trace = [1500usize; 10];
        let busy = busy_seconds(&trace, 0, &[0]);
        assert_eq!(busy.first().copied(), Some(INPUT_ECHO_SECS), "work never attributed to claude");
        // The gap until then stays within the hold, so the dot never drops.
        const { assert!(INPUT_ECHO_SECS < BUSY_QUIET_SECS) }
    }

    #[test]
    fn only_a_bare_esc_or_ctrl_c_counts_as_an_interrupt() {
        assert!(is_interrupt_keystroke(b"\x1b"));
        assert!(is_interrupt_keystroke(b"\x03"));
        // xterm.js delivers one key event per write, so these are never "Esc".
        assert!(!is_interrupt_keystroke(b"\x1b[A"), "arrow key");
        assert!(!is_interrupt_keystroke(b"\x1b\r"), "alt-enter");
        assert!(!is_interrupt_keystroke(b"\x1b[200~x\x1b[201~"), "bracketed paste");
        assert!(!is_interrupt_keystroke(b"y"));
    }

    #[test]
    fn typing_while_claude_works_keeps_the_dot_lit() {
        // Queueing a message mid-turn: keystrokes pepper the stream, but the
        // spinner keeps painting in the pauses, and pauses longer than the echo
        // window re-stamp before the hold runs out.
        let trace = [900usize; 20];
        let inputs = [0, 1, 2, 6, 7, 12, 13];
        let busy = busy_seconds(&trace, 0, &inputs);
        let mut last = 0;
        for t in busy {
            assert!(t - last < BUSY_QUIET_SECS, "{}s unstamped drops the dot mid-turn", t - last);
            last = t;
        }
        assert!(20 - last < BUSY_QUIET_SECS);
    }
}
