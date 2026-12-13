//! Real TCP pairings and log transfers. All files and listeners are local to the test.
use super::{join, Client, Host, Upload};
use crate::{competition_logs, logging::tournament_log_dir, secretary};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, net::TcpListener, path::Path, sync::Mutex};

const LOG: &str = "app-0123456789abcdef0123456789abcdef.log";

fn serve(head: &Path) -> Host {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let ip = socket.local_addr().unwrap().ip();
    Host::serve(head.to_owned(), socket, ip).unwrap()
}

fn connect(host: &Host, dir: &Path, mat: u16, bytes: &[u8]) -> Client {
    let folder = dir.join(format!("laptop-{mat}"));
    fs::create_dir(&folder).unwrap();
    // Both laptops deliberately use identical names for the tournament and its log.
    let db = folder.join("copy.champ");
    let client = join(&host.info.address, &host.info.code, mat, db.clone()).unwrap();
    client.synchronize(&Mutex::new(()), || Ok(())).unwrap();
    let logs = tournament_log_dir(&db);
    fs::create_dir(&logs).unwrap();
    fs::write(logs.join(LOG), bytes).unwrap();
    fs::write(logs.join("unrelated.log"), "private").unwrap();
    client
}

#[test]
fn log_copies_stay_separate_across_failed_delivery_and_host_restart() {
    let dir = tempfile::tempdir().unwrap();
    let head = dir.path().join("head.champ");
    let mut input: secretary::SecretaryInput = serde_json::from_value(serde_json::json!({
        "name":"Test cup",
        "signups":"Red One\tRed Club\t2010\tМ\t60\nBlue One\tBlue Club\t2010\tМ\t60\nRed Two\tRed Club\t2010\tЖ\t60\nBlue Two\tBlue Club\t2010\tЖ\t60"
    })).unwrap();
    let divisions = secretary::preview(input.clone()).unwrap().divisions;
    assert_eq!(divisions.len(), 2);
    for (mat, division) in [1, 2].into_iter().zip(divisions) {
        input.mat_by_division.insert(division.id, mat);
    }
    secretary::prepare(&head, input).unwrap();
    let host = serve(&head);
    let mut first = vec![b'a'; 300_000]; // More than two transport blocks.
    let second = b"other laptop\n";
    let a = connect(&host, dir.path(), 1, &first);
    let b = connect(&host, dir.path(), 2, second);
    let mut a_upload = Upload::default();
    let mut b_upload = Upload::default();
    let remote = tournament_log_dir(&head).join("remote");
    fs::create_dir_all(&remote).unwrap();
    let blocked = remote.join("mat-2");
    fs::write(&blocked, "not a directory").unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| a.sync_logs(&mut a_upload, || true).unwrap());
        assert!(b.sync_logs(&mut b_upload, || true).is_err());
    });
    assert_eq!(host.collection().ready, [1]);
    assert_eq!(host.collection().failed, [2]);
    fs::remove_file(blocked).unwrap();
    b.sync_logs(&mut b_upload, || true).unwrap();
    assert_eq!(host.collection().ready, [1, 2]);

    // An obsolete session must not be able to declare the new pairing complete.
    let stale = Client::restored(a.path.clone()).unwrap();
    stale.synchronize(&Mutex::new(()), || Ok(())).unwrap();
    a.resume().unwrap();
    assert!(stale.sync_logs(&mut a_upload, || true).is_err());
    assert_eq!(host.collection().pending, [1]);
    drop(host);

    let host = serve(&head);
    assert_eq!(host.collection().pending, [1, 2]);
    for client in [&a, &b] {
        client.rebind(&host.info.address, || Ok(())).unwrap();
        client.synchronize(&Mutex::new(()), || Ok(())).unwrap();
    }
    // Matching length is insufficient after restart. A bad local prefix cannot
    // overwrite the archived copy or prevent the other mat from finishing.
    let local = tournament_log_dir(&a.path).join(LOG);
    fs::write(&local, vec![b'b'; first.len()]).unwrap();
    assert!(a.sync_logs(&mut a_upload, || true).is_err());
    b.sync_logs(&mut b_upload, || true).unwrap();
    assert_eq!(host.collection().failed, [1]);
    assert_eq!(host.collection().ready, [2]);
    first.extend_from_slice(b"resumed\n");
    fs::write(&local, &first).unwrap();
    a.sync_logs(&mut a_upload, || true).unwrap();
    a.sync_logs(&mut a_upload, || true).unwrap();
    let events = dir.path().join("events.json");
    fs::write(&events, "[]").unwrap();
    let out = dir.path().join("export.zip");
    let status = competition_logs::export(&head, &out, &events, host.collection()).unwrap();
    assert_eq!(status.ready, [1, 2]);
    let mut archive = zip::ZipArchive::new(fs::File::open(out).unwrap()).unwrap();
    let names = archive
        .file_names()
        .map(|name| name.unwrap().into_owned())
        .collect::<Vec<_>>();
    assert!(!names
        .iter()
        .any(|name| name.ends_with("unrelated.log") || name.ends_with(".mat")));
    for (mat, expected) in [(1, first.as_slice()), (2, second.as_slice())] {
        let matches: Vec<_> = names
            .iter()
            .filter(|name| name.starts_with(&format!("mat-{mat}/")) && name.ends_with(LOG))
            .collect();
        assert_eq!(matches.len(), 1);
        let mut bytes = Vec::new();
        archive
            .by_name(matches[0])
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(Sha256::digest(&bytes), Sha256::digest(expected));
    }
}
