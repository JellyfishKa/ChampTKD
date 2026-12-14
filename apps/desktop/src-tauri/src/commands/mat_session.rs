//! Detach a local mat without resetting the tournament, its secretary or any other mat.

use super::{current_lan_client, equipment, lan, lock, mat_backup, AppState};
use std::path::{Path, PathBuf};

const ACTIVE: &str = "A bout is still on the board";
const NOT_OPEN: &str = "matSession.notOpen";
const BACKUP_FAILED: &str = "matSession.backupFailed";
const SAVE_FAILED: &str = "matSession.saveFailed";

impl AppState {
    /// Also check the persisted marker during startup/recovery, when the UI may
    /// have no operator view yet. A selected pair or a shown winner is not live.
    pub(super) fn check_mat_idle(&self, source: &Path) -> Result<(), String> {
        if self.bout_on_board() {
            return Err(ACTIVE.into());
        }
        if !self.mat_is_open() && !source.try_exists().map_err(|_| SAVE_FAILED)? {
            // A missing file at startup has no running bout. Never create it here.
            return Ok(());
        }
        let persisted = champ_store::Store::open_read_only(source)
            .and_then(|store| store.load_mat_state())
            .map_err(|error| {
                tracing::warn!(%error, "Cannot verify the last bout before leaving this mat");
                SAVE_FAILED
            })?;
        if persisted.is_some_and(|bout| bout.on_board) {
            return Err(ACTIVE.into());
        }
        Ok(())
    }

    /// Caller holds mat_actions until the UI has been notified. Failed copies and
    /// settings writes must leave the live worker and its retry loop intact.
    pub(crate) fn finish_mat(&self, backup: bool) -> Result<Option<PathBuf>, String> {
        let settings = self.current();
        let source = settings.last_tournament.as_deref().ok_or(NOT_OPEN)?;
        let client = current_lan_client(self);
        // Only a failed startup with no running worker may forget an unavailable
        // path. The UI explicitly warns that delivery could not be verified.
        // Re-check the file in case a removable drive has since been reconnected.
        let failed_start = !self.mat_is_open() && lock(&self.notice).is_some() && client.is_none();
        let unavailable = match self.check_mat_idle(source) {
            Ok(()) => failed_start && !source.exists(),
            Err(error) if failed_start && error == SAVE_FAILED => true,
            Err(error) => return Err(error),
        };
        if unavailable && backup {
            return Err(BACKUP_FAILED.into());
        }
        let finish = || {
            let copy = if backup {
                let path = mat_backup::create(source, &self.data_dir, settings.last_mat);
                Some(path.map_err(|error| {
                    tracing::warn!(%error, "Mat backup failed, keeping the session open");
                    BACKUP_FAILED
                })?)
            } else {
                if !unavailable {
                    lan::ensure_join_preserves_results(source, client.as_ref())?;
                }
                None
            };
            tracing::info!(mat = ?settings.last_mat, backup, "Finishing local mat session");
            self.update(|s| {
                s.last_tournament = None;
                s.last_mat = None;
                s.last_mat_practice = None;
                s.practice_source = None;
            })
            .map_err(|error| {
                tracing::warn!(%error, "Cannot persist session change, keeping the mat open");
                SAVE_FAILED
            })?;
            Ok(copy)
        };
        let copy = match &client {
            Some(previous) => previous.with_stopped_sender(finish)?,
            None => finish()?,
        };
        lock(&self.lan_client).take();
        self.phone_remotes.stop();
        drop(self.take_mat());
        self.phone_remotes.detach_tournament();
        equipment::lock(&self.equipment).closing_mat();
        lock(&self.notice).take();
        Ok(copy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{create_training, lan_sync_status, settings, Settings};
    use champ_core::BoutKey;
    use champ_store::{MatState, Store};

    fn setup(root: &Path) -> (AppState, PathBuf) {
        let path = root.join("original.champ");
        create_training(&path, settings::Language::Ru, 1204).unwrap();
        let saved = Settings {
            last_tournament: Some(path.clone()),
            secretary_tournament: Some(path.clone()),
            last_mat: Some(1),
            last_mat_practice: Some(false),
            port_override: Some("COM27".into()),
            ..Settings::default()
        };
        settings::save(root, &saved).unwrap();
        (AppState::new(root.into(), root.into(), saved), path)
    }

    #[test]
    fn finish_detaches_only_local_mat_even_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (state, path) = setup(dir.path());
        let original = Store::open_read_only(&path)
            .unwrap()
            .list_divisions()
            .unwrap();
        let host = path.with_extension("lan");
        std::fs::write(&host, br#"{"code":"example","mats":{}}"#).unwrap();
        assert_eq!(state.finish_mat(false).unwrap(), None);
        let saved = settings::load(dir.path());
        assert_eq!(saved, state.current());
        assert!(saved.last_tournament.is_none() && saved.last_mat.is_none());
        assert!(saved.last_mat_practice.is_none() && saved.practice_source.is_none());
        assert_eq!(saved.port_override.as_deref(), Some("COM27"));
        assert_eq!(saved.secretary_tournament.as_ref(), Some(&path));
        assert!(host.is_file());
        assert!(!dir.path().join("mat-backups").exists());
        assert_eq!(state.finish_mat(true).unwrap_err(), NOT_OPEN);
        assert_eq!(
            Store::open_read_only(&path)
                .unwrap()
                .list_divisions()
                .unwrap(),
            original
        );
    }

    #[test]
    fn active_bout_protects_both_actions_even_before_view_is_ready() {
        let dir = tempfile::tempdir().unwrap();
        let (state, path) = setup(dir.path());
        let mut store = Store::open(&path).unwrap();
        let active = MatState {
            division: store.list_divisions().unwrap()[0],
            bout: BoutKey::Main { round: 1, pair: 0 },
            journal_path: "1/live.jnl".into(),
            on_board: true,
        };
        store.save_mat_state(Some(&active)).unwrap();
        for backup in [false, true] {
            assert_eq!(state.finish_mat(backup).unwrap_err(), ACTIVE);
            assert_eq!(store.load_mat_state().unwrap().as_ref(), Some(&active));
            assert_eq!(state.current().last_tournament.as_ref(), Some(&path));
        }
        store.save_mat_state(None).unwrap();
        let copy = state.finish_mat(true).unwrap().unwrap();
        assert_eq!(
            Store::open_read_only(&copy)
                .unwrap()
                .list_divisions()
                .unwrap(),
            store.list_divisions().unwrap()
        );
        assert!(path.exists());
        assert!(settings::load(dir.path()).last_tournament.is_none());
    }

    #[test]
    fn failed_backup_or_settings_write_keeps_previous_session() {
        let dir = tempfile::tempdir().unwrap();
        let (state, path) = setup(dir.path());
        let before = state.current();
        let epoch = state.lan_epoch.load(std::sync::atomic::Ordering::Acquire);
        std::fs::write(dir.path().join("mat-backups"), b"occupied").unwrap();
        assert_eq!(state.finish_mat(true).unwrap_err(), BACKUP_FAILED);
        assert_eq!(state.current(), before);
        std::fs::create_dir(dir.path().join("settings.json.tmp")).unwrap();
        assert_eq!(state.finish_mat(false).unwrap_err(), SAVE_FAILED);
        assert_eq!(state.current(), before);
        assert_eq!(settings::load(dir.path()), before);
        assert_eq!(
            state.lan_epoch.load(std::sync::atomic::Ordering::Acquire),
            epoch
        );
        assert!(path.is_file());
    }

    #[test]
    fn explicitly_forget_unavailable_file_without_faking_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let (state, path) = setup(dir.path());
        std::fs::remove_file(&path).unwrap();
        let pairing = path.with_extension("mat");
        std::fs::write(
            &pairing,
            br#"{"address":"127.0.0.1:1234","mat":1,"code":"example"}"#,
        )
        .unwrap();
        *lock(&state.notice) = Some(crate::mat::probe(&path).unwrap_err());
        assert_eq!(state.finish_mat(true).unwrap_err(), BACKUP_FAILED);
        assert!(state.status().notice.is_some());
        assert_eq!(state.current().last_tournament.as_ref(), Some(&path));
        assert_eq!(state.finish_mat(false).unwrap(), None);
        assert!(state.status().notice.is_none());
        assert!(pairing.is_file() && !path.exists());
        assert!(settings::load(dir.path()).last_tournament.is_none());
    }

    #[test]
    fn expired_credentials_are_distinct_from_a_network_interruption() {
        let mut failures = 1;
        let result = Err::<(), _>(lan::PAIRING_EXPIRED.to_owned());
        assert_eq!(
            lan_sync_status(None, &mut failures, &result),
            Some(lan::PAIRING_EXPIRED)
        );
        assert_eq!(failures, 0);
    }
}
