//! Plan the next selection, never an automatic start. Derive a deferred final
//! from confirmed results, so reopening a tournament cannot restart the timer.
use crate::{recovery, setup::queue_order};
use champ_bout::UnixMillis;
use champ_core::{BoutKey, Bracket, Division, DivisionId, EntryId, Participant, Side, Team};
use champ_store::{Store, StoreError};
use serde::Serialize;

const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };
const REST_MS: i64 = 120_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinalRecovery {
    pub division: DivisionId,
    pub until_ms: i64,
    pub interlude: Option<DivisionId>,
    #[serde(skip)]
    pub(crate) final_bout: BoutKey,
    #[serde(skip)]
    pub(crate) interlude_bout: Option<BoutKey>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraPair {
    pub division: DivisionId,
    pub key: BoutKey,
    pub until_ms: i64,
}

#[derive(Default)]
pub(crate) struct Selection {
    pub extra: Option<ExtraPair>,
    pub next: Option<(DivisionId, BoutKey)>,
    pub recovery: Option<FinalRecovery>,
}

type Pair = [Option<Participant>; 2];

// Walk back along a finalist's path, through any empty slots, until the
// last actual win. A bronze bout or a skipped round cannot start a rest.
fn feeder(b: &Bracket, key: BoutKey, side: u32) -> Option<BoutKey> {
    let BoutKey::Main { mut round, pair } = key else {
        return None;
    };
    let (red, blue) = b.bout_entrants(key).ok()?;
    let finalist = if side == 0 { red? } else { blue? };
    let mut position = pair.checked_mul(2)?.checked_add(side)?;
    while round < b.depth {
        round += 1;
        let parent = BoutKey::Main {
            round,
            pair: position,
        };
        let (red, blue) = b.bout_entrants(parent).ok()?;
        if let Ok(bout) = b.bout(parent) {
            let winner = match bout.winner? {
                Side::Red => red?,
                Side::Blue => blue?,
            };
            return (winner == finalist).then_some(parent);
        }
        let branch = match (red, blue) {
            (Some(id), None) if id == finalist => 0,
            (None, Some(id)) if id == finalist => 1,
            _ => return None,
        };
        position = position.checked_mul(2)?.checked_add(branch)?;
    }
    None
}

struct ReadyFinal {
    key: BoutKey,
    pair: Pair,
    feeders: [Option<BoutKey>; 2],
}

struct Ready {
    division: Division,
    key: BoutKey,
    pair: Pair,
    finals: Vec<ReadyFinal>,
    pairs: Vec<(BoutKey, Pair)>,
}

impl Ready {
    fn new(division: Division, b: &Bracket) -> Option<Self> {
        let mut pending = b.pending_bouts();
        pending.sort_by_key(|&k| b.bout(k).map_or(u32::MAX, |bout| bout.number));
        let key = *pending.first()?;
        let member = |id| {
            division
                .entrants
                .iter()
                .find(|e| Some(e.id) == id)
                .map(|e| e.participant)
        };
        let players = |k| {
            let (r, l) = b.bout_entrants(k).ok()?;
            Some([member(r), member(l)])
        };
        let pair = players(key)?;
        let pairs = pending
            .iter()
            .filter_map(|&k| Some((k, players(k)?)))
            .collect();
        // A festival contains several finals within one division. A part's
        // final may already be ready even if the lowest number belongs to
        // another part. Keep the actual pair rather than only the division.
        let finals = pending
            .into_iter()
            .filter(|&k| {
                k == FINAL
                    || matches!(k, BoutKey::Main{round,..}
                if b.festival.as_ref().is_some_and(|f| f.main_round.checked_add(1) == Some(round))
                    && b.bout_part(k).is_some())
            })
            .filter_map(|key| {
                Some(ReadyFinal {
                    key,
                    pair: players(key)?,
                    feeders: [feeder(b, key, 0), feeder(b, key, 1)],
                })
            })
            .collect();
        Some(Self {
            division,
            key,
            pair,
            finals,
            pairs,
        })
    }

    fn final_after(&self, bout: BoutKey) -> Option<Self> {
        let target = self
            .finals
            .iter()
            .find(|f| f.feeders.contains(&Some(bout)))?;
        Some(Self {
            division: self.division.clone(),
            key: target.key,
            pair: target.pair,
            finals: Vec::new(),
            pairs: Vec::new(),
        })
    }

    fn selection(&self) -> Selection {
        Selection {
            next: Some((self.division.id, self.key)),
            recovery: None,
            extra: None,
        }
    }

    fn athletes(pair: Pair, teams: &[Team]) -> Option<Vec<EntryId>> {
        let mut ids = Vec::new();
        for participant in pair {
            match participant? {
                Participant::Athlete(id) => ids.push(id),
                Participant::Team(id) => {
                    let team = teams.iter().find(|t| t.id == id && !t.members.is_empty())?;
                    ids.extend(team.members.iter().map(|m| m.entry_id));
                }
            }
        }
        Some(ids)
    }

    fn replacement(
        &self,
        before: &Ready,
        teams: &[Team],
        resting: &[EntryId],
    ) -> Option<(DivisionId, BoutKey)> {
        let (day, block, _, _) = queue_order(&before.division);
        let (next_day, next_block, _, _) = queue_order(&self.division);
        let programme = |d: champ_core::Discipline| match d {
            champ_core::Discipline::Tul => 0u8,
            champ_core::Discipline::Sparring(_) | champ_core::Discipline::Traditional => 1,
            _ => 2,
        };
        if (day, block) != (next_day, next_block)
            || programme(self.division.discipline) != programme(before.division.discipline)
        {
            return None;
        }
        self.pairs.iter().find_map(|&(key, pair)| {
            if (self.division.id, key) == (before.division.id, before.key) {
                return None;
            }
            let next = Self::athletes(pair, teams)?;
            next.iter()
                .all(|id| !resting.contains(id))
                .then_some((self.division.id, key))
        })
    }
}

pub(crate) fn plan(
    store: &Store,
    ids: &[DivisionId],
    mat: Option<u16>,
    current: Option<DivisionId>,
    now: UnixMillis,
    remote: Option<&(dyn Fn(u16) -> bool + Send)>,
) -> Result<Selection, StoreError> {
    let mut ready = Vec::new();
    let mut ordered = mat.is_some();
    let mut owners = std::collections::BTreeMap::new();
    let mut local = std::collections::BTreeMap::new();
    for &id in ids {
        let (division, bracket, _) = store.load_division(id)?;
        ordered |= division.code.is_some();
        let assigned = if mat.is_some() {
            mat
        } else {
            store.division_mat(id)?
        };
        if let (Some(paired), Some(n)) = (remote, assigned) {
            if *owners.entry(n).or_insert_with(|| paired(n)) {
                continue;
            }
        }
        local.insert(id, assigned);
        if let Some(item) = bracket.as_ref().and_then(|b| Ready::new(division, b)) {
            ready.push(item);
        }
    }
    if ordered {
        ready.sort_by_key(|r| queue_order(&r.division));
    } else {
        ready.sort_by_key(|r| (r.division.seq, r.division.id));
    }
    let find = |id| ready.iter().find(|r| r.division.id == id);
    let Some(first) = ready.first() else {
        return Ok(Selection::default());
    };
    let same_block = |r: &Ready| {
        let (day, block, _, _) = queue_order(&r.division);
        let (first_day, first_block, _, _) = queue_order(&first.division);
        !ordered || (day, block) == (first_day, first_block)
    };
    let fallback = current
        .and_then(find)
        .filter(|r| same_block(r))
        .unwrap_or(first);
    if !ready.iter().any(|r| !r.finals.is_empty()) {
        return Ok(fallback.selection());
    }
    let rows = store.load_outbox()?;
    // Apply all cancellations before walking backwards. Undo deliberately stops
    // at a cancelled result, while the rest period from the previous fight survives.
    let home = local.get(&fallback.division.id);
    let same_mat = |r: &Ready| local.get(&r.division.id) == home;
    // LAN imports append older rounds at the end of the receiver's outbox.
    // Those bouts did not take place during the local finalists' rest.
    let mut history = recovery::standing_results(&rows);
    history.retain(|r| local.get(&r.division) == home);
    history.sort_by_key(|r| r.at.0);
    // A semifinal can feed an already pending part final or an overall
    // final. Remember the most recent feeder for each pair, not both semis.
    // Look past a single optional additional bout, without advancing an
    // unrelated entire category ahead of the first final.
    let mut seen = std::collections::BTreeSet::new();
    let mut finals = Vec::new();
    for (offset, row) in history
        .into_iter()
        .rev()
        .filter(|r| seen.insert((r.division, r.bout)))
        .take(3)
        .enumerate()
    {
        let Some(finalist) = find(row.division)
            .filter(|r| same_block(r))
            .and_then(|r| r.final_after(row.bout))
        else {
            continue;
        };
        if !finals.iter().any(|(_, _, f): &(usize, i64, Ready)| {
            (f.division.id, f.key) == (finalist.division.id, finalist.key)
        }) {
            finals.push((
                offset,
                row.at.0.min(now.0).saturating_add(REST_MS),
                finalist,
            ));
        }
    }
    let Some((count, until_ms, first_final)) = finals.last() else {
        return Ok(fallback.selection());
    };
    let mut choice = first_final.selection();
    let teams = if ready
        .iter()
        .any(|r| r.division.mode != champ_core::Mode::Individual)
    {
        store.load_teams()?
    } else {
        Vec::new()
    };
    // A quick interlude may itself have produced another final. Filter each
    // candidate against *all* resting finalists before choosing a replacement,
    // so an ineligible first pair cannot hide a valid later one.
    let resting = finals
        .iter()
        .filter(|(_, deadline, _)| now.0 < *deadline)
        .try_fold(Vec::new(), |mut ids, (_, _, target)| {
            ids.extend(Ready::athletes(target.pair, &teams)?);
            Some(ids)
        });
    let replacement = |before: &Ready| {
        let resting = resting.as_deref()?;
        let index = ready
            .iter()
            .position(|r| r.division.id == before.division.id)?;
        // Other subgroups of this draw are eligible too. Respect the mat,
        // competition day and the tul-before-sparring order even on wrap.
        ready[index + 1..]
            .iter()
            .chain(&ready[index..=index])
            .chain(&ready[..index])
            .filter(|r| same_mat(r))
            .find_map(|r| r.replacement(before, &teams, resting))
    };
    let (latest_offset, latest_until, latest) = &finals[0];
    if *count == 1 && now.0 < *until_ms {
        // The first interlude was unusually short. Calling another pair
        // is optional and must never steal the final or start a fight.
        choice.extra = replacement(first_final).map(|(division, key)| ExtraPair {
            division,
            key,
            until_ms: *until_ms,
        });
    }
    if *latest_offset == 0 && now.0 < *latest_until {
        // A manual selection or LAN import can leave two pending finals with
        // a common athlete. The older one cannot replace the newer one's rest.
        let independent = Ready::athletes(first_final.pair, &teams)
            .zip(Ready::athletes(latest.pair, &teams))
            .is_some_and(|(earlier, later)| earlier.iter().all(|id| !later.contains(id)));
        // Refresh preserves the operator's selection. If that is the older
        // final, attach the shared athlete's newer deadline to that selection.
        let protected = if !independent && current == Some(first_final.division.id) {
            first_final
        } else {
            latest
        };
        if *count == 0 || !independent {
            choice = protected.selection();
            if let Some(other) = replacement(protected) {
                choice.next = Some(other);
            }
        }
        let interlude = choice.next.filter(|(id, _)| *id != protected.division.id);
        choice.recovery = Some(FinalRecovery {
            division: protected.division.id,
            final_bout: protected.key,
            until_ms: *latest_until,
            interlude: interlude.map(|(id, _)| id),
            interlude_bout: interlude.map(|(_, k)| k),
        });
    }
    Ok(choice)
}
