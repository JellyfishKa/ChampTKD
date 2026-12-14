//! Desktop integration for `champ-phone`: manages the mat's local Wi-Fi HTTP/SSE server for
//! phone judge handsets, timekeeper console, and call-sheet viewers.

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use champ_mat::views::CellState;
use champ_mat::{BoardView, OperatorView};
use champ_phone::brackets::{bracket_and_athletes, entrant_key, stage_label};
use champ_phone::{
    default_bind_addr, mime_for_path, AssetLoader, CommandSink, PhoneCallEntry, PhoneRole,
    PhoneServer, PhoneServerStatus, PhoneSnapshot,
};
use tauri::{AppHandle, Emitter};

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatAttendance {
    #[serde(flatten)]
    marks: champ_phone::state::AttendanceView,
    division: Option<String>,
    athletes: Vec<champ_phone::PhoneAthleteInfo>,
}

/// Shared handle held by `AppState` and `ShellSink`.
#[derive(Default)]
pub struct PhoneRemotes {
    server: Mutex<Option<PhoneServer>>,
    // A command can wait for the desktop mat lock across a tournament
    // switch. Invalidate even commands which already left the HTTP handler.
    command_scope: Mutex<Arc<()>>,
    snapshot: Mutex<PhoneSnapshot>,
    tournament: Mutex<Option<(PathBuf, Option<u16>)>>,
    attendance: Mutex<champ_phone::state::AttendanceBook>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PhoneRemotes {
    pub fn command_scope(&self) -> std::sync::Weak<()> {
        Arc::downgrade(&lock(&self.command_scope))
    }

    fn invalidate_commands(&self) {
        *lock(&self.command_scope) = Arc::new(());
    }

    pub fn set_tournament(&self, path: &std::path::Path, mat: Option<u16>) {
        let mut server = lock(&self.server);
        let mut tournament = lock(&self.tournament);
        if tournament
            .as_ref()
            .is_some_and(|(old, queue)| old != path || *queue != mat)
        {
            // Different databases can have identical entry IDs and tournament titles.
            self.invalidate_commands();
            server.take();
        }
        *tournament = Some((path.to_owned(), mat));
        let book = champ_phone::state::AttendanceBook::tournament(path, mat);
        book.refresh();
        *lock(&self.attendance) = book.clone();
        *lock(&self.snapshot) = PhoneSnapshot::default();
        if let Some(server) = server.as_ref() {
            server.attach_attendance(book);
            server.publish_snapshot(PhoneSnapshot::default());
        }
    }

    pub fn attendance(&self) -> MatAttendance {
        let snapshot = lock(&self.snapshot);
        let book = lock(&self.attendance);
        let mut marks = book.view(&snapshot);
        let athletes = snapshot.athletes.clone();
        let visible = |key: &String| athletes.iter().any(|a| a.key == *key);
        marks.attendance.retain(|key, _| visible(key));
        marks.revisions.retain(|key, _| visible(key));
        MatAttendance {
            marks,
            division: snapshot.mat_brackets.as_ref().and_then(|b| b.current()),
            athletes,
        }
    }

    pub fn set_attendance(
        &self,
        scope: u64,
        key: &str,
        status: Option<champ_phone::AttendanceStatus>,
        revision: u64,
    ) -> Result<MatAttendance, String> {
        use champ_phone::state::PressCheck;
        {
            let server = lock(&self.server);
            let snapshot = lock(&self.snapshot);
            let book = lock(&self.attendance);
            if scope != book.scope || !snapshot.athletes.iter().any(|a| a.key == key) {
                return Err("phones.attendanceChanged".into());
            }
            let change = match server.as_ref() {
                Some(server) => server.change_attendance(key, status, revision),
                None => book.change(&snapshot, key, status, Some(revision)),
            };
            match change {
                PressCheck::Accepted { .. } | PressCheck::Duplicate => (),
                PressCheck::Forbidden("attendance_not_saved") => {
                    return Err("phones.attendanceNotSaved".into())
                }
                _ => return Err("phones.attendanceChanged".into()),
            }
        }
        Ok(self.attendance())
    }

    pub fn clear_attendance(&self, key: &str, revision: u64) -> Result<PhoneServerStatus, String> {
        let slot = lock(&self.server);
        let server = slot.as_ref().ok_or("phones.attendanceChanged")?;
        if !server.clear_attendance(key, revision) {
            return Err("phones.attendanceChanged".into());
        }
        Ok(server.status())
    }

    pub fn start(
        &self,
        app: AppHandle,
        commands: CommandSink,
    ) -> Result<PhoneServerStatus, String> {
        let mut slot = lock(&self.server);
        if let Some(existing) = slot.as_ref() {
            return Ok(existing.status());
        }
        let all_ips = crate::lan::all_local_ips();
        let ip = all_ips
            .first()
            .copied()
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let addresses = if all_ips.is_empty() {
            vec![ip.to_string()]
        } else {
            all_ips.iter().map(ToString::to_string).collect()
        };
        let assets = build_asset_loader(app.clone());
        let server = PhoneServer::start(default_bind_addr(), ip, addresses, assets, commands)?;
        server.attach_attendance(lock(&self.attendance).clone());
        server.on_attendance(move || {
            let _ = app.emit_to(
                crate::board_window::MAIN_LABEL,
                "phone-attendance-changed",
                (),
            );
        });
        server.publish_snapshot(lock(&self.snapshot).clone());
        let status = server.status();
        *slot = Some(server);
        tracing::info!(port = status.port, "Phone remotes server started");
        Ok(status)
    }

    pub fn stop(&self) {
        let mut server = lock(&self.server);
        self.invalidate_commands();
        if server.take().is_some() {
            tracing::info!("Phone remotes server stopped");
        }
    }

    /// Called after the worker has been joined. Stopping only the HTTP server
    /// keeps the current roster for a restart, closing the mat must not.
    pub fn detach_tournament(&self) {
        let mut server = lock(&self.server);
        self.invalidate_commands();
        server.take();
        lock(&self.tournament).take();
        *lock(&self.snapshot) = PhoneSnapshot::default();
        *lock(&self.attendance) = champ_phone::state::AttendanceBook::default();
    }

    pub fn status(&self) -> Option<PhoneServerStatus> {
        lock(&self.server).as_ref().map(PhoneServer::status)
    }

    pub fn set_options(
        &self,
        locked: Option<bool>,
        allow_timekeeper: Option<bool>,
        auto_hybrid: Option<bool>,
    ) -> Result<PhoneServerStatus, String> {
        let slot = lock(&self.server);
        let server = slot
            .as_ref()
            .ok_or_else(|| "phone server is not running".to_string())?;
        if let Some(v) = locked {
            server.set_locked(v);
        }
        if let Some(v) = allow_timekeeper {
            server.set_allow_timekeeper(v);
        }
        if let Some(v) = auto_hybrid {
            server.set_auto_hybrid(v);
        }
        Ok(server.status())
    }

    pub fn kick_role(&self, role: PhoneRole) -> Result<PhoneServerStatus, String> {
        let slot = lock(&self.server);
        let server = slot
            .as_ref()
            .ok_or_else(|| "phone server is not running".to_string())?;
        server.kick_role(role);
        Ok(server.status())
    }

    pub fn regenerate_pin(&self) -> Result<PhoneServerStatus, String> {
        let slot = lock(&self.server);
        let server = slot
            .as_ref()
            .ok_or_else(|| "phone server is not running".to_string())?;
        let _ = server.regenerate_pin()?;
        Ok(server.status())
    }

    pub fn observe_views(&self, view: &OperatorView, board: &BoardView) {
        let (next, roster_changed) = {
            let mut snap = lock(&self.snapshot);
            let changed = snap.mat_brackets.as_ref() != Some(&view.mat_brackets);
            if changed {
                lock(&self.attendance).renew_scope();
            }
            snap.tournament = view.tournament_name.clone();
            snap.device_kind = Some(view.device.kind);
            snap.hybrid_judges = view.hybrid_judges;
            snap.observe_bout(view);
            snap.call_sheet = extract_call_sheet(view);
            let (bracket, athletes) = bracket_and_athletes(view.selected_division.as_ref());
            snap.bracket = bracket;
            snap.athletes = athletes;
            snap.mat = board_mat(board).or(snap.mat);
            snap.board = Some(board.clone());
            (snap.clone(), changed)
        };
        if let Some(server) = lock(&self.server).as_ref() {
            server.publish_snapshot(next);
        } else if roster_changed {
            lock(&self.attendance).refresh();
        }
    }
}

fn board_mat(view: &BoardView) -> Option<u16> {
    match view {
        BoardView::Sparring { header, .. }
        | BoardView::TeamSparring { header, .. }
        | BoardView::Tul { header, .. }
        | BoardView::Traditional { header, .. }
        | BoardView::Leaders { header, .. } => header.mat,
        BoardView::Waiting { next, .. } => next.as_ref().and_then(|n| n.header.mat),
    }
}

fn extract_call_sheet(view: &OperatorView) -> Vec<PhoneCallEntry> {
    let Some(div) = view.selected_division.as_ref() else {
        return Vec::new();
    };
    let Some(bracket) = div.bracket.as_ref() else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    let all_cells = bracket
        .rounds
        .iter()
        .flatten()
        .chain(bracket.third_place.iter());
    for cell in all_cells {
        if !matches!(
            cell.state,
            CellState::OnBoard | CellState::Selected | CellState::Ready
        ) {
            continue;
        }
        let (Some(red), Some(blue)) = (&cell.red, &cell.blue) else {
            continue;
        };
        entries.push(PhoneCallEntry {
            category: div.label.clone(),
            bout_number: cell.number.and_then(|n| u16::try_from(n).ok()),
            stage: cell
                .position
                .as_ref()
                .map(|p| stage_label(p.stage))
                .unwrap_or_default(),
            red_name: red.name.clone(),
            red_club: red.club.clone(),
            red_key: entrant_key(div.id.0, red),
            blue_name: blue.name.clone(),
            blue_club: blue.club.clone(),
            blue_key: entrant_key(div.id.0, blue),
            on_board: cell.state == CellState::OnBoard,
        });
    }
    // Current bout on board first, then by bout number.
    entries.sort_by_key(|e| (!e.on_board, e.bout_number.unwrap_or(u16::MAX)));
    entries.truncate(12);
    entries
}

fn build_asset_loader(app: AppHandle) -> AssetLoader {
    #[cfg(debug_assertions)]
    let dev_dist = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ui/dist")
        .canonicalize()
        .ok();
    Arc::new(move |rel_path: &str| {
        if let Some(asset) = app.asset_resolver().get(rel_path.to_string()) {
            return Some((asset.bytes, mime_for_path(rel_path)));
        }
        #[cfg(debug_assertions)]
        if let Some(root) = dev_dist.as_ref() {
            // Fallback for `tauri dev` only, strictly confined inside ui/dist.
            let candidate = root.join(rel_path);
            if let Ok(canon) = candidate.canonicalize() {
                if canon.starts_with(root) {
                    return std::fs::read(&canon)
                        .ok()
                        .map(|bytes| (bytes, mime_for_path(rel_path)));
                }
            }
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::{BoutSetup, Emulator, UnixMillis, ROUND_PRESETS};
    use champ_mat::{create_training_tournament, DeviceSlot, Lang, MatCommand, MatSession};
    use champ_phone::AttendanceStatus;

    #[test]
    fn phone_commands_waiting_for_a_mat_cannot_cross_server_or_tournament_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("first.champ");
        let b = dir.path().join("second.champ");
        drop(create_training_tournament(&a, Lang::Ru, 7).unwrap());
        drop(create_training_tournament(&b, Lang::Ru, 7).unwrap());
        let remotes = PhoneRemotes::default();
        remotes.set_tournament(&a, Some(1));
        let first = remotes.command_scope();
        remotes.set_tournament(&a, Some(1));
        assert!(first.ptr_eq(&remotes.command_scope()));
        let _still_in_use = first.upgrade().unwrap();
        remotes.set_tournament(&a, Some(2));
        assert!(!first.ptr_eq(&remotes.command_scope()));
        let pending_join = remotes.command_scope();
        remotes.set_tournament(&b, Some(2));
        assert!(!pending_join.ptr_eq(&remotes.command_scope()));
        let pending_press = remotes.command_scope();
        remotes.stop();
        assert!(!pending_press.ptr_eq(&remotes.command_scope()));
        let pending_disconnect = remotes.command_scope();
        remotes.detach_tournament();
        assert!(!pending_disconnect.ptr_eq(&remotes.command_scope()));
    }

    #[test]
    fn attendance_from_desktop_follows_selection_survives_restart_and_rejects_old_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.champ");
        let store = create_training_tournament(&path, Lang::Ru, 7).unwrap();
        let divisions = store.list_divisions().unwrap();
        let mut mat = MatSession::open(
            store,
            dir.path().join("journals"),
            DeviceSlot::Emulator(Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap()),
            Box::new(|_| panic!("no physical device")),
            UnixMillis(1),
        )
        .unwrap();
        let remotes = PhoneRemotes::default();
        remotes.set_tournament(&path, None);
        let mut select = |division| {
            mat.handle(
                MatCommand::SelectDivision {
                    division,
                    confirmed: true,
                },
                UnixMillis(2),
            )
            .unwrap();
            remotes.observe_views(&mat.operator_view(), &mat.board_view());
            remotes.attendance()
        };
        let initial = select(divisions[0]);
        let key = &initial.athletes[0].key;
        let marked = remotes
            .set_attendance(initial.marks.scope, key, Some(AttendanceStatus::Present), 0)
            .unwrap();
        let rev = marked.marks.revisions[key];
        assert_eq!(marked.marks.attendance[key], AttendanceStatus::Present);
        assert!(select(divisions[2]).marks.attendance.is_empty());
        assert!(remotes
            .set_attendance(initial.marks.scope, key, None, rev)
            .is_err());
        remotes.set_tournament(&path, None);
        let restored = select(divisions[0]);
        assert_eq!(restored.marks.attendance[key], AttendanceStatus::Present);
        assert!(remotes
            .set_attendance(initial.marks.scope, key, None, rev)
            .is_err());
        let cleared = remotes
            .set_attendance(restored.marks.scope, key, None, rev)
            .unwrap();
        assert!(cleared.marks.attendance.is_empty());
        remotes.set_tournament(&path, None);
        let reopened = select(divisions[0]);
        assert!(reopened.marks.attendance.is_empty());
        assert!(reopened.marks.revisions[key] > rev);
        remotes.detach_tournament();
        assert!(remotes.attendance().athletes.is_empty());
        assert!(remotes
            .set_attendance(
                reopened.marks.scope,
                key,
                Some(AttendanceStatus::Absent),
                reopened.marks.revisions[key]
            )
            .is_err());
    }
}
