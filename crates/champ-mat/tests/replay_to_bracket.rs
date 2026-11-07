//! The stage 2b recordings played at their own pace through `RachokDevice::start_with` and a
//! scripted port into a mat session, to a confirmed result in the bracket. The three play at once;
//! the longest takes about two and a half minutes. Names are invented.

use std::collections::{BTreeSet, VecDeque};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use champ_bout::{
    Capabilities, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo, Journal, JudgingDevice,
    Side, WinBy,
};
use champ_core::{
    draw, Affiliation, AthleteEntry, AttemptOutcome, AttemptScores, BoutKey, Bracket, Delegation,
    DelegationId, Discipline, Division, DivisionEntry, DivisionEntryId, DivisionFormat, DivisionId,
    DrawEntrant, DrawMode, EntryId, Mode, Participant, Reporting, Sex, SparringVariant, Team,
    TeamBoutResult, TeamId, TeamMember, TulFormat, TulScore, TulsPerMeeting, VoteTally, WinMethod,
};
use champ_mat::views::PrimaryAction;
use champ_mat::{
    Clock, DeviceSlot, HardwareDevice, HardwareFactory, LinkLine, MatCommand, MatSession,
    SystemClock, PUMP_MS,
};
use champ_rachok::{LinkStatus, Port, Ports, RachokDevice, READ_TIMEOUT_MS};
use champ_store::Store;

const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };
/// After the last packet: the tracker reads a stopped timer as stopped (`BLINK_WINDOW_MS`).
const SETTLE_MS: u64 = 2_500;

// ---- the recordings ----

/// Packets with their recorded time in milliseconds.
type Packets = VecDeque<(u32, Vec<u8>)>;

/// The device-to-PC packets of `name` from `from_ms` to `to_ms`, by their recorded time.
fn packets(name: &str, from_ms: u32, to_ms: u32) -> Packets {
    let path = format!(
        "{}/../champ-rachok/tests/fixtures/{name}.bin",
        env!("CARGO_MANIFEST_DIR")
    );
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    assert_eq!(&data[..8], b"RACHOKF1", "{name}: not a fixture");
    let mut out = VecDeque::new();
    let mut at = 8;
    while at < data.len() {
        let to_device = data[at] == 1;
        let at_ms = u32::from_le_bytes(data[at + 1..at + 5].try_into().unwrap());
        let len = usize::from(u16::from_le_bytes(data[at + 5..at + 7].try_into().unwrap()));
        if !to_device && (from_ms..to_ms).contains(&at_ms) {
            out.push_back((at_ms, data[at + 7..at + 7 + len].to_vec()));
        }
        at += 7 + len;
    }
    out
}

/// One port that hands out a recording's packets at their recorded spacing, then nothing; what
/// the program writes to it is dropped. Opened once.
struct Recorded {
    packets: Mutex<Option<Packets>>,
    done: Arc<AtomicBool>,
}

struct RecordedPort {
    packets: Packets,
    first_ms: u32,
    began: Instant,
    done: Arc<AtomicBool>,
}

impl Port for RecordedPort {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some((at_ms, _)) = self.packets.front() else {
            self.done.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(READ_TIMEOUT_MS));
            return Ok(0);
        };
        let due = Duration::from_millis(u64::from(at_ms - self.first_ms));
        let elapsed = self.began.elapsed();
        if elapsed < due {
            // A serial read waits at most its timeout.
            std::thread::sleep((due - elapsed).min(Duration::from_millis(READ_TIMEOUT_MS)));
            return Ok(0);
        }
        let (_, bytes) = self.packets.pop_front().unwrap();
        buf[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }

    fn write_all(&mut self, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

impl Ports for Recorded {
    fn candidates(&self) -> Vec<String> {
        vec!["COM3".into()]
    }

    fn open(&self, _: &str) -> io::Result<Box<dyn Port>> {
        let packets = self
            .packets
            .lock()
            .unwrap()
            .take()
            .ok_or(io::ErrorKind::NotFound)?;
        Ok(Box::new(RecordedPort {
            first_ms: packets.front().map_or(0, |(at, _)| *at),
            packets,
            began: Instant::now(),
            done: self.done.clone(),
        }))
    }
}

/// The box as the desktop shell wraps it.
struct Rachok(RachokDevice);

impl JudgingDevice for Rachok {
    fn info(&self) -> DeviceInfo {
        self.0.info()
    }
    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }
    fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError> {
        self.0.command(cmd)
    }
    fn poll(&mut self) -> Option<DeviceEvent> {
        self.0.poll()
    }
}

impl HardwareDevice for Rachok {
    fn link_line(&self) -> LinkLine {
        match self.0.link_status() {
            LinkStatus::Searching => LinkLine::Searching,
            LinkStatus::PortOpenSilent { port } => LinkLine::PortOpenSilent { port },
            LinkStatus::Connected { port } => LinkLine::Connected { port },
        }
    }
}

// ---- the tournament ----

fn person(id: i64, name: &str) -> AthleteEntry {
    AthleteEntry {
        id: EntryId(id),
        delegation_id: DelegationId(1),
        full_name: name.into(),
        sex: Sex::Male,
        birth_date: None,
        sport_rank: None,
        tech_qual: None,
        tul_qual: None,
        weight: None,
        weight_text: String::new(),
        affiliation: Affiliation::default(),
        is_judge: false,
        document: None,
        source_file: None,
        disciplines: Default::default(),
    }
}

fn team(id: i64, name: &str, members: &[i64]) -> Team {
    Team {
        id: TeamId(id),
        delegation_id: DelegationId(1),
        mode: Mode::Team,
        name: name.into(),
        sex: Some(Sex::Male),
        age: None,
        qual: None,
        disciplines: BTreeSet::from([Discipline::Sparring(SparringVariant::Standard)]),
        members: members
            .iter()
            .map(|&m| TeamMember {
                entry_id: EntryId(m),
                is_captain: false,
                is_reserve: false,
            })
            .collect(),
        affiliation: Affiliation::default(),
    }
}

/// A store with one division of two entrants: two people, or two teams of five.
fn store_of(discipline: Discipline, mode: Mode, tuls: TulsPerMeeting) -> Store {
    let mut store = Store::open_in_memory().unwrap();
    store
        .save_delegations(&[Delegation {
            id: DelegationId(1),
            name: "Сборная Вымышленного края".into(),
            affiliation: Affiliation {
                club: "Северный ветер".into(),
                ..Affiliation::default()
            },
        }])
        .unwrap();
    let names = [
        "Выдумкин Арсений",
        "Примеров Глеб",
        "Сочинёнов Тимур",
        "Небывалов Илья",
        "Придумов Матвей",
        "Образцов Савва",
        "Задумкин Мирон",
        "Вымыслов Лев",
        "Сказкин Глеб",
        "Затейкин Илья",
    ];
    let people: Vec<AthleteEntry> = (1..)
        .zip(names)
        .map(|(id, name)| person(id, name))
        .collect();
    store.save_entries(&people).unwrap();
    store
        .save_teams(&[
            team(1, "Северные ветры", &[1, 2, 3, 4, 5]),
            team(2, "Южные огни", &[6, 7, 8, 9, 10]),
        ])
        .unwrap();
    let ids = [DivisionEntryId(1), DivisionEntryId(2)];
    let d = Division {
        id: DivisionId(1),
        name: Some("Запись".into()),
        source_category: None,
        mode,
        discipline,
        sex: Some(Sex::Male),
        age: None,
        qual: None,
        weight: None,
        round_rules: None,
        format: DivisionFormat::Bracket,
        reporting: Reporting::NonReporting,
        tuls_per_meeting: tuls,
        tul_format: TulFormat::Standard,
        scored_format: None,
        third_place_match: false,
        entrants: ids
            .iter()
            .zip(1..)
            .map(|(&id, at)| DivisionEntry {
                id,
                participant: match mode {
                    Mode::Team => Participant::Team(TeamId(at)),
                    Mode::Individual | Mode::Pair => Participant::Athlete(EntryId(at)),
                },
                draw_number: None,
            })
            .collect(),
        seq: 1,
    };
    let entrants: Vec<DrawEntrant> = ids
        .iter()
        .map(|&id| DrawEntrant {
            id,
            key: None,
            seed: None,
        })
        .collect();
    let bracket = draw(&entrants, DrawMode::Spread, 1).unwrap().0;
    store.save_division(&d, Some(&bracket), None).unwrap();
    store
}

/// `name` from `from_ms` to `to_ms` through the box into a session with the bout on the board,
/// then `winner` by `by` confirmed. Returns the bracket and the winner the screen offered.
fn replayed(
    store: Store,
    name: &str,
    window: (u32, u32),
    winner: Side,
    by: WinBy,
) -> (Bracket, PrimaryAction) {
    let done = Arc::new(AtomicBool::new(false));
    let ports = Recorded {
        packets: Mutex::new(Some(packets(name, window.0, window.1))),
        done: done.clone(),
    };
    let device = Rachok(RachokDevice::start_with(Box::new(ports), None));
    let no_reopen: HardwareFactory = Box::new(|_: Option<&Journal>| -> Box<dyn HardwareDevice> {
        unreachable!("the box is opened once")
    });
    let dir = tempfile::tempdir().unwrap();
    let clock = SystemClock;
    let mut session = MatSession::open(
        store,
        dir.path().to_path_buf(),
        DeviceSlot::Hardware(Box::new(device)),
        no_reopen,
        clock.now(),
    )
    .unwrap();
    session
        .handle(MatCommand::ShowOnBoard, clock.now())
        .unwrap();
    let mut settled: Option<Instant> = None;
    while settled.is_none_or(|at| at.elapsed() < Duration::from_millis(SETTLE_MS)) {
        session.pump(clock.now());
        if settled.is_none() && done.load(Ordering::SeqCst) {
            settled = Some(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(PUMP_MS));
    }
    session.pump(clock.now());
    let offered = session.operator_view().primary_action;
    session
        .handle(MatCommand::ConfirmResult { winner, by }, clock.now())
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let bracket = session
        .store()
        .load_division(DivisionId(1))
        .unwrap()
        .1
        .unwrap();
    (bracket, offered)
}

fn tally(red: u8, tie: u8, blue: u8) -> VoteTally {
    VoteTally { red, blue, tie }
}

fn first_technical_won_by_blue() {
    let store = store_of(
        Discipline::Sparring(SparringVariant::Standard),
        Mode::Individual,
        TulsPerMeeting::One,
    );
    // From before the regular rounds' last seconds to the decisive press and the D4 after it.
    let (b, offered) = replayed(
        store,
        "03-sparring-4",
        (105_000, 251_000),
        Side::Blue,
        WinBy::FirstTechnical,
    );
    assert!(
        matches!(
            offered,
            PrimaryAction::ConfirmWinner {
                winner: Side::Blue,
                by: WinBy::FirstTechnical,
                ..
            }
        ),
        "03-sparring-4 offered {offered:?}"
    );
    let bout = b.bout(FINAL).unwrap();
    let outcomes: Vec<_> = bout.attempts.iter().map(|a| a.outcome.clone()).collect();
    assert_eq!(
        outcomes,
        vec![
            AttemptOutcome::Tie,
            AttemptOutcome::Tie,
            AttemptOutcome::Winner {
                side: champ_core::Side::Blue,
                method: WinMethod::FirstTechnique
            }
        ]
    );
    let AttemptScores::Sparring(last) = &bout.attempts[2].scores else {
        panic!("sparring scores");
    };
    assert_eq!(last.tally, tally(0, 2, 2));
}

/// Judge 5's first tul is cleared from the box's result frame: its sum comes from the journal.
fn tul_sums_with_judge_five_from_the_journal() {
    let store = store_of(Discipline::Tul, Mode::Individual, TulsPerMeeting::Two);
    // Both attempts tied 0-5-0: the referee gives the meeting to Red.
    let (b, _) = replayed(
        store,
        "04-tul-2",
        (136_500, 167_000),
        Side::Red,
        WinBy::Operator,
    );
    let bout = b.bout(FINAL).unwrap();
    assert_eq!(bout.winner, Some(champ_core::Side::Red));
    let judge_five: Vec<(TulScore, TulScore)> = bout
        .attempts
        .iter()
        .filter_map(|a| match &a.scores {
            AttemptScores::Tul(pass) => Some(pass),
            _ => None,
        })
        .map(|pass| {
            let five = pass.scores.iter().find(|s| s.seat == 4).unwrap();
            (five.red, five.blue)
        })
        .collect();
    let ten = TulScore::Single(champ_core::Tenths::new(100));
    // The two tuls of the first attempt, the tie-break's first tul.
    assert_eq!(judge_five, vec![(ten, ten); 3]);
}

fn team_fights_by_their_votes() {
    let store = store_of(
        Discipline::Sparring(SparringVariant::Standard),
        Mode::Team,
        TulsPerMeeting::One,
    );
    // Two fights to the second fight's end and its tally; the referee ends the match there.
    let (b, _) = replayed(
        store,
        "06-team",
        (90_000, 224_000),
        Side::Red,
        WinBy::Operator,
    );
    let team = b.bout(FINAL).unwrap().team.clone().unwrap();
    let votes: Vec<VoteTally> = team
        .bouts
        .iter()
        .map(|bout| match &bout.result {
            TeamBoutResult::Voted { tally, .. } => *tally,
            other => panic!("a voted fight, got {other:?}"),
        })
        .collect();
    assert_eq!(votes, vec![tally(2, 2, 0), tally(0, 2, 2)]);
}

#[test]
fn recorded_bouts_reach_the_bracket() {
    let runs: Vec<std::thread::JoinHandle<()>> = [
        first_technical_won_by_blue as fn(),
        tul_sums_with_judge_five_from_the_journal,
        team_fights_by_their_votes,
    ]
    .into_iter()
    .map(std::thread::spawn)
    .collect();
    let failed = runs
        .into_iter()
        .map(std::thread::JoinHandle::join)
        .filter(Result::is_err)
        .count();
    assert_eq!(failed, 0, "see the panics above");
}
