//! Live timing is projected from the saved results. No counter is advanced by a poll.
use super::SecretaryDivision;
use champ_core::BoutKey;
use champ_store::ResultsDivision;
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTiming {
    /// Index matches scheduled_bouts() and TulTiming. None = pending, 0 = finished
    /// without a reliable clock (older databases, withdrawals and corrections).
    completed_at: Vec<Option<i64>>,
    on_board: bool,
}

#[derive(Default)]
pub(super) struct Timestamps {
    bouts: BTreeMap<(i64, String), i64>,
    strikes: BTreeMap<(i64, i64, i64), i64>,
}

/// Use the origin time, never LAN receipt time. Bound reads by the canonical snapshot,
/// and use only the last event per bout, even with multiple passes or a replay.
pub(super) fn timestamps(path: &Path, revision: i64) -> rusqlite::Result<Timestamps> {
    let mut stamps = Timestamps::default();
    if revision == 0 {
        return Ok(stamps);
    }
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut stmt = db.prepare(
        "SELECT division_id, bout, at, payload_json FROM mat_outbox WHERE pos <= ?1 ORDER BY pos",
    )?;
    let mut rows = stmt.query([revision])?;
    while let Some(row) = rows.next()? {
        let id = row.get::<_, i64>(0)?;
        let at = row.get::<_, i64>(2)?;
        let raw = row.get::<_, String>(3)?;
        let payload = match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(payload) => payload,
            Err(error) => {
                tracing::warn!(%error, division_id = id, "Ignoring invalid outbox payload JSON in live pace");
                continue;
            }
        };
        match payload["kind"].as_str() {
            Some("strike") => {
                if let (Some(entrant), Some(round)) =
                    (payload["entrant"].as_i64(), payload["round_no"].as_i64())
                {
                    stamps.strikes.insert((id, entrant, round), at);
                }
            }
            Some("attempt" | "tul_pass" | "short_tul_pass" | "team_bout" | "team_extra") => {
                stamps.bouts.insert((id, row.get(1)?), at);
            }
            Some("decided") => {
                let is_admin = payload
                    .get("protest_id")
                    .is_some_and(|value| !value.is_null())
                    || matches!(
                        payload["method"].as_str(),
                        Some(
                            "ProtestDecision"
                                | "ManualEntry"
                                | "OpponentNoShow"
                                | "OpponentWithdrew"
                                | "OpponentRemovedAtWeighIn"
                        )
                    );
                if is_admin {
                    stamps.bouts.remove(&(id, row.get(1)?));
                } else {
                    stamps.bouts.insert((id, row.get(1)?), at);
                }
            }
            Some("cancelled") => {
                stamps.bouts.remove(&(id, row.get(1)?));
            }
            _ => {}
        }
    }
    Ok(stamps)
}

pub(super) fn update(
    display: &mut SecretaryDivision,
    entry: &ResultsDivision,
    stamps: &Timestamps,
    on_board: bool,
) {
    let id = entry.division.id.0;
    let completed_at = if let Some(bracket) = &entry.bracket {
        let keys = bracket.scheduled_bouts();
        display.bout_count = keys.len();
        keys.into_iter()
            .map(|key| {
                bracket.bout(key).ok()?.winner?;
                let label = match key {
                    BoutKey::Main { round, pair } => format!("{round}:{pair}"),
                    BoutKey::ThirdPlace => "third".to_owned(),
                };
                Some(stamps.bouts.get(&(id, label)).copied().unwrap_or_default())
            })
            .collect()
    } else if let Some(list) = &entry.scored {
        let athletes: BTreeMap<_, _> = list.leaderboard().into_iter().map(|a| (a.id, a)).collect();
        let mut rows: Vec<_> = list
            .rows
            .iter()
            .map(|row| {
                let athlete = athletes.get(&row.entrant)?;
                if athlete.withdrawn {
                    return Some(0);
                }
                let done = if row.round_no == 1 {
                    athlete.finished
                } else {
                    !row.strikes.is_empty()
                };
                (list.closed || done).then(|| {
                    stamps
                        .strikes
                        .get(&(id, row.entrant.0, i64::from(row.round_no)))
                        .copied()
                        .unwrap_or_default()
                })
            })
            .collect();
        // A tie already implies more performances before the chair opens the extra round.
        if !list.closed {
            for tie in list.available_rerounds() {
                rows.resize(rows.len() + tie.entrants.len(), None);
            }
        }
        display.performance_count = rows.len();
        display.scored_played = rows.iter().flatten().count();
        display.scored_closed = list.closed;
        rows
    } else {
        return;
    };
    display.live_timing = Some(LiveTiming {
        completed_at,
        on_board,
    });
}
