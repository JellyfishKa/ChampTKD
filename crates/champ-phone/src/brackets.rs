//! A single bracket for a phone, shared by the live snapshot and the
//! authenticated, on-demand mat bracket browser.

use std::collections::BTreeMap;

use champ_mat::views::{BracketCell, CellState, DivisionDetail, EntrantLine, StageView};

use crate::state::AttendanceStatus;
use crate::{PhoneAthleteInfo, PhoneBracket, PhoneBracketCell};

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrowseReply {
    choices: Vec<(String, String)>,
    division: Option<String>,
    bracket: Option<PhoneBracket>,
    athletes: Vec<PhoneAthleteInfo>,
    attendance: BTreeMap<String, AttendanceStatus>,
}

pub(crate) fn browse(
    directory: Option<&champ_mat::views::MatBrackets>,
    requested: Option<&str>,
    marks: &BTreeMap<String, AttendanceStatus>,
) -> BrowseReply {
    let Some(directory) = directory else {
        return BrowseReply::default();
    };
    let choices = directory.choices();
    let available = |id: &str| choices.iter().any(|(key, _)| key == id);
    // Follow the operator by default. A removed category cannot stay on a
    // phone; select the live one, or the first in the current mat queue.
    let division = requested
        .filter(|id| available(id))
        .map(str::to_owned)
        .or_else(|| directory.current().filter(|id| available(id)))
        .or_else(|| choices.first().map(|(key, _)| key.clone()));
    let detail = division.as_deref().and_then(|id| directory.get(id));
    let (bracket, athletes) = bracket_and_athletes(detail.as_ref());
    let attendance = {
        athletes
            .iter()
            .filter_map(|a| {
                marks
                    .get(&a.key)
                    .copied()
                    .map(|status| (a.key.clone(), status))
            })
            .collect()
    };
    BrowseReply {
        choices,
        division,
        bracket,
        athletes,
        attendance,
    }
}

pub fn stage_label(stage: StageView) -> String {
    match stage {
        StageView::Final => "Final".into(),
        StageView::Semifinal => "1/2".into(),
        StageView::Quarterfinal => "1/4".into(),
        StageView::Fraction { denominator } => format!("1/{denominator}"),
        StageView::ThirdPlace => "3rd".into(),
    }
}

fn cell_state_label(state: CellState) -> &'static str {
    match state {
        CellState::Waiting => "waiting",
        CellState::Ready => "ready",
        CellState::Selected => "selected",
        CellState::OnBoard => "onBoard",
        CellState::Played => "played",
        CellState::Bye => "bye",
    }
}

pub fn entrant_key(division: i64, entrant: &EntrantLine) -> String {
    format!("{}:{}", division, entrant.entry_id.0)
}

fn push_athlete(
    division: i64,
    map: &mut BTreeMap<String, PhoneAthleteInfo>,
    entrant: &EntrantLine,
) {
    let key = entrant_key(division, entrant);
    map.entry(key.clone()).or_insert_with(|| PhoneAthleteInfo {
        key,
        name: entrant.name.clone(),
        club: entrant.club.clone(),
        region: entrant.region.clone(),
        coach: entrant.coach.clone(),
        draw_number: entrant.number,
        team: entrant.team,
    });
}

fn to_phone_cell(division: i64, cell: &BracketCell) -> PhoneBracketCell {
    PhoneBracketCell {
        number: cell.number.and_then(|n| u16::try_from(n).ok()),
        stage: cell
            .position
            .as_ref()
            .map(|p| stage_label(p.stage))
            .unwrap_or_default(),
        state: cell_state_label(cell.state).to_string(),
        red_name: cell.red.as_ref().map(|e| e.name.clone()),
        red_key: cell.red.as_ref().map(|e| entrant_key(division, e)),
        blue_name: cell.blue.as_ref().map(|e| e.name.clone()),
        blue_key: cell.blue.as_ref().map(|e| entrant_key(division, e)),
        winner: cell.winner,
        on_board: cell.state == CellState::OnBoard,
    }
}

pub fn bracket_and_athletes(
    div: Option<&DivisionDetail>,
) -> (Option<PhoneBracket>, Vec<PhoneAthleteInfo>) {
    let Some(div) = div else {
        return (None, Vec::new());
    };
    let Some(bracket) = div.bracket.as_ref() else {
        return (None, Vec::new());
    };
    let mut athletes = BTreeMap::new();
    for cell in bracket
        .rounds
        .iter()
        .flatten()
        .chain(bracket.third_place.iter())
    {
        if let Some(red) = &cell.red {
            push_athlete(div.id.0, &mut athletes, red);
        }
        if let Some(blue) = &cell.blue {
            push_athlete(div.id.0, &mut athletes, blue);
        }
    }
    let phone_bracket = PhoneBracket {
        category: div.label.clone(),
        rounds: bracket
            .rounds
            .iter()
            .map(|round| round.iter().map(|c| to_phone_cell(div.id.0, c)).collect())
            .collect(),
        third_place: bracket
            .third_place
            .as_ref()
            .map(|c| to_phone_cell(div.id.0, c)),
    };
    (Some(phone_bracket), athletes.into_values().collect())
}
