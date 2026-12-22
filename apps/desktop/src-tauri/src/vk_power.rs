//! Optional publication from the power-meter laptop. LAN synchronization keeps its own worker.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

use champ_core::{Discipline, Participant, StrikeResult};
use champ_mat::{category_label, Lang};
use champ_store::{ResultsSnapshot, Store};
use reqwest::{blocking::Client, redirect::Policy, Url};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct Config {
    #[serde(deserialize_with = "parse_url")]
    server: Url,
    token: String,
    event_id: String,
    tournament: String,
    mat: u16,
}

fn parse_url<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Url, D::Error> {
    let value = String::deserialize(deserializer)?;
    Url::parse(&value).map_err(serde::de::Error::custom)
}

#[derive(Serialize)]
struct Category<'a> {
    revision: i64,
    tournament: &'a str,
    category: String,
    completed: bool,
    athletes: Vec<Athlete<'a>>,
}

#[derive(Serialize)]
struct Athlete<'a> {
    id: String,
    name: &'a str,
    club: &'a str,
    place: Option<u16>,
    total: Option<u32>,
    attempts: Vec<Attempt>,
}

#[derive(Serialize)]
struct Attempt {
    round: u16,
    strike: u8,
    points: Option<u32>,
}

impl Config {
    fn read(dir: &Path) -> Result<Option<Self>, &'static str> {
        let bytes = match fs::read(dir.join("power-vk.json")) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("Cannot read power-vk.json"),
        };
        let config: Self = serde_json::from_slice(&bytes).map_err(|_| "Invalid power-vk.json")?;
        let local = matches!(
            config.server.host_str(),
            Some("localhost" | "127.0.0.1" | "[::1]")
        );
        if !(config.server.scheme() == "https" || config.server.scheme() == "http" && local)
            || config.server.host_str().is_none()
            || !config.server.username().is_empty()
            || config.server.password().is_some()
            || config.server.query().is_some()
            || config.server.fragment().is_some()
            || config.token.trim().is_empty()
            || config.event_id.is_empty()
            || config.event_id.len() > 80
            || !config
                .event_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
            || config.tournament.trim().is_empty()
            || !(1..=50).contains(&config.mat)
        {
            return Err("Invalid live power publication settings");
        }
        Ok(Some(config))
    }

    fn endpoint(&self, id: &str) -> Result<Url, &'static str> {
        let mut url = self.server.clone();
        url.path_segments_mut()
            .map_err(|_| "Invalid live power server")?
            .pop_if_empty()
            .extend(["api", "live-power", &self.event_id, id]);
        Ok(url)
    }
}

pub(crate) fn start(dir: &Path, path: PathBuf, mat: u16, active: Arc<AtomicU64>, epoch: u64) {
    let config = match Config::read(dir) {
        Ok(Some(config)) if config.mat == mat => config,
        Ok(_) => return,
        Err(error) => {
            tracing::warn!("{error}");
            return;
        }
    };
    thread::spawn(move || {
        let Ok(http) = Client::builder()
            .timeout(Duration::from_secs(8))
            .redirect(Policy::none())
            .build()
        else {
            tracing::warn!("Could not initialize live power publisher");
            return;
        };
        let mut sent = BTreeMap::new();
        let mut last_failure = None;
        let is_current = || active.load(Ordering::Acquire) == epoch;
        while is_current() {
            let failure = publish(&http, &config, &path, &mut sent, is_current).err();
            if !is_current() {
                return;
            }
            if failure != last_failure {
                if let Some(error) = &failure {
                    tracing::warn!("Live power results will be retried: {error}");
                } else {
                    tracing::info!("Live power publication is available again");
                }
                last_failure = failure;
            }
            thread::sleep(Duration::from_secs(5));
        }
    });
}

fn publish(
    http: &Client,
    config: &Config,
    path: &Path,
    sent: &mut BTreeMap<String, i64>,
    is_current: impl Fn() -> bool,
) -> Result<(), String> {
    let snapshot = Store::open(path)
        .and_then(|store| store.load_results_snapshot())
        .map_err(|error| error.to_string())?;
    if snapshot.settings.name != config.tournament {
        return Err("The open tournament does not match power-vk.json".into());
    }
    publish_categories(
        http,
        config,
        categories(&snapshot, config.mat),
        sent,
        is_current,
    )
}

#[derive(Deserialize)]
struct PublishReceipt {
    status: String,
    revision: i64,
}

fn publish_categories<'a>(
    http: &Client,
    config: &Config,
    categories: impl IntoIterator<Item = (String, Category<'a>)>,
    sent: &mut BTreeMap<String, i64>,
    is_current: impl Fn() -> bool,
) -> Result<(), String> {
    let mut failures = Vec::new();
    for (id, category) in categories {
        if sent.get(&id) == Some(&category.revision) {
            continue;
        }
        let request = http
            .put(config.endpoint(&id)?)
            .bearer_auth(config.token.trim())
            .json(&category);
        if !is_current() {
            break;
        }
        let response = request
            .send()
            .map_err(|error| format!("Category {id}: {error}"))?;
        let receipt = if response.status().is_success() {
            response
                .json::<PublishReceipt>()
                .map_err(|_| "invalid publication acknowledgement".to_owned())
                .and_then(|receipt| match receipt.status.as_str() {
                    "updated" | "unchanged" if receipt.revision == category.revision => Ok(()),
                    "stale" => Err(format!(
                        "server holds newer revision {} (local {})",
                        receipt.revision, category.revision
                    )),
                    _ => Err("unexpected publication acknowledgement".to_owned()),
                })
        } else {
            Err(format!("bot server returned HTTP {}", response.status()))
        };
        match receipt {
            Ok(()) => {
                sent.insert(id, category.revision);
            }
            Err(error) => failures.push(format!("Category {id}: {error}")),
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join(" | "))
    }
}

fn categories(snapshot: &ResultsSnapshot, mat: u16) -> Vec<(String, Category<'_>)> {
    let people: BTreeMap<_, _> = snapshot
        .entries
        .iter()
        .map(|entry| (entry.id, entry))
        .collect();
    snapshot
        .divisions
        .iter()
        .filter_map(|data| {
            if data.mat != Some(mat)
                || !matches!(
                    data.division.discipline,
                    Discipline::PowerMeter | Discipline::ChildPower
                )
            {
                return None;
            }
            let scored = data.scored.as_ref()?;
            let entrants: BTreeMap<_, _> = data
                .division
                .entrants
                .iter()
                .map(|e| (e.id, e.participant))
                .collect();
            let board = scored.leaderboard();
            let completed = scored.closed;
            let athletes = board
                .iter()
                .filter_map(|row| {
                    let Participant::Athlete(id) = entrants.get(&row.id)? else {
                        return None;
                    };
                    let entry = people.get(id)?;
                    let attempts = scored
                        .rows
                        .iter()
                        .filter(|score| score.entrant == row.id)
                        .flat_map(|score| {
                            score.strikes.iter().map(move |(&strike, result)| Attempt {
                                round: score.round_no,
                                strike,
                                points: match result {
                                    StrikeResult::Points(points) => Some(*points),
                                    StrikeResult::Refused => Some(0),
                                    StrikeResult::Void => None,
                                },
                            })
                        })
                        .collect();
                    Some(Athlete {
                        id: row.id.0.to_string(),
                        name: &entry.full_name,
                        club: &entry.affiliation.club,
                        place: row.rank,
                        total: (row.strikes_done > 0).then_some(row.total),
                        attempts,
                    })
                })
                .collect();
            Some((
                data.division.id.0.to_string(),
                Category {
                    revision: snapshot.revision,
                    tournament: &snapshot.settings.name,
                    category: category_label(&data.division, Lang::Ru),
                    completed,
                    athletes,
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::{BoutSetup, Emulator, UnixMillis, ROUND_PRESETS};
    use champ_core::ReroundBasis;
    use champ_mat::{DeviceSlot, MatCommand, MatSession};

    fn trial(server: Option<Url>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("power.champ");
        crate::lan::tests::prepare_power_trial(&path);
        let store = Store::open(&path).unwrap();
        let id = store.list_divisions_on_mat(2).unwrap()[0];
        let snapshot = store.load_results_snapshot().unwrap();
        assert!(categories(&snapshot, 3).is_empty());
        let starters: Vec<_> = snapshot.divisions[0]
            .scored
            .as_ref()
            .unwrap()
            .entrants
            .iter()
            .map(|e| e.id)
            .collect();
        let config = server.map(|server| Config {
            server,
            token: "local-test-token".into(),
            event_id: "champ-test".into(),
            tournament: snapshot.settings.name,
            mat: 2,
        });
        let mut mat = MatSession::open(
            store,
            dir.path().join("journals"),
            DeviceSlot::Emulator(Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap()),
            Box::new(|_| panic!("hardware must not be needed")),
            UnixMillis(1),
        )
        .unwrap();
        let http = Client::builder()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        let mut sent = BTreeMap::new();
        let strike = |mat: &mut MatSession, entrant, round_no, points| {
            mat.handle(
                MatCommand::SetStrike {
                    division: id,
                    entrant,
                    round_no,
                    strike_no: 1,
                    result: StrikeResult::Points(points),
                    expected_revision: None,
                },
                UnixMillis(2),
            )
            .unwrap();
        };
        strike(&mut mat, starters[0], 1, 10);
        let snapshot = mat.store().load_results_snapshot().unwrap();
        let first = &categories(&snapshot, 2)[0].1;
        assert!(!first.completed);
        assert_eq!(first.athletes[0].place, Some(1));
        assert_eq!(first.athletes[1].total, None);
        if let Some(config) = &config {
            publish(&http, config, &path, &mut sent, || true).unwrap();
        }
        strike(&mut mat, starters[1], 1, 10);
        let snapshot = mat.store().load_results_snapshot().unwrap();
        let tied = &categories(&snapshot, 2)[0].1;
        assert!(!tied.completed);
        assert!(tied.athletes.iter().all(|row| row.place == Some(1)));
        assert!(tied.revision > first.revision);
        if let Some(config) = &config {
            publish(&http, config, &path, &mut sent, || true).unwrap();
        }
        mat.handle(
            MatCommand::OpenReround {
                division: id,
                contested_place: 1,
                basis: ReroundBasis::DrawnStrike(1),
                target_boards: None,
            },
            UnixMillis(3),
        )
        .unwrap();
        strike(&mut mat, starters[0], 2, 9);
        strike(&mut mat, starters[1], 2, 11);
        let snapshot = mat.store().load_results_snapshot().unwrap();
        let ranked = &categories(&snapshot, 2)[0].1;
        assert!(!ranked.completed);
        assert_eq!(ranked.athletes[0].id, starters[1].0.to_string());
        if let Some(config) = &config {
            publish(&http, config, &path, &mut sent, || true).unwrap();
        }
        mat.handle(
            MatCommand::SetScoredClosed {
                division: id,
                closed: true,
            },
            UnixMillis(5),
        )
        .unwrap();
        let snapshot = mat.store().load_results_snapshot().unwrap();
        let final_result = &categories(&snapshot, 2)[0].1;
        assert!(final_result.completed);
        assert!(final_result.revision > tied.revision);
        assert!(final_result.revision > ranked.revision);
        assert_eq!(final_result.athletes.len(), 2);
        assert_eq!(final_result.athletes[0].id, starters[1].0.to_string());
        assert_eq!(final_result.athletes[0].place, Some(1));
        assert_eq!(final_result.athletes[0].attempts[1].points, Some(11));
        if let Some(config) = &config {
            publish(&http, config, &path, &mut sent, || true).unwrap();
            // A new process repeats the final snapshot without an in-memory watermark.
            publish(&http, config, &path, &mut BTreeMap::new(), || true).unwrap();
        }
    }

    #[test]
    fn rejected_and_stale_categories_do_not_block_later_categories_or_count_as_sent() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::{IpAddr, Ipv4Addr, TcpListener};

        let listener = TcpListener::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for (id, status, body) in [
                ("1", "409 Conflict", r#"{"detail":"revision conflict"}"#),
                ("2", "200 OK", r#"{"status":"stale","revision":11}"#),
                ("3", "200 OK", r#"{"status":"updated","revision":10}"#),
                ("2", "200 OK", r#"{"status":"stale","revision":11}"#),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut headers = BufReader::new(&mut stream);
                let mut line = String::new();
                headers.read_line(&mut line).unwrap();
                assert_eq!(
                    line.trim_end(),
                    format!("PUT /api/live-power/event/{id} HTTP/1.1")
                );
                let mut content_length = 0;
                loop {
                    line.clear();
                    headers.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(length) = line.to_lowercase().strip_prefix("content-length:") {
                        content_length = length.trim().parse().unwrap();
                    }
                }
                headers.read_exact(&mut vec![0; content_length]).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let http = Client::builder()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        let config = Config {
            server: Url::parse(&format!("http://{address}")).unwrap(),
            token: "test-token".into(),
            event_id: "event".into(),
            tournament: "Cup".into(),
            mat: 2,
        };
        let category = |id: &str| {
            (
                id.to_owned(),
                Category {
                    revision: 10,
                    tournament: "Cup",
                    category: format!("Power {id}"),
                    completed: false,
                    athletes: Vec::new(),
                },
            )
        };
        let mut sent = BTreeMap::new();
        let error = publish_categories(
            &http,
            &config,
            ["1", "2", "3"].map(category),
            &mut sent,
            || true,
        )
        .unwrap_err();
        assert!(error.contains("Category 1: bot server returned HTTP 409"));
        assert!(error.contains("Category 2: server holds newer revision 11 (local 10)"));
        assert_eq!(sent, BTreeMap::from([("3".into(), 10)]));
        let error =
            publish_categories(&http, &config, ["2", "3"].map(category), &mut sent, || true)
                .unwrap_err();
        assert_eq!(
            error,
            "Category 2: server holds newer revision 11 (local 10)"
        );
        assert_eq!(sent, BTreeMap::from([("3".into(), 10)]));
        server.join().unwrap();
    }

    #[test]
    fn replaced_publisher_stops_after_acknowledging_the_in_flight_category() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server_listener = listener.try_clone().unwrap();
        let active = Arc::new(AtomicU64::new(1));
        let active_at_server = active.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = server_listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = BufReader::new(&mut stream);
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), "PUT /api/live-power/event/1 HTTP/1.1");
            let mut content_length = 0;
            loop {
                line.clear();
                assert_ne!(request.read_line(&mut line).unwrap(), 0);
                if line.trim().is_empty() {
                    break;
                }
                if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = length.trim().parse().unwrap();
                }
            }
            request.read_exact(&mut vec![0; content_length]).unwrap();

            // Switching tournaments retires the publisher while the PUT is in flight.
            active_at_server.store(2, Ordering::Release);
            let body = r#"{"status":"updated","revision":10}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });

        let http = Client::builder()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        let config = Config {
            server: Url::parse(&format!("http://{address}")).unwrap(),
            token: "test-token".into(),
            event_id: "event".into(),
            tournament: "Cup".into(),
            mat: 2,
        };
        let mut sent = BTreeMap::new();
        let categories = ["1", "2"].map(|id| {
            (
                id.to_owned(),
                Category {
                    revision: 10,
                    tournament: "Cup",
                    category: format!("Power {id}"),
                    completed: false,
                    athletes: Vec::new(),
                },
            )
        });
        publish_categories(&http, &config, categories, &mut sent, || {
            active.load(Ordering::Acquire) == 1
        })
        .unwrap();
        server.join().unwrap();
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(sent, BTreeMap::from([("1".into(), 10)]));
    }

    #[test]
    fn live_places_follow_the_extra_attempt() {
        trial(None);
    }

    #[test]
    #[ignore = "requires the local VK server integration fixture"]
    fn sends_power_trial_to_local_vk_server() {
        let port: u16 = std::env::var("CHAMPTKD_VK_TEST_PORT")
            .unwrap()
            .parse()
            .unwrap();
        trial(Some(
            Url::parse(&format!("http://127.0.0.1:{port}")).unwrap(),
        ));
    }
}
