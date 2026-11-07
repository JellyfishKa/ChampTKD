//! The hall's board window: which monitor it goes to, and the watch that puts it there.
//!
//! The rule is pure (`board_placement`); the watch polls the monitors every `WATCH_MS` and moves
//! the window only when the placement changes, so a TV unplugged and plugged back in takes the
//! board back without the operator doing anything.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

pub const BOARD_LABEL: &str = "board";
/// How often the monitors are looked at.
pub const WATCH_MS: u64 = 2_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub name: String,
    pub primary: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    Hidden,
    On { name: String },
}

/// Chosen monitor if connected; else the first non-primary; else Hidden, or the primary while a
/// preview is on.
pub fn board_placement(monitors: &[MonitorInfo], chosen: Option<&str>, preview: bool) -> Placement {
    let on = |m: &MonitorInfo| Placement::On {
        name: m.name.clone(),
    };
    if let Some(m) = chosen.and_then(|c| monitors.iter().find(|m| m.name == c)) {
        return on(m);
    }
    if let Some(m) = monitors.iter().find(|m| !m.primary) {
        return on(m);
    }
    if preview {
        if let Some(m) = monitors.iter().find(|m| m.primary).or(monitors.first()) {
            return on(m);
        }
    }
    Placement::Hidden
}

/// What the operator asked of the board, and where the watch last put it.
#[derive(Debug, Default)]
struct Wanted {
    chosen: Option<String>,
    preview: bool,
    /// `None` makes the watch apply the placement again even when it has not changed.
    applied: Option<Placement>,
}

/// The board's part of the application state, shared by the commands and the watch.
pub struct BoardControl {
    wanted: Mutex<Wanted>,
    wake: Sender<()>,
    woken: Mutex<Option<Receiver<()>>>,
}

impl BoardControl {
    pub fn new(chosen: Option<String>) -> BoardControl {
        let (wake, woken) = mpsc::channel();
        BoardControl {
            wanted: Mutex::new(Wanted {
                chosen,
                ..Wanted::default()
            }),
            wake,
            woken: Mutex::new(Some(woken)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Wanted> {
        self.wanted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The operator chose a monitor (`None`: the first that is not the main one). Applied at once.
    pub fn choose(&self, name: Option<String>) {
        let mut wanted = self.lock();
        wanted.chosen = name;
        wanted.applied = None;
        drop(wanted);
        let _ = self.wake.send(());
    }

    /// The board in a window on the main screen when there is no other. Applied at once.
    pub fn preview(&self, on: bool) {
        let mut wanted = self.lock();
        wanted.preview = on;
        wanted.applied = None;
        drop(wanted);
        let _ = self.wake.send(());
    }

    /// The board window was closed: it stays hidden until the operator asks for it again or the
    /// monitors change. A preview ends with it.
    pub fn closed(&self) {
        let mut wanted = self.lock();
        wanted.preview = false;
        wanted.applied = Some(Placement::Hidden);
    }

    /// The monitor the board is on now.
    pub fn shown_on(&self) -> Option<String> {
        match &self.lock().applied {
            Some(Placement::On { name }) => Some(name.clone()),
            _ => None,
        }
    }
}

/// A monitor with no name is known by its position.
fn monitor_name(m: &tauri::Monitor) -> String {
    m.name()
        .cloned()
        .unwrap_or_else(|| format!("{},{}", m.position().x, m.position().y))
}

/// The monitors connected now; none when they cannot be read.
pub fn monitors(app: &AppHandle) -> Vec<MonitorInfo> {
    let primary = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| monitor_name(&m));
    let all = app.available_monitors().unwrap_or_else(|e| {
        tracing::warn!("cannot list the monitors: {e}");
        Vec::new()
    });
    all.iter()
        .map(|m| {
            let name = monitor_name(m);
            MonitorInfo {
                primary: primary.as_ref() == Some(&name),
                x: m.position().x,
                y: m.position().y,
                width: m.size().width,
                height: m.size().height,
                name,
            }
        })
        .collect()
}

/// On another monitor the board fills it; on the main one it is a window beside the operator's
/// screen, which it must never cover.
fn apply(window: &WebviewWindow, placement: &Placement, monitors: &[MonitorInfo]) {
    let target = match placement {
        Placement::Hidden => None,
        Placement::On { name } => monitors.iter().find(|m| &m.name == name),
    };
    let Some(m) = target else {
        let _ = window.hide();
        return;
    };
    let _ = window.set_fullscreen(false);
    if m.primary {
        let _ = window.set_decorations(true);
        let _ = window.set_size(PhysicalSize::new(m.width / 2, m.height / 2));
        let _ = window.set_position(PhysicalPosition::new(
            m.x + i32::try_from(m.width / 4).unwrap_or(0),
            m.y + i32::try_from(m.height / 4).unwrap_or(0),
        ));
    } else {
        let _ = window.set_decorations(false);
        let _ = window.set_position(PhysicalPosition::new(m.x, m.y));
        let _ = window.set_fullscreen(true);
    }
    let _ = window.show();
}

/// Starts the watch on its own thread. It ends when the application state is gone.
pub fn watch(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("board-watch".into())
        .spawn(move || {
            let control = app.state::<crate::commands::AppState>().board();
            let Some(woken) = control.woken.lock().ok().and_then(|mut w| w.take()) else {
                return;
            };
            loop {
                let Some(window) = app.get_webview_window(BOARD_LABEL) else {
                    tracing::warn!("the board window is missing");
                    return;
                };
                let monitors = monitors(&app);
                let mut wanted = control.lock();
                let placement =
                    board_placement(&monitors, wanted.chosen.as_deref(), wanted.preview);
                if wanted.applied.as_ref() != Some(&placement) {
                    tracing::info!("the board goes to {placement:?}");
                    wanted.applied = Some(placement.clone());
                    drop(wanted);
                    apply(&window, &placement, &monitors);
                } else {
                    drop(wanted);
                }
                match woken.recv_timeout(Duration::from_millis(WATCH_MS)) {
                    Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
    if let Err(e) = spawned {
        tracing::error!("cannot start the board's monitor watch: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, primary: bool) -> MonitorInfo {
        MonitorInfo {
            name: name.into(),
            primary,
            x: if primary { 0 } else { 1920 },
            y: 0,
            width: 1920,
            height: 1080,
        }
    }
    fn on(name: &str) -> Placement {
        Placement::On { name: name.into() }
    }

    #[test]
    fn board_placement_chosen_wins() {
        let all = [
            monitor("laptop", true),
            monitor("projector", false),
            monitor("tv", false),
        ];
        assert_eq!(board_placement(&all, Some("tv"), false), on("tv"));
        assert_eq!(board_placement(&all, Some("tv"), true), on("tv"));
    }
    #[test]
    fn board_placement_falls_back_to_second_screen() {
        let all = [monitor("laptop", true), monitor("projector", false)];
        assert_eq!(board_placement(&all, None, false), on("projector"));
        assert_eq!(board_placement(&all, Some("tv"), false), on("projector"));
    }
    #[test]
    fn board_placement_one_screen_hides() {
        let one = [monitor("laptop", true)];
        assert_eq!(board_placement(&one, None, false), Placement::Hidden);
        assert_eq!(board_placement(&one, Some("tv"), false), Placement::Hidden);
        assert_eq!(board_placement(&[], None, false), Placement::Hidden);
    }
    #[test]
    fn board_placement_preview_uses_primary() {
        let one = [monitor("laptop", true)];
        assert_eq!(board_placement(&one, None, true), on("laptop"));
        assert_eq!(board_placement(&one, Some("tv"), true), on("laptop"));
        assert_eq!(board_placement(&[], None, true), Placement::Hidden);
    }
    #[test]
    fn board_placement_tv_returns_to_chosen() {
        let with_tv = [
            monitor("laptop", true),
            monitor("projector", false),
            monitor("tv", false),
        ];
        let without_tv = [monitor("laptop", true), monitor("projector", false)];
        let chosen = Some("tv");
        assert_eq!(board_placement(&with_tv, chosen, false), on("tv"));
        assert_eq!(board_placement(&without_tv, chosen, false), on("projector"));
        assert_eq!(board_placement(&with_tv, chosen, false), on("tv"));
    }
    #[test]
    fn closed_board_stays_hidden_until_asked_again() {
        let control = BoardControl::new(None);
        control.closed();
        assert_eq!(control.shown_on(), None);
        control.choose(Some("tv".into()));
        assert!(control.lock().applied.is_none());
    }
}
