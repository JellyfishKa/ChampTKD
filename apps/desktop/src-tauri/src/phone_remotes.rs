//! Desktop integration for `champ-phone`: manages the mat's local Wi-Fi HTTP/SSE server for
//! phone judge handsets, timekeeper console, and call-sheet viewers.

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use champ_mat::views::{CellState, StageView};
use champ_mat::{BoardView, OperatorView};
use champ_phone::{
    default_bind_addr, mime_for_path, AssetLoader, CommandSink, PhoneCallEntry, PhoneRole,
    PhoneServer, PhoneServerStatus, PhoneSnapshot,
};
use tauri::AppHandle;

/// Shared handle held by `AppState` and `ShellSink`.
#[derive(Default)]
pub struct PhoneRemotes {
    server: Mutex<Option<PhoneServer>>,
    snapshot: Mutex<PhoneSnapshot>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PhoneRemotes {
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
        let assets = build_asset_loader(app);
        let server = PhoneServer::start(default_bind_addr(), ip, addresses, assets, commands)?;
        server.publish_snapshot(lock(&self.snapshot).clone());
        let status = server.status();
        *slot = Some(server);
        tracing::info!(port = status.port, url = %status.url, "Phone remotes server started");
        Ok(status)
    }

    pub fn stop(&self) {
        if lock(&self.server).take().is_some() {
            tracing::info!("Phone remotes server stopped");
        }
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

    pub fn observe_operator(&self, view: &OperatorView) {
        let next = {
            let mut snap = lock(&self.snapshot);
            snap.tournament = view.tournament_name.clone();
            snap.device_kind = Some(view.device.kind);
            snap.hybrid_judges = view.hybrid_judges;
            snap.bout_on_board = view.bout.as_ref().is_some_and(|b| b.on_board);
            snap.call_sheet = extract_call_sheet(view);
            snap.clone()
        };
        if let Some(server) = lock(&self.server).as_ref() {
            server.publish_snapshot(next);
        }
    }

    pub fn observe_board(&self, view: &BoardView) {
        let next = {
            let mut snap = lock(&self.snapshot);
            if let Some(mat) = board_mat(view) {
                snap.mat = Some(mat);
            }
            snap.board = Some(view.clone());
            snap.clone()
        };
        if let Some(server) = lock(&self.server).as_ref() {
            server.publish_snapshot(next);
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

fn stage_label(stage: StageView) -> String {
    match stage {
        StageView::Final => "Final".into(),
        StageView::Semifinal => "1/2".into(),
        StageView::Quarterfinal => "1/4".into(),
        StageView::Fraction { denominator } => format!("1/{denominator}"),
        StageView::ThirdPlace => "3rd".into(),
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
            blue_name: blue.name.clone(),
            blue_club: blue.club.clone(),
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
