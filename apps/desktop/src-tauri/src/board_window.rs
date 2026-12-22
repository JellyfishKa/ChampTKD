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
pub const MAIN_LABEL: &str = "main";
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

/// Where the board is: the monitor with its place and size, so a monitor that moved or changed
/// its resolution is applied again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Hidden,
    On(MonitorInfo),
}

pub fn target_of(placement: &Placement, monitors: &[MonitorInfo]) -> Target {
    match placement {
        Placement::Hidden => Target::Hidden,
        Placement::On { name } => monitors
            .iter()
            .find(|m| &m.name == name)
            .map_or(Target::Hidden, |m| Target::On(m.clone())),
    }
}

/// What the operator asked of the board, and what the watch has seen and done.
#[derive(Debug, Default)]
pub struct Wanted {
    pub chosen: Option<String>,
    pub preview: bool,
    /// The target last applied with success; `None` applies the next one even when unchanged.
    pub applied: Option<Target>,
    /// The monitors at the watch's last look.
    pub seen: Vec<MonitorInfo>,
    /// The operator closed the board while these monitors were connected.
    pub closed_with: Option<Vec<MonitorInfo>>,
}

/// The watch's decision on one look at the monitors: the target to apply, or `None` to leave the
/// window as it is. A board the operator closed stays hidden until the operator asks for it
/// again or the set of monitors changes.
pub fn decide(wanted: &mut Wanted, monitors: &[MonitorInfo]) -> Option<Target> {
    wanted.seen = monitors.to_vec();
    if let Some(closed_with) = &wanted.closed_with {
        if closed_with.as_slice() == monitors {
            return None;
        }
        wanted.closed_with = None;
    }
    let placement = board_placement(monitors, wanted.chosen.as_deref(), wanted.preview);
    let target = target_of(&placement, monitors);
    (wanted.applied.as_ref() != Some(&target)).then_some(target)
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

    /// The operator asked: applied at once, a closed board included.
    fn asked(&self, change: impl FnOnce(&mut Wanted)) {
        let mut wanted = self.lock();
        change(&mut wanted);
        wanted.applied = None;
        wanted.closed_with = None;
        drop(wanted);
        let _ = self.wake.send(());
    }

    /// The operator chose a monitor (`None`: the first that is not the main one).
    pub fn choose(&self, name: Option<String>) {
        self.asked(|w| w.chosen = name);
    }

    /// The board in a window on the main screen when there is no other.
    pub fn preview(&self, on: bool) {
        self.asked(|w| w.preview = on);
    }

    pub fn preview_on(&self) -> bool {
        self.lock().preview
    }

    /// The board window was closed. A preview ends with it.
    pub fn closed(&self) {
        let mut wanted = self.lock();
        wanted.preview = false;
        wanted.applied = Some(Target::Hidden);
        wanted.closed_with = Some(wanted.seen.clone());
    }

    /// The monitor the board is on now.
    pub fn shown_on(&self) -> Option<String> {
        match &self.lock().applied {
            Some(Target::On(m)) => Some(m.name.clone()),
            _ => None,
        }
    }

    /// Hall display health for LAN telemetry: shown (`Ok`), chosen monitor disappeared
    /// (`Missing`), or board window closed/hidden (`Hidden`).
    pub(crate) fn health(&self) -> crate::mat_monitor::BoardHealth {
        let wanted = self.lock();
        if matches!(wanted.applied, Some(Target::On(_))) || wanted.preview {
            return crate::mat_monitor::BoardHealth::Ok;
        }
        if let Some(chosen) = wanted.chosen.as_deref() {
            if !wanted.seen.is_empty() && !wanted.seen.iter().any(|m| m.name == chosen) {
                return crate::mat_monitor::BoardHealth::Missing;
            }
        }
        crate::mat_monitor::BoardHealth::Hidden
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
/// screen, which it must never cover. The board never takes the focus: the main window keeps it.
fn apply(app: &AppHandle, window: &WebviewWindow, target: &Target) -> tauri::Result<()> {
    let Target::On(m) = target else {
        let _ = window.set_fullscreen(false);
        return window.hide();
    };
    let main = app.get_webview_window(MAIN_LABEL);
    let main_had_focus = main
        .as_ref()
        .is_some_and(|w| w.is_focused().unwrap_or(false));
    window.set_fullscreen(false)?;
    if m.primary {
        window.set_decorations(true)?;
        window.set_size(PhysicalSize::new(m.width / 2, m.height / 2))?;
        window.set_position(PhysicalPosition::new(
            m.x + i32::try_from(m.width / 4).unwrap_or(0),
            m.y + i32::try_from(m.height / 4).unwrap_or(0),
        ))?;
    } else {
        window.set_decorations(false)?;
        window.set_position(PhysicalPosition::new(m.x, m.y))?;
        window.set_fullscreen(true)?;
    }
    window.show()?;
    if let (Some(main), true) = (main, main_had_focus) {
        main.set_focus()?;
    }
    Ok(())
}

/// Starts the watch on its own thread. It ends when the application state is gone. A window
/// call that fails is logged and tried again at the next look.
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
                let next = decide(&mut control.lock(), &monitors);
                if let Some(target) = next {
                    tracing::info!("the board goes to {target:?}");
                    match apply(&app, &window, &target) {
                        Ok(()) => {
                            let mut wanted = control.lock();
                            // Closed meanwhile: the close's own record stands.
                            if wanted.closed_with.is_none() {
                                wanted.applied = Some(target);
                            }
                        }
                        Err(e) => tracing::warn!("the board was not moved, tried again: {e}"),
                    }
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
    fn on_target(m: &MonitorInfo) -> Option<Target> {
        Some(Target::On(m.clone()))
    }
    /// The watch's look, with the window call succeeding.
    fn look(control: &BoardControl, monitors: &[MonitorInfo]) -> Option<Target> {
        let mut wanted = control.lock();
        let next = decide(&mut wanted, monitors);
        if let Some(t) = &next {
            wanted.applied = Some(t.clone());
        }
        next
    }

    #[test]
    fn unchanged_monitors_are_left_alone() {
        let control = BoardControl::new(None);
        let two = [monitor("laptop", true), monitor("tv", false)];
        assert_eq!(look(&control, &two), on_target(&two[1]));
        assert_eq!(look(&control, &two), None);
        assert_eq!(control.shown_on().as_deref(), Some("tv"));
    }
    #[test]
    fn a_moved_or_resized_monitor_is_applied_again() {
        let control = BoardControl::new(None);
        let mut two = [monitor("laptop", true), monitor("tv", false)];
        look(&control, &two);
        two[1].width = 3840;
        two[1].height = 2160;
        assert_eq!(look(&control, &two), on_target(&two[1]));
        two[1].x = -3840;
        assert_eq!(look(&control, &two), on_target(&two[1]));
    }
    #[test]
    fn a_failed_window_call_is_tried_again() {
        let control = BoardControl::new(None);
        let two = [monitor("laptop", true), monitor("tv", false)];
        // The apply failed: nothing is recorded, so the next look tries again.
        assert!(decide(&mut control.lock(), &two).is_some());
        assert_eq!(decide(&mut control.lock(), &two), on_target(&two[1]));
    }
    #[test]
    fn closed_board_stays_hidden_while_the_monitors_are_the_same() {
        let control = BoardControl::new(None);
        let two = [monitor("laptop", true), monitor("tv", false)];
        look(&control, &two);
        control.closed();
        assert_eq!(control.shown_on(), None);
        for _ in 0..3 {
            assert_eq!(look(&control, &two), None);
        }
    }
    #[test]
    fn closed_board_comes_back_when_the_monitors_change() {
        let control = BoardControl::new(None);
        let two = [monitor("laptop", true), monitor("tv", false)];
        let three = [
            monitor("laptop", true),
            monitor("tv", false),
            monitor("projector", false),
        ];
        look(&control, &two);
        control.closed();
        assert_eq!(look(&control, &three), on_target(&three[1]));
    }
    #[test]
    fn closed_board_comes_back_when_asked() {
        let control = BoardControl::new(None);
        let two = [monitor("laptop", true), monitor("tv", false)];
        look(&control, &two);
        control.closed();
        control.choose(Some("tv".into()));
        assert_eq!(look(&control, &two), on_target(&two[1]));
    }
}
