use super::*;

pub fn correct_entry(
    source: &Path,
    target: &Path,
    payload: EntryCorrectionInput,
) -> Result<SecretaryDocument, String> {
    if !matches!(payload.source.as_str(), "mandate" | "email")
        || payload.document.chars().count() > 160
    {
        return Err("secretary.errors.rowRequired".into());
    }
    let mut document = load(source)?;
    let source_store = Store::open(source).map_err(report_failure)?;
    if source_store
        .load_mat_state()
        .map_err(report_failure)?
        .is_some_and(|state| state.on_board)
    {
        return Err("secretary.errors.boutOnBoard".into());
    }
    let mut entries = source_store.load_entries().map_err(report_failure)?;
    let position = entries
        .iter()
        .position(|entry| entry.id.0 == payload.entry_id)
        .ok_or("secretary.errors.rowAthlete")?;
    let before = entries[position].clone();
    let mut parsed = Vec::new();
    let mut row = payload.row.clone();
    let imported = document.input.legacy_groups.is_some();
    if imported {
        row.row_no = 1;
    }
    import_workbooks(
        std::slice::from_ref(&row),
        &[],
        &before.disciplines,
        &mut Vec::new(),
        &mut parsed,
        imported,
    )?;
    let mut after = parsed.into_iter().next().ok_or(FAILED)?;
    let date = document.input.date.unwrap_or(DEMO_DATE);
    if after.birth_date.is_none_or(|born| {
        champ_core::age_on(champ_core::AgeRule::FullYearsOnDate, born, date).is_none()
    }) {
        return Err("secretary.errors.rowYear".into());
    }
    after.id = before.id;
    after.delegation_id = before.delegation_id;
    after.source_file = before.source_file;
    after.is_judge = before.is_judge;
    after.document = if payload.document.trim().is_empty() {
        None
    } else {
        Some(champ_core::parse_document(&payload.document).ok_or("secretary.errors.rowRequired")?)
    };
    if entries.iter().any(|entry| {
        entry.id != after.id
            && MatchKey::of(&entry.full_name) == MatchKey::of(&after.full_name)
            && entry.birth_date == after.birth_date
            && entry.sex == after.sex
    }) {
        return Err("secretary.errors.duplicateAthlete".into());
    }
    let mut changes = champ_core::diff_entry(&before, &after);
    let label = |qualification: Option<Qualification>| {
        qualification
            .map(|q| match q.kind() {
                champ_core::QualKind::Gup(n) => format!("{n} гуп"),
                champ_core::QualKind::Dan(n) => format!("{n} дан"),
            })
            .unwrap_or_default()
    };
    for change in &mut changes {
        match change.field {
            champ_core::EntryField::TechQual => {
                change.before = label(before.tech_qual);
                change.after = label(after.tech_qual);
            }
            champ_core::EntryField::TulQual => {
                change.before = label(before.tul_qual);
                change.after = label(after.tul_qual);
            }
            _ => {}
        }
    }
    if changes.is_empty() {
        return Err("secretary.errors.noChanges".into());
    }
    document.input.correction_log.push(SecretaryCorrection {
        athlete_id: after.id.0,
        name: after.full_name.clone(),
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(report_failure)?
            .as_secs(),
        source: payload.source,
        paid: payload.paid,
        fields: changes
            .iter()
            .map(|change| format!("{:?}", change.field))
            .collect(),
        before: changes.iter().map(|change| change.before.clone()).collect(),
        after: changes.iter().map(|change| change.after.clone()).collect(),
        check_category: true,
    });
    // A later preview uses these validated values rather than the original imported row.
    document
        .input
        .entry_overrides
        .insert(after.id.0, after.clone());
    document
        .input
        .entry_form_overrides
        .insert(after.id.0, payload.row);
    if let Some(mandate) = document.input.mandate_by_athlete.get_mut(&after.id.0) {
        mandate.weight_grams = None;
        mandate.qualification = None;
    }
    if let Some(athlete) = document
        .preview
        .athletes
        .iter_mut()
        .find(|athlete| athlete.id == after.id.0)
    {
        athlete.name = after.full_name.clone();
        athlete.club = after.affiliation.club.clone();
        athlete.applicant = after.affiliation.department.clone();
        athlete.region = after.affiliation.region.clone();
        athlete.coach = after.affiliation.coach.clone();
        athlete.weight_grams = after.weight.map_or(0, Weight::as_grams);
        athlete.qualification = after.tech_qual.map(|q| match q.kind() {
            champ_core::QualKind::Gup(n) => format!("{n} гуп"),
            champ_core::QualKind::Dan(n) => format!("{n} дан"),
        });
    }
    entries[position] = after;
    let teams = source_store.load_teams().map_err(report_failure)?;
    let settings = source_store.load_settings().map_err(report_failure)?;
    let scheme = source_store
        .load_scheme(settings.scheme_id)
        .map_err(report_failure)?;
    document.preview.weight_warnings =
        stored_weight_warnings(&document.input, &entries, &settings, &scheme)?;
    let eligibility = GroupingInput {
        settings: &settings,
        scheme: &scheme,
        entries: &entries,
        teams: &teams,
    };
    let names: BTreeMap<_, _> = entries
        .iter()
        .map(|entry| (Participant::Athlete(entry.id), entry.full_name.as_str()))
        .chain(
            teams
                .iter()
                .map(|team| (Participant::Team(team.id), team.name.as_str())),
        )
        .collect();
    let all = source_store
        .list_divisions()
        .map_err(report_failure)?
        .into_iter()
        .map(|id| source_store.load_division(id))
        .collect::<Result<Vec<_>, _>>()
        .map_err(report_failure)?;
    for (stored, bracket, _) in &all {
        let Some(displayed) = document
            .preview
            .divisions
            .iter_mut()
            .find(|division| division.id == crate::secretary_groups::key(stored))
        else {
            continue;
        };
        displayed.entrants = group_entrants(stored, &names);
        displayed.late_entries = late_entries(stored, &all, &eligibility, &document.input, &names);
        if let Some(bracket) = bracket {
            let entrants: BTreeMap<_, _> = stored
                .entrants
                .iter()
                .filter_map(|entry| names.get(&entry.participant).map(|name| (entry.id, *name)))
                .collect();
            displayed.matches = bracket
                .bouts
                .iter()
                .filter_map(|(&key, bout)| {
                    let champ_core::BoutKey::Main { round, .. } = key else {
                        return None;
                    };
                    let (red, blue) = bracket.bout_entrants(key).ok()?;
                    let name = |id| entrants.get(&id).map(|value| (*value).to_owned());
                    Some(SecretaryMatch {
                        number: bout.number,
                        round,
                        red: red.and_then(name),
                        blue: blue.and_then(name),
                        winner: None,
                    })
                })
                .collect();
            displayed.matches.sort_by_key(|bout| bout.number);
        }
    }
    crate::commands::copy_tournament(source, target)?;
    let result = (|| {
        let mut store = Store::open(target).map_err(report_failure)?;
        let json =
            serde_json::to_string(&(&document.input, &document.preview)).map_err(report_failure)?;
        store
            .save_entries_with_secretary_document(&entries, &json)
            .map_err(report_failure)
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(target);
        return Err(error);
    }
    Ok(document)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secretary_excel::{WorkbookImport, WorkbookKind};

    fn source(path: &Path, count: usize) {
        let rows = (0..count)
            .map(|index| format!("Учебный {index}\tКлуб\t2010\tМ\t60"))
            .collect::<Vec<_>>()
            .join("\n");
        let input: SecretaryInput =
            serde_json::from_value(serde_json::json!({"name":"Кубок", "signups":rows})).unwrap();
        prepare(path, input).unwrap();
    }

    fn payload(path: &Path) -> EntryCorrectionInput {
        let WorkbookImport::Signup(rows) = registered_workbooks(path, WorkbookKind::Signup)
            .unwrap()
            .remove(0)
        else {
            panic!()
        };
        let mut row = rows[0].clone();
        row.full_name = "Исправленный участник".into();
        row.club = "Другой клуб".into();
        row.region = "Регион".into();
        row.department = "Заявитель".into();
        EntryCorrectionInput {
            entry_id: row.row_no as i64,
            row,
            document: "на оформлении".into(),
            source: "email".into(),
            paid: false,
        }
    }

    #[test]
    fn generic_correction_preserves_played_draw_and_source_and_refreshes_exports() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original.champ");
        let target = dir.path().join("corrected.champ");
        source(&original, 4);
        let mut store = Store::open(&original).unwrap();
        let division = store.list_divisions().unwrap()[0];
        let key = store
            .load_division(division)
            .unwrap()
            .1
            .unwrap()
            .pending_bouts()[0];
        store
            .record_attempt(
                division,
                key,
                champ_core::Attempt {
                    seq: 1,
                    scores: champ_core::AttemptScores::None,
                    outcome: champ_core::AttemptOutcome::Winner {
                        side: champ_core::Side::Red,
                        method: champ_core::WinMethod::ManualEntry,
                    },
                    duration_seconds: None,
                },
            )
            .unwrap();
        let before = store.load_division(division).unwrap();
        let corrected = correct_entry(&original, &target, payload(&original)).unwrap();
        let copy = Store::open(&target).unwrap();
        assert_eq!(copy.load_division(division).unwrap(), before);
        assert_eq!(
            copy.load_entries().unwrap()[0].full_name,
            "Исправленный участник"
        );
        assert_eq!(store.load_entries().unwrap()[0].full_name, "Учебный 0");
        assert_eq!(corrected.preview.athletes[0].applicant, "Заявитель");
        assert!(corrected.input.correction_log[0]
            .fields
            .contains(&"FullName".into()));
        assert_eq!(
            preview(corrected.input).unwrap().athletes[0].name,
            "Исправленный участник"
        );
        let forms = registered_workbooks(&target, WorkbookKind::Ldj).unwrap();
        assert!(forms.iter().any(|form| matches!(form, WorkbookImport::Ldj(file) if file.region == "Регион" && file.rows[0].document == "на оформлении")));
    }

    #[test]
    fn federation_correction_is_persisted_logged_and_exported_separately_from_department() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original.champ");
        let target = dir.path().join("federation.champ");
        source(&original, 4);
        let WorkbookImport::Signup(mut rows) =
            registered_workbooks(&original, WorkbookKind::Signup)
                .unwrap()
                .remove(0)
        else {
            panic!("expected signup workbook")
        };
        let mut row = rows.remove(0);
        row.federation = "Учебная федерация".into();
        let corrected = correct_entry(
            &original,
            &target,
            EntryCorrectionInput {
                entry_id: row.row_no as i64,
                row,
                document: String::new(),
                source: "email".into(),
                paid: false,
            },
        )
        .unwrap();
        let copy = Store::open(&target).unwrap();
        assert_eq!(
            copy.load_entries().unwrap()[0].affiliation.federation,
            "Учебная федерация"
        );
        assert_eq!(
            Store::open(&original).unwrap().load_entries().unwrap()[0]
                .affiliation
                .federation,
            ""
        );
        assert!(corrected.input.correction_log[0]
            .fields
            .contains(&"Federation".into()));
        let WorkbookImport::Signup(rows) = registered_workbooks(&target, WorkbookKind::Signup)
            .unwrap()
            .remove(0)
        else {
            panic!("expected signup workbook")
        };
        assert_eq!(rows[0].federation, "Учебная федерация");
        assert_ne!(rows[0].department, rows[0].federation);
    }

    #[test]
    fn active_bout_and_future_birth_refuse_without_creating_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original.champ");
        let target = dir.path().join("corrected.champ");
        source(&original, 4);
        let mut future = payload(&original);
        future.row.birth_date = "01.01.2099".into();
        assert_eq!(
            correct_entry(&original, &target, future).unwrap_err(),
            "secretary.errors.rowYear"
        );
        let mut store = Store::open(&original).unwrap();
        let division = store.list_divisions().unwrap()[0];
        let bout = store
            .load_division(division)
            .unwrap()
            .1
            .unwrap()
            .pending_bouts()[0];
        store
            .save_mat_state(Some(&champ_store::MatState {
                division,
                bout,
                journal_path: "active.jsonl".into(),
                on_board: true,
            }))
            .unwrap();
        assert_eq!(
            correct_entry(&original, &target, payload(&original)).unwrap_err(),
            "secretary.errors.boutOnBoard"
        );
        assert!(!target.exists());
    }

    #[test]
    fn filled_ldj_forms_split_fifty_rows_and_keep_actual_registered_data() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original.champ");
        source(&original, 51);
        let forms = registered_workbooks(&original, WorkbookKind::Ldj).unwrap();
        assert_eq!(forms.len(), 2);
        let counts: Vec<_> = forms
            .iter()
            .map(|form| match form {
                WorkbookImport::Ldj(file) => file.rows.len(),
                _ => panic!(),
            })
            .collect();
        assert_eq!(counts, [50, 1]);
        let WorkbookImport::Signup(rows) = registered_workbooks(&original, WorkbookKind::Signup)
            .unwrap()
            .remove(0)
        else {
            panic!()
        };
        assert_eq!(rows.len(), 51);
        assert_eq!(rows[0].full_name, "Учебный 0");
    }
}
