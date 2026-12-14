//! A paired mat can inspect the published draw and ask to receive a category.
//! Ownership still changes only on the secretary, under the same lock as results.
use super::{
    assignment_connection, check_mat_token, message, pairing_lock, read_host_pairing,
    try_lock_or_busy, Client, HostPairing, Request, MAX_PACKET,
};
use crate::category_assignment::{self, Overview};
use champ_core::DivisionId;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{path::Path, sync::Mutex};

const OFFLINE: &str = "operator.assignment.unavailable";
const BUSY: &str = "operator.assignment.busy";

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum CategoryRequest {
    Overview,
    Preview {
        division: DivisionId,
    },
    Claim {
        division: DivisionId,
        source: u16,
        confirmed: bool,
        revision: Option<String>,
    },
    Cancel {
        division: DivisionId,
    },
}

fn serialize(value: impl Serialize) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(&value).map_err(message)?;
    if bytes.len() > MAX_PACKET {
        return Err("operator.assignment.failed".into());
    }
    Ok(bytes)
}

fn published(overview: Overview, mat: u16, pairing: &Mutex<HostPairing>) -> Overview {
    let mut result = category_assignment::for_client(overview, mat);
    let guard = pairing_lock(pairing);
    for row in &mut result.divisions {
        row.on_board |= row
            .mat
            .and_then(|m| guard.seen.get(&m))
            .and_then(super::Seen::on_board)
            == Some(row.id);
    }
    result
}

/// Caller holds mat_actions. Recheck the token after waiting for the lock.
pub(super) fn handle(
    path: &Path,
    pairing: &Mutex<HostPairing>,
    mat: u16,
    token: &str,
    operation: CategoryRequest,
) -> Result<Vec<u8>, String> {
    check_mat_token(pairing, mat, token)?;
    match operation {
        CategoryRequest::Overview => serialize(published(
            category_assignment::overview(path)?,
            mat,
            pairing,
        )),
        CategoryRequest::Preview { division } => {
            let preview = category_assignment::preview(path, division)?;
            if preview["mat"].is_null() {
                return Err("operator.assignment.missing".into());
            }
            serialize(preview)
        }
        CategoryRequest::Claim {
            division,
            source,
            confirmed,
            revision,
        } => {
            if !confirmed {
                return Err("operator.assignment.confirmClaim".into());
            }
            // The response may have been lost after the secretary committed the move.
            // Only replay success for this exact source, requester and previous revision.
            let current = category_assignment::overview(path)?;
            if current.divisions.iter().any(|row| {
                row.id == division.0
                    && row.mat == Some(mat)
                    && row.transfer.as_ref().is_some_and(|event| {
                        event.from_mat == source
                            && event.to_mat == mat
                            && event.requested_by == mat
                            && event.previous_revision == revision
                    })
            }) {
                return serialize(published(current, mat, pairing));
            }
            // Never mistake an unreadable pairing file for an unpaired (idle) mat.
            let saved = read_host_pairing(path).ok_or(OFFLINE)?;
            {
                let guard = pairing_lock(pairing);
                if saved.mats != guard.mats {
                    return Err(BUSY.into());
                }
                if guard.mats.contains_key(&source) {
                    let seen = guard
                        .seen
                        .get(&source)
                        .filter(|s| s.online())
                        .ok_or("operator.assignment.sourceOffline")?;
                    if seen.on_board() == Some(division.0) {
                        return Err("operator.assignment.onBoard".into());
                    }
                }
            }
            // No destination is accepted from a remote operator. Even a fresh
            // idle heartbeat never substitutes for the old mat's durable release.
            let moved = category_assignment::claim(
                path,
                division,
                mat,
                confirmed,
                source,
                revision.as_deref(),
            )?;
            serialize(published(moved, mat, pairing))
        }
        CategoryRequest::Cancel { division } => {
            assignment_connection(path)?.execute(
                "DELETE FROM lan_assignment_release WHERE division_id=?1 AND new_mat=?2 AND claim_until IS NOT NULL",
                (division.0, mat),
            ).map_err(message)?;
            serialize(())
        }
    }
}

impl Client {
    pub(crate) fn categories<T: DeserializeOwned>(
        &self,
        operation: CategoryRequest,
    ) -> Result<T, String> {
        self.check_sender()?;
        let token = self
            .token
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if token.is_empty() {
            return Err(OFFLINE.into());
        }
        let (_, bytes) = self
            .request(&Request::Categories {
                token,
                mat: self.mat,
                operation,
            })
            .map_err(|error| {
                if error.starts_with("operator.assignment.") || error == super::PAIRING_EXPIRED {
                    error
                } else if error.contains("unknown variant") && error.contains("categories") {
                    "operator.assignment.upgradeHead".into()
                } else {
                    OFFLINE.into()
                }
            })?;
        serde_json::from_slice(&bytes).map_err(|_| OFFLINE.into())
    }

    pub(crate) fn claim_category(
        &self,
        division: DivisionId,
        source: u16,
        confirmed: bool,
        revision: Option<String>,
    ) -> Result<Overview, String> {
        let _sync = try_lock_or_busy(&self.sync_gate, BUSY)?;
        super::ensure_join_preserves_results(&self.path, Some(self))?;
        self.categories(CategoryRequest::Claim {
            division,
            source,
            confirmed,
            revision,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lan::{
        acknowledge_release, host_file, tests::prepared, write_json, Seen, ASSIGNMENT_WAITING,
    };
    use champ_store::Store;
    use serde_json::json;

    fn setup(dir: &Path) -> (std::path::PathBuf, Mutex<HostPairing>, DivisionId) {
        let path = prepared(dir, "host.champ", 2, json!({}));
        let id = Store::open(&path)
            .unwrap()
            .list_divisions_on_mat(2)
            .unwrap()[0];
        let peers = HostPairing {
            code: "test".into(),
            mats: [
                (2, "source".into()),
                (3, "target".into()),
                (4, "other".into()),
            ]
            .into(),
            seen: [(2, Seen::now(None))].into(),
            ..Default::default()
        };
        write_json(&host_file(&path), &peers).unwrap();
        (path, Mutex::new(peers), id)
    }

    fn claim(division: DivisionId) -> CategoryRequest {
        CategoryRequest::Claim {
            division,
            source: 2,
            confirmed: true,
            revision: None,
        }
    }

    fn pending(path: &Path) -> String {
        assignment_connection(path)
            .unwrap()
            .query_row("SELECT request_id FROM lan_assignment_release", [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    #[test]
    fn read_only_draw_and_claim_use_only_the_authenticated_destination() {
        let temp = tempfile::tempdir().unwrap();
        let (path, peers, id) = setup(temp.path());
        let store = Store::open(&path).unwrap();
        let original = store.load_division(id).unwrap();
        assert!(handle(&path, &peers, 4, "target", CategoryRequest::Overview).is_err());
        let overview: Overview = serde_json::from_slice(
            &handle(&path, &peers, 3, "target", CategoryRequest::Overview).unwrap(),
        )
        .unwrap();
        assert!(overview.client);
        assert_eq!(overview.current_mat, Some(3));
        assert!(overview.divisions.iter().all(|d| d.bout_format.is_none()));
        let preview: serde_json::Value = serde_json::from_slice(
            &handle(
                &path,
                &peers,
                3,
                "target",
                CategoryRequest::Preview { division: id },
            )
            .unwrap(),
        )
        .unwrap();
        assert!(preview["bracket"]["rounds"][0][0]["red"]["name"].is_string());
        assert_eq!(store.division_mat(id).unwrap(), Some(2));
        assert_eq!(
            handle(&path, &peers, 3, "target", claim(id)).unwrap_err(),
            ASSIGNMENT_WAITING
        );
        let request = pending(&path);
        assert_eq!(
            handle(&path, &peers, 4, "other", claim(id)).unwrap_err(),
            "operator.assignment.claimed"
        );
        handle(
            &path,
            &peers,
            4,
            "other",
            CategoryRequest::Cancel { division: id },
        )
        .unwrap();
        assert_eq!(pending(&path), request);
        acknowledge_release(&path, 4, vec![(id.0, request.clone())]).unwrap();
        assert_eq!(
            handle(&path, &peers, 3, "target", claim(id)).unwrap_err(),
            ASSIGNMENT_WAITING
        );
        acknowledge_release(&path, 2, vec![(id.0, request.clone())]).unwrap();
        let released = category_assignment::overview(&path).unwrap();
        let row = released.divisions.iter().find(|d| d.id == id.0).unwrap();
        assert_eq!(row.mat, Some(3));
        assert_eq!(row.pending_to, None);
        let event = row.transfer.as_ref().unwrap();
        assert_eq!(
            (event.from_mat, event.to_mat, event.requested_by),
            (2, 3, 3)
        );
        acknowledge_release(&path, 2, vec![(id.0, request)]).unwrap();
        handle(&path, &peers, 3, "target", claim(id)).unwrap();
        assert_eq!(
            category_assignment::transfers(&assignment_connection(&path).unwrap(), None, 0, -1)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(store.division_mat(id).unwrap(), Some(3));
        assert_eq!(store.load_division(id).unwrap(), original);
        assert_eq!(
            handle(&path, &peers, 4, "other", claim(id)).unwrap_err(),
            "operator.assignment.stale"
        );
    }

    #[test]
    fn refuses_live_bout_and_preserves_a_late_result_with_one_explicit_confirmation() {
        let temp = tempfile::tempdir().unwrap();
        let (path, peers, id) = setup(temp.path());
        assert_eq!(
            handle(
                &path,
                &peers,
                3,
                "target",
                CategoryRequest::Claim {
                    division: id,
                    source: 2,
                    confirmed: false,
                    revision: None
                }
            )
            .unwrap_err(),
            "operator.assignment.confirmClaim"
        );
        let mut store = Store::open(&path).unwrap();
        let (division, bracket, _) = store.load_division(id).unwrap();
        let mut bracket = bracket.unwrap();
        let bout = bracket.pending_bouts()[0];
        store
            .save_mat_state(Some(&champ_store::MatState {
                division: id,
                bout,
                journal_path: "live.jnl".into(),
                on_board: true,
            }))
            .unwrap();
        assert_eq!(
            handle(&path, &peers, 3, "target", claim(id)).unwrap_err(),
            "operator.assignment.onBoard"
        );
        store.save_mat_state(None).unwrap();
        assert_eq!(
            handle(&path, &peers, 3, "target", claim(id)).unwrap_err(),
            ASSIGNMENT_WAITING
        );
        // The last result can arrive on the final sync before the old owner releases.
        bracket
            .decide(
                bout,
                champ_core::Side::Red,
                champ_core::WinMethod::ManualEntry,
            )
            .unwrap();
        store
            .save_division(&division, Some(&bracket), None)
            .unwrap();
        let before = store.load_division(id).unwrap();
        acknowledge_release(&path, 2, vec![(id.0, pending(&path))]).unwrap();
        assert_eq!(store.division_mat(id).unwrap(), Some(3));
        assert_eq!(store.load_division(id).unwrap(), before);
    }

    #[test]
    fn auto_transfer_recovers_committed_release_without_replaying_an_obsolete_request() {
        let temp = tempfile::tempdir().unwrap();
        let (path, peers, id) = setup(temp.path());
        let db = assignment_connection(&path).unwrap();
        assert_eq!(
            handle(&path, &peers, 3, "target", claim(id)).unwrap_err(),
            ASSIGNMENT_WAITING
        );
        let stale = pending(&path);
        handle(
            &path,
            &peers,
            3,
            "target",
            CategoryRequest::Cancel { division: id },
        )
        .unwrap();
        assert_eq!(
            category_assignment::move_from(&path, id, Some(4), false, Some(2), None)
                .err()
                .unwrap(),
            ASSIGNMENT_WAITING
        );
        acknowledge_release(&path, 2, vec![(id.0, stale)]).unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(store.division_mat(id).unwrap(), Some(2));
        // Simulate process shutdown between durable release and the move.
        db.execute("UPDATE lan_assignment_release SET released=1", [])
            .unwrap();
        super::super::finish_approved(&path, &db).unwrap();
        super::super::finish_approved(&path, &db).unwrap();
        assert_eq!(store.division_mat(id).unwrap(), Some(4));
        let events = category_assignment::transfers(&db, None, 0, -1).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].requested_by, 0);
        assert_eq!(
            category_assignment::move_from(&path, id, Some(3), false, Some(4), None)
                .err()
                .unwrap(),
            ASSIGNMENT_WAITING
        );
        // Another planner moved the category away and back. The previous request must not run.
        db.execute("UPDATE division SET mat_id=2 WHERE id=?1", [id.0])
            .unwrap();
        db.execute("UPDATE division SET mat_id=4 WHERE id=?1", [id.0])
            .unwrap();
        acknowledge_release(&path, 4, vec![(id.0, pending(&path))]).unwrap();
        assert_eq!(store.division_mat(id).unwrap(), Some(4));
        assert_eq!(
            category_assignment::transfers(&db, None, 0, -1).unwrap(),
            events
        );
    }

    #[test]
    fn auto_transfer_preserves_timely_release_if_host_restarts_after_deadline() {
        let temp = tempfile::tempdir().unwrap();
        let (path, peers, id) = setup(temp.path());
        assert_eq!(
            handle(&path, &peers, 3, "target", claim(id)).unwrap_err(),
            ASSIGNMENT_WAITING
        );
        assignment_connection(&path)
            .unwrap()
            .execute(
                "UPDATE lan_assignment_release SET released=1,claim_until=0",
                [],
            )
            .unwrap();
        let db = assignment_connection(&path).unwrap();
        super::super::finish_approved(&path, &db).unwrap();
        assert_eq!(
            Store::open(&path).unwrap().division_mat(id).unwrap(),
            Some(3)
        );
    }

    #[test]
    fn offline_or_expired_claim_cannot_bypass_release_or_cancel_the_secretary() {
        let temp = tempfile::tempdir().unwrap();
        let (path, peers, id) = setup(temp.path());
        peers.lock().unwrap().seen.clear();
        assert_eq!(
            handle(&path, &peers, 3, "target", claim(id)).unwrap_err(),
            "operator.assignment.sourceOffline"
        );
        peers.lock().unwrap().seen.insert(2, Seen::now(None));
        assert_eq!(
            handle(&path, &peers, 3, "target", claim(id)).unwrap_err(),
            ASSIGNMENT_WAITING
        );
        let old = pending(&path);
        assignment_connection(&path)
            .unwrap()
            .execute("UPDATE lan_assignment_release SET claim_until=0", [])
            .unwrap();
        acknowledge_release(&path, 2, vec![(id.0, old.clone())]).unwrap();
        assert_eq!(
            handle(&path, &peers, 3, "target", claim(id)).unwrap_err(),
            ASSIGNMENT_WAITING
        );
        assert_ne!(pending(&path), old);
        handle(
            &path,
            &peers,
            3,
            "target",
            CategoryRequest::Cancel { division: id },
        )
        .unwrap();
        assert_eq!(
            category_assignment::move_from(&path, id, Some(3), false, Some(2), None)
                .err()
                .unwrap(),
            ASSIGNMENT_WAITING
        );
        let secretary = pending(&path);
        handle(
            &path,
            &peers,
            3,
            "target",
            CategoryRequest::Cancel { division: id },
        )
        .unwrap();
        assert_eq!(
            handle(&path, &peers, 3, "target", claim(id)).unwrap_err(),
            "operator.assignment.claimed"
        );
        assert_eq!(pending(&path), secretary);
        assert_eq!(
            Store::open(&path).unwrap().division_mat(id).unwrap(),
            Some(2)
        );
    }
}
