use std::collections::BTreeMap;
use std::path::Path;

use champ_bout::UnixMillis;
use champ_core::{
    BoutKey, Date, DivisionId, Protest, ProtestAthlete, ProtestDecision, ProtestId, TimeOfDay,
    Timestamp,
};
use champ_mat::{category_label, Lang, Roster};
use champ_store::{ResultsSnapshot, SecretaryProtestImpact, Store, StoreError};
use chrono::{Datelike, TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};

const UNAVAILABLE: &str = "secretary.protestUnavailable";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtestView {
    workspace: String,
    tournament: String,
    candidates: Vec<Candidate>,
    protests: Vec<ProtestLine>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    division_id: DivisionId,
    bout: BoutKey,
    number: u32,
    category: String,
    red: String,
    blue: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProtestLine {
    id: ProtestId,
    division_id: DivisionId,
    bout: Option<BoutKey>,
    category: String,
    bout_number: Option<u32>,
    coach: String,
    club: String,
    content: String,
    athletes: Vec<String>,
    filed_at: i64,
    ruling: Option<RulingLine>,
    can_change_result: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RulingLine {
    decision: &'static str,
    decided_by: String,
    decided_at: i64,
    reason: String,
    reverted: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileProtest {
    pub workspace: String,
    division_id: DivisionId,
    bout: BoutKey,
    coach: String,
    club: String,
    content: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecideProtest {
    pub workspace: String,
    id: ProtestId,
    decision: SupportedDecision,
    decided_by: String,
    reason: String,
    confirmed: bool,
    expected_impact: Option<SecretaryProtestImpact>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewProtest {
    pub workspace: String,
    id: ProtestId,
    decision: SupportedDecision,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum SupportedDecision {
    Rejected,
    RepeatBout,
    AwardWinToLoser,
}

impl DecideProtest {
    pub fn changes_result(&self) -> bool {
        !matches!(self.decision, SupportedDecision::Rejected)
    }

    pub fn has_review(&self) -> bool {
        self.expected_impact.is_some()
    }
}

impl From<SupportedDecision> for ProtestDecision {
    fn from(value: SupportedDecision) -> Self {
        match value {
            SupportedDecision::Rejected => Self::Rejected,
            SupportedDecision::RepeatBout => Self::RepeatBout,
            SupportedDecision::AwardWinToLoser => Self::AwardWinToLoser,
        }
    }
}

pub fn workspace(path: &Path) -> Result<String, String> {
    path.canonicalize()
        .map(|file| file.to_string_lossy().into_owned())
        .map_err(|_| UNAVAILABLE.to_owned())
}

pub fn check_workspace(path: &Path, expected: &str) -> Result<(), String> {
    if workspace(path)? != expected {
        return Err("secretary.protestChanged".into());
    }
    Ok(())
}

pub fn view(path: &Path, lang: Lang, shared: bool) -> Result<ProtestView, String> {
    let store = Store::open_read_only(path).map_err(public_error)?;
    let data = store.load_results_snapshot().map_err(public_error)?;
    let records = store.load_secretary_protests().map_err(public_error)?;
    let mut bout_numbers = BTreeMap::new();
    let mut categories = BTreeMap::new();
    let mut candidates = Vec::new();
    for item in &data.divisions {
        let category = category_label(&item.division, lang);
        categories.insert(item.division.id, category.clone());
        let Some(bracket) = item.bracket.as_ref() else {
            continue;
        };
        let roster = roster(&data, &item.division);
        for (&key, bout) in &bracket.bouts {
            bout_numbers.insert((item.division.id, key), bout.number);
            if bout.winner.is_none() {
                continue;
            }
            let Ok((Some(red), Some(blue))) = bracket.bout_entrants(key) else {
                continue;
            };
            candidates.push(Candidate {
                division_id: item.division.id,
                bout: key,
                number: bout.number,
                category: category.clone(),
                red: roster.participant(red).name,
                blue: roster.participant(blue).name,
            });
        }
    }
    candidates.sort_by(|a, b| {
        (&a.category, a.number, a.division_id).cmp(&(&b.category, b.number, b.division_id))
    });
    let protests = records
        .into_iter()
        .rev()
        .map(|record| {
            let protest = record.protest;
            let bout_number = protest
                .bout
                .and_then(|bout| bout_numbers.get(&(protest.division_id, bout)).copied());
            ProtestLine {
                id: protest.id,
                division_id: protest.division_id,
                bout: protest.bout,
                category: categories
                    .get(&protest.division_id)
                    .cloned()
                    .unwrap_or(protest.category_number),
                bout_number,
                coach: protest.coach_name,
                club: protest.region_or_club,
                content: protest.content,
                athletes: protest
                    .athletes
                    .into_iter()
                    .map(|athlete| athlete.full_name)
                    .collect(),
                filed_at: record
                    .filed_at_ms
                    .unwrap_or_else(|| millis(protest.filed_at)),
                ruling: protest.ruling.map(|ruling| RulingLine {
                    decision: match ruling.decision {
                        ProtestDecision::Rejected => "rejected",
                        ProtestDecision::RepeatBout => "repeatBout",
                        ProtestDecision::AwardWinToLoser => "awardWinToLoser",
                        _ => "other",
                    },
                    decided_by: ruling.decided_by,
                    decided_at: record
                        .ruled_at_ms
                        .unwrap_or_else(|| millis(ruling.decided_at)),
                    reason: record.reason,
                    reverted: ruling.reverted.len(),
                }),
                can_change_result: !shared && record.can_change_result,
            }
        })
        .collect();
    Ok(ProtestView {
        workspace: workspace(path)?,
        tournament: data.settings.name,
        candidates,
        protests,
    })
}

pub fn file(path: &Path, lang: Lang, input: FileProtest, now: i64) -> Result<(), String> {
    check_workspace(path, &input.workspace)?;
    let coach = required(input.coach, 160)?;
    let club = required(input.club, 160)?;
    let content = required(input.content, 4000)?;
    let mut store = Store::open(path).map_err(public_error)?;
    let data = store.load_results_snapshot().map_err(public_error)?;
    let item = data
        .divisions
        .iter()
        .find(|item| item.division.id == input.division_id)
        .ok_or(UNAVAILABLE)?;
    let bracket = item.bracket.as_ref().ok_or(UNAVAILABLE)?;
    let (Some(red), Some(blue)) = bracket.bout_entrants(input.bout).map_err(|_| UNAVAILABLE)?
    else {
        return Err(UNAVAILABLE.into());
    };
    let roster = roster(&data, &item.division);
    let athletes = [red, blue]
        .into_iter()
        .map(|entrant| {
            let who = roster.participant(entrant);
            ProtestAthlete {
                full_name: who.name,
                region_or_club: who.club,
            }
        })
        .collect();
    store
        .file_secretary_protest(
            Protest {
                id: ProtestId(0),
                division_id: input.division_id,
                bout: Some(input.bout),
                match_ended_at: None,
                filed_at: timestamp(now)?,
                region_or_club: club,
                coach_name: coach,
                athletes,
                category_number: item.division.code.clone().unwrap_or_default(),
                discipline_text: category_label(&item.division, lang),
                dojang: item.mat.map(|n| n.to_string()).unwrap_or_default(),
                chair_name: String::new(),
                content,
                coach_signed: false,
                fee_paid: false,
                ruling: None,
            },
            now,
        )
        .map_err(public_error)?;
    Ok(())
}

pub fn preview(
    path: &Path,
    input: PreviewProtest,
    shared: bool,
) -> Result<SecretaryProtestImpact, String> {
    check_workspace(path, &input.workspace)?;
    if shared {
        return Err("secretary.protestShared".into());
    }
    Store::open_read_only(path)
        .map_err(public_error)?
        .preview_secretary_protest(input.id, input.decision.into())
        .map_err(public_error)
}

pub fn decide(path: &Path, input: DecideProtest, now: i64, shared: bool) -> Result<(), String> {
    check_workspace(path, &input.workspace)?;
    if input.changes_result() {
        if shared {
            return Err("secretary.protestShared".into());
        }
        if !input.confirmed {
            return Err("secretary.protestConfirm".into());
        }
    }
    let decided_by = required(input.decided_by, 160)?;
    let reason = required(input.reason, 4000)?;
    let mut store = Store::open(path).map_err(public_error)?;
    let at = timestamp(now)?;
    let decision = input.decision.into();
    match input.expected_impact {
        Some(impact) => store.rule_secretary_protest_reviewed(
            input.id,
            decision,
            decided_by,
            at,
            UnixMillis(now),
            &reason,
            &impact,
        ),
        None => store.rule_secretary_protest(
            input.id,
            decision,
            decided_by,
            at,
            UnixMillis(now),
            &reason,
        ),
    }
    .map_err(public_error)
}

fn roster(data: &ResultsSnapshot, division: &champ_core::Division) -> Roster {
    Roster::build(division, &data.entries, &data.teams, &data.delegations)
}

fn required(value: String, max: usize) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max || value.contains('\0') {
        return Err("secretary.protestInvalid".into());
    }
    Ok(value.to_owned())
}

fn timestamp(ms: i64) -> Result<Timestamp, String> {
    let date = Utc.timestamp_millis_opt(ms).single().ok_or(UNAVAILABLE)?;
    let date_part =
        Date::new(date.year(), date.month() as u8, date.day() as u8).ok_or(UNAVAILABLE)?;
    let time = TimeOfDay::new(date.hour() as u8, date.minute() as u8).ok_or(UNAVAILABLE)?;
    Ok(Timestamp {
        date: date_part,
        time,
    })
}

fn millis(at: Timestamp) -> i64 {
    Utc.with_ymd_and_hms(
        at.date.year,
        u32::from(at.date.month),
        u32::from(at.date.day),
        u32::from(at.time.hour),
        u32::from(at.time.minute),
        0,
    )
    .single()
    .map_or(0, |value| value.timestamp_millis())
}

fn public_error(error: StoreError) -> String {
    match error {
        StoreError::SecretaryProtest(key) => key.into(),
        StoreError::NotFound(_) => UNAVAILABLE.into(),
        error => {
            tracing::warn!(%error, "could not handle a secretary protest");
            "secretary.protestFailed".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_core::{Side, WinMethod};
    use champ_store::{MatState, OutboxItem};
    use std::path::PathBuf;

    const NOW: i64 = 1_795_447_400_111;

    fn completed() -> (tempfile::TempDir, PathBuf, Store, DivisionId, BoutKey) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("protest.champ");
        let mut store = champ_mat::create_training_tournament(&path, Lang::Ru, 1).unwrap();
        let division = store.list_divisions().unwrap()[0];
        let (d, bracket, _) = store.load_division(division).unwrap();
        let mut bracket = bracket.unwrap();
        let key = bracket.pending_bouts()[0];
        bracket
            .decide(key, Side::Red, WinMethod::ManualEntry)
            .unwrap();
        let number = bracket.bout(key).unwrap().number;
        store
            .save_bout_result(
                &d,
                &bracket,
                &[OutboxItem {
                    id: "standing-before-protest".into(),
                    at: UnixMillis(NOW - 60_000),
                    division,
                    bout: key,
                    attempt_seq: 1,
                    journal: format!("bout-{number:05}-{}.jnl", NOW - 60_000),
                    payload_json:
                        serde_json::json!({"kind":"decided", "side":"Red", "method":"ManualEntry"})
                            .to_string(),
                }],
            )
            .unwrap();
        (folder, path, store, division, key)
    }

    fn request(path: &Path, division: DivisionId, bout: BoutKey) -> FileProtest {
        FileProtest {
            workspace: workspace(path).unwrap(),
            division_id: division,
            bout,
            coach: "Тренер".into(),
            club: "Клуб".into(),
            content: "Проверить итог боя".into(),
        }
    }

    fn decision(path: &Path, mode: SupportedDecision) -> DecideProtest {
        DecideProtest {
            workspace: workspace(path).unwrap(),
            id: ProtestId(1),
            decision: mode,
            decided_by: "Главный судья".into(),
            reason: "Решение комиссии".into(),
            confirmed: true,
            expected_impact: None,
        }
    }

    #[test]
    fn a_ruling_archives_the_old_result_and_survives_restart() {
        let (_folder, path, store, division, key) = completed();
        file(&path, Lang::Ru, request(&path, division, key), NOW).unwrap();
        assert_eq!(
            file(&path, Lang::Ru, request(&path, division, key), NOW),
            Err("secretary.protestDuplicate".into())
        );
        let pending = view(&path, Lang::Ru, false).unwrap();
        assert!(pending.protests[0].can_change_result);
        assert!(pending
            .candidates
            .iter()
            .any(|row| row.bout == key && row.division_id == division));
        assert_eq!(pending.protests[0].filed_at, NOW);
        decide(
            &path,
            decision(&path, SupportedDecision::AwardWinToLoser),
            NOW + 300,
            false,
        )
        .unwrap();
        assert_eq!(
            store
                .load_division(division)
                .unwrap()
                .1
                .unwrap()
                .bout(key)
                .unwrap()
                .winner,
            Some(Side::Blue)
        );
        assert_eq!(store.bracket_revision(division).unwrap().0, 1);
        let outbox = store.load_outbox().unwrap();
        assert_eq!(outbox.len(), 3);
        assert_eq!(outbox[0].id, "standing-before-protest");
        assert!(outbox[1].payload_json.contains("standing-before-protest"));
        assert!(outbox[2].payload_json.contains("ProtestDecision"));
        assert!(outbox[2].journal.is_empty());
        drop(store);
        let opened = view(&path, Lang::Ru, false).unwrap();
        let ruled = opened.protests[0].ruling.as_ref().unwrap();
        assert_eq!(ruled.decision, "awardWinToLoser");
        assert_eq!(ruled.decided_at, NOW + 300);
        assert_eq!(ruled.reason, "Решение комиссии");
        assert!(!opened.protests[0].can_change_result);
        assert_eq!(
            decide(
                &path,
                decision(&path, SupportedDecision::RepeatBout),
                NOW + 500,
                false
            ),
            Err("secretary.protestChanged".into())
        );
    }

    #[test]
    fn reject_is_safe_on_shared_tournament_even_with_a_bout_active() {
        let (_folder, path, mut store, division, key) = completed();
        file(&path, Lang::Ru, request(&path, division, key), NOW).unwrap();
        assert_eq!(
            decide(
                &path,
                decision(&path, SupportedDecision::RepeatBout),
                NOW + 100,
                true
            ),
            Err("secretary.protestShared".into())
        );
        store
            .save_mat_state(Some(&MatState {
                division,
                bout: key,
                journal_path: PathBuf::from("test.jnl"),
                on_board: true,
            }))
            .unwrap();
        assert!(!view(&path, Lang::Ru, false).unwrap().protests[0].can_change_result);
        assert_eq!(
            decide(
                &path,
                decision(&path, SupportedDecision::RepeatBout),
                NOW + 200,
                false
            ),
            Err("secretary.protestActive".into())
        );
        let before = store.load_division(division).unwrap().1;
        decide(
            &path,
            decision(&path, SupportedDecision::Rejected),
            NOW + 300,
            true,
        )
        .unwrap();
        assert_eq!(store.load_division(division).unwrap().1, before);
        assert_eq!(store.load_outbox().unwrap().len(), 1);
        assert_eq!(store.bracket_revision(division).unwrap().0, 0);
    }

    #[test]
    fn changed_workspace_and_superseded_result_cannot_be_ruled_on() {
        let (_folder, path, mut store, division, key) = completed();
        let mut wrong = request(&path, division, key);
        wrong.workspace = "different tournament".into();
        assert_eq!(
            file(&path, Lang::Ru, wrong, NOW),
            Err("secretary.protestChanged".into())
        );
        file(&path, Lang::Ru, request(&path, division, key), NOW).unwrap();
        let (d, bracket, _) = store.load_division(division).unwrap();
        let mut bracket = bracket.unwrap();
        bracket
            .reopen_bout(key, champ_core::RevertCause::Correction)
            .unwrap();
        bracket
            .decide(key, Side::Blue, WinMethod::ManualEntry)
            .unwrap();
        store.save_division(&d, Some(&bracket), None).unwrap();
        assert_eq!(
            decide(
                &path,
                decision(&path, SupportedDecision::AwardWinToLoser),
                NOW + 100,
                false
            ),
            Err("secretary.protestChanged".into())
        );
        assert_eq!(store.load_division(division).unwrap().1.unwrap(), bracket);
    }
}
