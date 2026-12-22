//! The stage 2b recordings played through `RachokDevice::start_with_clock` and a scripted port
//! into a mat session, to a confirmed result in the bracket. The line's clock is the recording's:
//! the port sets it to each packet's recorded time and moves it on by a read timeout while the
//! line is quiet, as a serial read would. Nothing is scaled, and a recording of minutes plays in
//! seconds. The test moves the time on in steps and pumps the session after each. Names are
//! invented.

use std::collections::{BTreeSet, VecDeque};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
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
use champ_mat::{DeviceSlot, HardwareDevice, HardwareFactory, LinkLine, MatCommand, MatSession};
use champ_rachok::{
    LineClock, LinkStatus, ManualLineClock, Port, Ports, RachokDevice, READ_TIMEOUT_MS,
};
use champ_store::Store;

const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };
const T0: i64 = 1_762_300_000_000;
/// After the last packet: the tracker reads a stopped timer as stopped (`BLINK_WINDOW_MS`).
const SETTLE_MS: u64 = 2_500;
/// The session is pumped after each step of the line's time.
const STEP_MS: u64 = 100;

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

/// The recording's time as the line sees it, and how far the test lets it go.
#[derive(Default)]
struct Line {
    clock: Arc<ManualLineClock>,
    allowed_ms: AtomicU64,
}

impl Line {
    fn now_ms(&self) -> u64 {
        self.clock.now_ms()
    }
}

/// One port that hands out a recording's packets at their recorded times on the line's clock, then
/// nothing; what the program writes to it is dropped. Opened once.
struct Recorded {
    packets: Mutex<Option<Packets>>,
    line: Arc<Line>,
}

struct RecordedPort {
    packets: Packets,
    first_ms: u32,
    line: Arc<Line>,
}

impl Port for RecordedPort {
    /// The next packet when its time has come; else the clock moves on by a read timeout, never
    /// past the next packet nor past what the test allows. Held there, the read waits a little.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let now = self.line.now_ms();
        let allowed = self.line.allowed_ms.load(Ordering::SeqCst);
        let next = self
            .packets
            .front()
            .map(|(at, _)| u64::from(at - self.first_ms));
        if next.is_some_and(|due| due <= now && due < allowed) {
            let (_, bytes) = self.packets.pop_front().unwrap();
            buf[..bytes.len()].copy_from_slice(&bytes);
            return Ok(bytes.len());
        }
        let to = (now + READ_TIMEOUT_MS)
            .min(next.unwrap_or(u64::MAX))
            .min(allowed);
        if to > now {
            self.line.clock.set_ms(to);
        } else {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(0)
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
            line: self.line.clone(),
        }))
    }
}

/// The box as the desktop shell wraps it.
struct Rachok(RachokDevice, Option<champ_bout::BoutState>);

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
        self.1
            .take()
            .map(DeviceEvent::State)
            .or_else(|| self.0.poll())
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
                federation: String::new(),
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
        code: None,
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
        stage_format: None,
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
    let packets = packets(name, window.0, window.1);
    let length = packets
        .back()
        .zip(packets.front())
        .map_or(0, |((last, _), (first, _))| u64::from(last - first));
    let line = Arc::new(Line::default());
    let ports = Recorded {
        packets: Mutex::new(Some(packets)),
        line: line.clone(),
    };
    let clock: Arc<dyn LineClock> = line.clock.clone();
    // 03-sparring-4 starts in the middle of an ongoing fight. Supply
    // the missing setup frame: its first 0:00 is a tied final round,
    // never a ready signal for a newly opened bout.
    let ready = (name == "03-sparring-4").then(|| {
        let mut state = champ_bout::BoutState::blank(champ_bout::Mode::Sparring);
        state.round = 2;
        state.timer = champ_bout::ClockTime::from_seconds(120);
        state
    });
    let device = Rachok(
        RachokDevice::start_with_clock(Box::new(ports), None, clock),
        ready,
    );
    let no_reopen: HardwareFactory = Box::new(|_: Option<&Journal>| -> Box<dyn HardwareDevice> {
        unreachable!("the box is opened once")
    });
    let dir = tempfile::tempdir().unwrap();
    let now = || champ_bout::UnixMillis(T0 + i64::try_from(line.now_ms()).unwrap());
    let mut session = MatSession::open(
        store,
        dir.path().to_path_buf(),
        DeviceSlot::Hardware(Box::new(device)),
        no_reopen,
        now(),
    )
    .unwrap()
    .with_explicit_hardware_tul();
    // The setup reaches the tracker before the first packet.
    session.handle(MatCommand::ShowOnBoard, now()).unwrap();
    let began = Instant::now();
    let mut allowed = 0;
    while allowed < length + SETTLE_MS {
        allowed += STEP_MS;
        line.allowed_ms.store(allowed, Ordering::SeqCst);
        while line.now_ms() < allowed {
            assert!(
                began.elapsed() < Duration::from_secs(60),
                "{name}: the line stalled"
            );
            std::thread::yield_now();
        }
        session.pump(now());
        if session
            .operator_view()
            .tul_capture
            .is_some_and(|capture| capture.can_capture)
        {
            session.handle(MatCommand::CaptureTul, now()).unwrap();
        }
    }
    // The reader has handled the last read before the clock got there.
    std::thread::sleep(Duration::from_millis(50));
    session.pump(now());
    let offered = session.operator_view().primary_action;
    session
        .handle(
            MatCommand::ConfirmResult {
                winner,
                by,
                target: None,
            },
            now(),
        )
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
    // Both regular tuls and both tied extra tuls were recorded.
    assert_eq!(judge_five, vec![(ten, ten); 4]);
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
