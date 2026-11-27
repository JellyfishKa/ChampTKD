use super::*;
use champ_core::{Bout, ProtestRuling, Side, WinMethod};
use std::collections::{BTreeMap, BTreeSet};

pub struct SecretaryProtestRecord {
    pub protest: Protest,
    pub filed_at_ms: Option<i64>,
    pub ruled_at_ms: Option<i64>,
    pub reason: String,
    pub can_change_result: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryProtestImpact {
    /// Existing results or partial results the ruling takes back, by bout number.
    pub affected_bouts: Vec<u32>,
    pub winner: Option<Side>,
}

type ChallengedBout = (Bout, (Option<DivisionEntryId>, Option<DivisionEntryId>));

const UNAVAILABLE: StoreError = StoreError::SecretaryProtest("secretary.protestUnavailable");
const ACTIVE: StoreError = StoreError::SecretaryProtest("secretary.protestActive");
const CHANGED: StoreError = StoreError::SecretaryProtest("secretary.protestChanged");
const DUPLICATE: StoreError = StoreError::SecretaryProtest("secretary.protestDuplicate");

fn current_bout(bracket: &Bracket, key: BoutKey) -> Result<ChallengedBout, StoreError> {
    let bout = bracket.bout(key)?.clone();
    let entrants = bracket.bout_entrants(key)?;
    if bout.winner.is_none() || entrants.0.is_none() || entrants.1.is_none() {
        return Err(UNAVAILABLE);
    }
    Ok((bout, entrants))
}

fn present(c: &Connection) -> Result<bool, StoreError> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='secretary_protest_audit')",
        [],
        |row| row.get(0),
    )?)
}

type StoredAudit = (String, i64, Option<i64>, String);

fn read_audit(c: &Connection, id: ProtestId) -> Result<Option<StoredAudit>, StoreError> {
    Ok(c.query_row(
        "SELECT challenged_bout, filed_at_ms, ruled_at_ms, reason FROM secretary_protest_audit WHERE protest_id=?1",
        [id.0],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    ).optional()?)
}

fn active(c: &Connection, division: DivisionId) -> Result<bool, StoreError> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM mat_state WHERE division_id=?1 AND on_board=1)",
        [division.0],
        |row| row.get(0),
    )?)
}

fn pending_protest(c: &Connection, id: ProtestId) -> Result<(Protest, String), StoreError> {
    let protest = mapping::read_protest(c, id)?.ok_or(UNAVAILABLE)?;
    if protest.ruling.is_some() {
        return Err(CHANGED);
    }
    let audit = if present(c)? {
        read_audit(c, id)?
    } else {
        None
    };
    Ok((protest, audit.ok_or(UNAVAILABLE)?.0))
}

struct PreparedResult {
    bracket: Bracket,
    target: BoutKey,
    reverted: Vec<BoutKey>,
    impact: SecretaryProtestImpact,
}

fn prepare_result_change(
    c: &Connection,
    protest: &mut Protest,
    original: &str,
    decision: ProtestDecision,
    decided_by: String,
    at: Timestamp,
) -> Result<PreparedResult, StoreError> {
    if !matches!(
        decision,
        ProtestDecision::RepeatBout | ProtestDecision::AwardWinToLoser
    ) {
        return Err(UNAVAILABLE);
    }
    if active(c, protest.division_id)? {
        return Err(ACTIVE);
    }
    let target = protest.bout.ok_or(UNAVAILABLE)?;
    let mut bracket = existing_bracket(c, protest.division_id)?;
    let expected: ChallengedBout = serde_json::from_str(original)?;
    let contested = current_bout(&bracket, target).map_err(|_| CHANGED)?;
    if contested != expected {
        return Err(CHANGED);
    }
    let previous_winner = contested.0.winner.ok_or(CHANGED)?;
    let award = decision == ProtestDecision::AwardWinToLoser;
    let bout_numbers: BTreeMap<_, _> = bracket
        .bouts
        .iter()
        .map(|(&key, bout)| (key, bout.number))
        .collect();
    let effect = apply_protest_decision(protest, &mut bracket, decision, decided_by, false, at)?;
    reapply_disqualifications(c, protest.division_id, &mut bracket)?;
    // A journaled disqualification can invalidate the requested new winner.
    let winner = bracket.bout(target)?.winner;
    if (award && winner != Some(previous_winner.other())) || (!award && winner.is_some()) {
        return Err(CHANGED);
    }
    let mut affected_bouts = effect
        .reverted
        .iter()
        .map(|key| bout_numbers.get(key).copied().ok_or(CHANGED))
        .collect::<Result<Vec<_>, _>>()?;
    affected_bouts.sort_unstable();
    Ok(PreparedResult {
        bracket,
        target,
        reverted: effect.reverted,
        impact: SecretaryProtestImpact {
            affected_bouts,
            winner,
        },
    })
}

struct RulingInput<'a> {
    decision: ProtestDecision,
    decided_by: String,
    at: Timestamp,
    at_ms: UnixMillis,
    reason: &'a str,
}

impl Store {
    pub fn protest_division(&self, id: ProtestId) -> Result<Option<DivisionId>, StoreError> {
        self.read(|connection| {
            Ok(connection
                .query_row(
                    "SELECT division_id FROM protest WHERE id=?1",
                    [id.0],
                    |row| row.get(0).map(DivisionId),
                )
                .optional()?)
        })
    }

    /// Categories whose standing results were changed by a ruling, even if no result rows existed.
    pub fn protest_corrected_divisions(&self) -> Result<Vec<DivisionId>, StoreError> {
        self.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT division_id, ruling_json FROM protest WHERE ruling_json IS NOT NULL",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((DivisionId(row.get(0)?), row.get::<_, String>(1)?))
            })?;
            let mut corrected = BTreeSet::new();
            for row in rows {
                let (division, json) = row?;
                let ruling: ProtestRuling = serde_json::from_str(&json)?;
                if ruling.decision != ProtestDecision::Rejected {
                    corrected.insert(division);
                }
            }
            Ok(corrected.into_iter().collect())
        })
    }

    /// File a new protest with a frozen copy of the contested bout, in the same transaction.
    pub fn file_secretary_protest(
        &mut self,
        mut protest: Protest,
        filed_at_ms: i64,
    ) -> Result<ProtestId, StoreError> {
        self.write(|c| {
            let key = protest.bout.ok_or(UNAVAILABLE)?;
            if protest.ruling.is_some() {
                return Err(UNAVAILABLE);
            }
            let bracket = existing_bracket(c, protest.division_id)?;
            let contested = current_bout(&bracket, key)?;
            if mapping::read_protests(c)?.iter().any(|entry| {
                entry.division_id == protest.division_id && entry.bout == Some(key)
                    && entry.ruling.is_none()
            }) {
                return Err(DUPLICATE);
            }
            protest.id = ProtestId(c.query_row(
                "SELECT COALESCE(MAX(id),0)+1 FROM protest",
                [],
                |row| row.get(0),
            )?);
            mapping::write_protest(c, &protest)?;
            // An additive desktop audit extension: older LAN clients can still open a snapshot.
            c.execute_batch("CREATE TABLE IF NOT EXISTS secretary_protest_audit (
                protest_id INTEGER PRIMARY KEY REFERENCES protest(id),
                challenged_bout TEXT NOT NULL, filed_at_ms INTEGER NOT NULL,
                ruled_at_ms INTEGER, reason TEXT NOT NULL DEFAULT '')")?;
            c.execute(
                "INSERT INTO secretary_protest_audit(protest_id,challenged_bout,filed_at_ms) VALUES (?1,?2,?3)",
                (protest.id.0, serde_json::to_string(&contested)?, filed_at_ms),
            )?;
            Ok(protest.id)
        })
    }

    pub fn load_secretary_protests(&self) -> Result<Vec<SecretaryProtestRecord>, StoreError> {
        self.read(|c| {
            let have_audit = present(c)?;
            mapping::read_protests(c)?
                .into_iter()
                .map(|protest| {
                    let audit = if have_audit {
                        read_audit(c, protest.id)?
                    } else {
                        None
                    };
                    let can_change_result =
                        if let (Some((stored, _, _, _)), Some(key)) = (&audit, protest.bout) {
                            if protest.ruling.is_some() || active(c, protest.division_id)? {
                                false
                            } else {
                                let expected: ChallengedBout = serde_json::from_str(stored)?;
                                mapping::read_bracket(c, protest.division_id)?
                                    .and_then(|bracket| current_bout(&bracket, key).ok())
                                    .is_some_and(|current| current == expected)
                            }
                        } else {
                            false
                        };
                    let (filed_at_ms, ruled_at_ms, reason) = audit
                        .map(|(_, filed, ruled, reason)| (Some(filed), ruled, reason))
                        .unwrap_or_default();
                    Ok(SecretaryProtestRecord {
                        protest,
                        filed_at_ms,
                        ruled_at_ms,
                        reason,
                        can_change_result,
                    })
                })
                .collect()
        })
    }

    /// Read the prospective ruling in one snapshot, without writing the protest or bracket.
    pub fn preview_secretary_protest(
        &self,
        id: ProtestId,
        decision: ProtestDecision,
    ) -> Result<SecretaryProtestImpact, StoreError> {
        self.read(|c| {
            let (mut protest, original) = pending_protest(c, id)?;
            let at = protest.filed_at;
            Ok(
                prepare_result_change(c, &mut protest, &original, decision, String::new(), at)?
                    .impact,
            )
        })
    }

    /// Apply a ruling with its explanation and synchronize the standing result history
    /// atomically. The caller serializes with the head LAN service and the operator.
    pub fn rule_secretary_protest(
        &mut self,
        id: ProtestId,
        decision: ProtestDecision,
        decided_by: String,
        at: Timestamp,
        at_ms: UnixMillis,
        reason: &str,
    ) -> Result<(), StoreError> {
        let input = RulingInput {
            decision,
            decided_by,
            at,
            at_ms,
            reason,
        };
        self.rule_secretary_protest_inner(id, input, None)
    }

    /// Apply a reviewed result change only while the scope still matches the preview.
    #[allow(clippy::too_many_arguments)]
    pub fn rule_secretary_protest_reviewed(
        &mut self,
        id: ProtestId,
        decision: ProtestDecision,
        decided_by: String,
        at: Timestamp,
        at_ms: UnixMillis,
        reason: &str,
        expected: &SecretaryProtestImpact,
    ) -> Result<(), StoreError> {
        let input = RulingInput {
            decision,
            decided_by,
            at,
            at_ms,
            reason,
        };
        self.rule_secretary_protest_inner(id, input, Some(expected))
    }

    fn rule_secretary_protest_inner(
        &mut self,
        id: ProtestId,
        input: RulingInput<'_>,
        expected: Option<&SecretaryProtestImpact>,
    ) -> Result<(), StoreError> {
        let RulingInput {
            decision,
            decided_by,
            at,
            at_ms,
            reason,
        } = input;
        self.write(|c| {
            let (mut protest, original) = pending_protest(c, id)?;
            if decision == ProtestDecision::Rejected {
                // A rejection records a ruling without rewriting any bracket or outbox row.
                if expected.is_some() {
                    return Err(CHANGED);
                }
                record_protest_on_scored(&mut protest, decision, decided_by, false, at)?;
            } else {
                let change =
                    prepare_result_change(c, &mut protest, &original, decision, decided_by, at)?;
                if expected.is_some_and(|preview| preview != &change.impact) {
                    return Err(CHANGED);
                }
                replace_outbox_results(
                    c,
                    protest.division_id,
                    change.target,
                    id,
                    &change.reverted,
                    at_ms,
                    change.impact.winner,
                )?;
                mapping::write_bracket(c, protest.division_id, Some(&change.bracket))?;
                advance_bracket_revision(c, protest.division_id)?;
            }
            mapping::write_protest(c, &protest)?;
            c.execute(
                "UPDATE secretary_protest_audit SET ruled_at_ms=?1,reason=?2 WHERE protest_id=?3",
                (at_ms.0, reason, id.0),
            )?;
            Ok(())
        })
    }
}

fn replace_outbox_results(
    c: &Connection,
    division: DivisionId,
    target: BoutKey,
    protest: ProtestId,
    reverted: &[BoutKey],
    at: UnixMillis,
    winner: Option<Side>,
) -> Result<(), StoreError> {
    let mut statement = c.prepare(
        "SELECT id,bout,attempt_seq,payload_json FROM mat_outbox WHERE division_id=?1 ORDER BY pos",
    )?;
    let rows = statement.query_map([division.0], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, u8>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    let mut history = Vec::new();
    let mut cancelled = BTreeSet::new();
    for row in rows {
        let (id, bout, seq, raw) = row?;
        let payload: serde_json::Value = serde_json::from_str(&raw)?;
        if payload["kind"] == "cancelled" {
            cancelled.extend(
                payload["cancels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|id| id.as_str().map(str::to_owned)),
            );
        } else {
            history.push((id, bout, seq));
        }
    }
    let mut changed: BTreeSet<_> = reverted.iter().copied().collect();
    changed.insert(target);
    let mut target_seq = 0;
    for key in changed {
        let key_text = mapping::format_bout_key(key);
        let rows: Vec<_> = history
            .iter()
            .filter(|(_, bout, _)| *bout == key_text)
            .collect();
        let seq = rows.iter().map(|(_, _, seq)| *seq).max().unwrap_or(0);
        if key == target {
            target_seq = seq;
        }
        let ids: Vec<_> = rows
            .iter()
            .filter(|(id, _, _)| !cancelled.contains(id))
            .map(|(id, _, _)| id)
            .collect();
        if !ids.is_empty() {
            insert_outbox_row(
                c,
                &OutboxItem {
                    id: format!("protest-{}-{}-cancelled", protest.0, key_text),
                    at,
                    division,
                    bout: key,
                    attempt_seq: seq,
                    journal: String::new(),
                    payload_json:
                        serde_json::json!({"kind":"cancelled","cancels":ids,"protest_id":protest.0})
                            .to_string(),
                },
            )?;
        }
    }
    if let Some(side) = winner {
        let seq = target_seq.checked_add(1).ok_or(CHANGED)?;
        insert_outbox_row(
            c,
            &OutboxItem {
                id: format!("protest-{}-award", protest.0),
                at,
                division,
                bout: target,
                attempt_seq: seq,
                journal: String::new(),
                payload_json: serde_json::json!({
                    "kind":"decided", "side":side, "method":WinMethod::ProtestDecision,
                    "protest_id":protest.0
                })
                .to_string(),
            },
        )?;
    }
    Ok(())
}
