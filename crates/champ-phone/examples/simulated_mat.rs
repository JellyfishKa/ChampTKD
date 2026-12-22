//! Local browser QA only. Build desktop UI first. stdin/stdout use newline-delimited JSON.
//! No USB driver or existing tournament is opened.
//! Start with {"cmd":"start","kind":"tul"} or {"cmd":"start","kind":"sparring"}.
//! Tul: save, next, save, confirm. Sparring: finish, next, finish, confirm.
//! Team sparring ("team"): first fight only, phone taps and view, no match result.
//! Send phone taps over HTTP or hardware scores via {"cmd":"frame","red":[...],"blue":[...]}.
//! Each side has five cells. Only a winner proposed by the session can be confirmed.
use champ_bout::{
    BoutState, Capabilities, ClockTime, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo,
    DeviceKind, JudgingDevice, LinkEvent, Mode,
};
use champ_mat::{
    create_training_tournament, Clock, DeviceSlot, HardwareDevice, Lang, LinkLine, MatCommand,
    MatSession, PrimaryAction, SystemClock,
};
use champ_phone::{mime_for_path, PhoneServer, PhoneSnapshot};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::{self, BufRead, Write},
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("scratch cleanup: {e}")
        }
    }
}

#[derive(Default)]
struct Wire {
    events: VecDeque<DeviceEvent>,
    disconnected: bool,
    rounds: u8,
    round_seconds: u16,
}
#[derive(Clone, Default)]
struct Sim(Arc<Mutex<Wire>>);
impl JudgingDevice for Sim {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            kind: DeviceKind::Hardware,
            description: "Simulated Rachok".into(),
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            accepts_setup: true,
            accepts_restore: false,
        }
    }
    fn command(&mut self, command: DeviceCommand) -> Result<(), DeviceError> {
        let mut wire = self.0.lock().unwrap();
        if wire.disconnected {
            return Err(DeviceError::NotConnected);
        }
        let DeviceCommand::SetupBout(setup) = command else {
            return Err(DeviceError::Unsupported);
        };
        wire.rounds = setup.rounds;
        wire.round_seconds = setup.round_seconds;
        Ok(())
    }
    fn poll(&mut self) -> Option<DeviceEvent> {
        self.0.lock().unwrap().events.pop_front()
    }
}
impl HardwareDevice for Sim {
    fn link_line(&self) -> LinkLine {
        if self.0.lock().unwrap().disconnected {
            LinkLine::Searching
        } else {
            LinkLine::Connected { port: "SIM".into() }
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
enum Request {
    Start { kind: String },
    Frame { red: [u8; 5], blue: [u8; 5] },
    Drop,
    Reconnect,
    PowerCycle,
    ResumePanel { attempt: u64 },
    View,
    Pause,
    Resume,
    Next,
    Save,
    Finish,
    Confirm,
    Quit,
}

fn publish(mat: &MatSession, server: &PhoneServer) {
    let v = mat.operator_view();
    let mut snapshot = PhoneSnapshot {
        mat: Some(2),
        tournament: "ChampTKD QA".into(),
        device_kind: Some(v.device.kind),
        hybrid_judges: v.hybrid_judges,
        board: Some(mat.board_view()),
        ..Default::default()
    };
    snapshot.observe_bout(&v);
    server.publish_snapshot(snapshot);
}
fn dispatch(mat: &mut MatSession, cmd: MatCommand) -> Result<(), String> {
    mat.handle(cmd, SystemClock.now())
        .map_err(|e| format!("{e:?}"))
}
struct Run {
    sim: Sim,
    raw: Option<BoutState>,
    finished: bool,
    decision: Value,
}
fn scores(f: &BoutState) -> champ_bout::Votes {
    if f.mode == Mode::Tul {
        champ_bout::tul_votes(&f.red.points.map(u16::from), &f.blue.points.map(u16::from))
    } else {
        champ_bout::votes(f)
    }
}
impl Run {
    fn send_frame(&self, mat: &mut MatSession) {
        let mut f = self.raw.clone().unwrap();
        f.votes = scores(&f);
        self.sim
            .0
            .lock()
            .unwrap()
            .events
            .push_back(DeviceEvent::State(f));
        mat.pump(SystemClock.now());
    }
    fn execute(
        &mut self,
        r: Request,
        mat: &mut MatSession,
        server: &PhoneServer,
    ) -> Result<Value, String> {
        let disconnected = self.sim.0.lock().unwrap().disconnected;
        if self
            .raw
            .as_ref()
            .is_some_and(|f| f.mode == Mode::TeamSparring)
            && !matches!(r, Request::View | Request::Quit)
        {
            return Err("team simulation supports only the first fight".into());
        }
        if disconnected
            && matches!(
                r,
                Request::Start { .. }
                    | Request::Frame { .. }
                    | Request::Finish
                    | Request::Pause
                    | Request::PowerCycle
                    | Request::ResumePanel { .. }
                    | Request::Resume
                    | Request::Next
                    | Request::Save
            )
        {
            return Err("disconnected".into());
        }
        match r {
            Request::Start { kind } => {
                if self.raw.is_some() {
                    return Err("active bout".into());
                }
                let (index, mode) = match kind.as_str() {
                    "tul" => (2, Mode::Tul),
                    "sparring" => (0, Mode::Sparring),
                    "team" => (5, Mode::TeamSparring),
                    _ => return Err("invalid kind".into()),
                };
                let division = mat.store().list_divisions().unwrap()[index];
                let bracket = mat.store().load_division(division).unwrap().1.unwrap();
                let key = *bracket.pending_bouts().first().ok_or("division complete")?;
                dispatch(
                    mat,
                    MatCommand::SelectBout {
                        division,
                        key,
                        confirmed: false,
                    },
                )?;
                dispatch(mat, MatCommand::ShowOnBoard)?;
                let mut f = BoutState::blank(mode);
                let mut wire = self.sim.0.lock().unwrap();
                if matches!(mode, Mode::Sparring | Mode::TeamSparring) {
                    f.round = wire.rounds;
                    f.timer = ClockTime::from_seconds(wire.round_seconds);
                }
                wire.events.push_back(DeviceEvent::State(f.clone()));
                if mode == Mode::Tul {
                    f.red.points = [100; 5];
                    f.blue.points = [100; 5];
                    f.timer.seconds = 1;
                } else {
                    f.round = 1;
                    f.timer = ClockTime::from_seconds(wire.round_seconds - 1);
                }
                drop(wire);
                f.flags.main_timer_running = true;
                self.raw = Some(f);
                self.finished = false;
                self.decision = Value::Null;
                self.send_frame(mat);
            }
            Request::Frame { red, blue } => {
                let f = self.raw.as_mut().ok_or("no bout")?;
                if self.finished {
                    return Err("finished".into());
                }
                if f.mode == Mode::Tul && red.iter().chain(&blue).any(|&v| v > 100) {
                    return Err("invalid tul score".into());
                }
                f.red.points = red;
                f.blue.points = blue;
                self.send_frame(mat);
            }
            Request::Pause | Request::Resume => {
                let f = self.raw.as_mut().ok_or("no bout")?;
                if f.mode != Mode::Sparring || self.finished {
                    return Err("no live sparring".into());
                }
                f.flags.main_timer_running = matches!(r, Request::Resume);
                self.send_frame(mat);
            }
            Request::Save => {
                if self.finished {
                    return Err("already captured".into());
                }
                dispatch(mat, MatCommand::CaptureTul)?;
                self.finished = true;
            }
            Request::Next => {
                let f = self.raw.as_mut().ok_or("no bout")?;
                if !self.finished {
                    return Err("save or finish first".into());
                }
                if f.mode == Mode::Tul {
                    if f.timer.seconds != 1 {
                        return Err("no next tul".into());
                    }
                    f.red.points = [100; 5];
                    f.blue.points = [100; 5];
                    f.timer.seconds = 2;
                } else {
                    if !f.flags.in_break {
                        return Err("no next round".into());
                    }
                    let mut wire = self.sim.0.lock().unwrap();
                    f.round += 1;
                    f.timer = ClockTime::from_seconds(wire.round_seconds);
                    f.flags.in_break = false;
                    f.flags.main_timer_running = false;
                    let mut ready = f.clone();
                    ready.votes = scores(&ready);
                    wire.events.push_back(DeviceEvent::State(ready));
                    f.timer = ClockTime::from_seconds(wire.round_seconds - 1);
                    f.flags.main_timer_running = true;
                }
                self.finished = false;
                self.send_frame(mat);
            }
            Request::Finish => {
                let f = self.raw.as_mut().ok_or("no bout")?;
                if f.mode == Mode::Tul {
                    return Err("use save".into());
                }
                if self.finished {
                    return Err("already finished".into());
                }
                f.flags.in_break = f.round < self.sim.0.lock().unwrap().rounds;
                f.flags.main_timer_running = f.flags.in_break;
                if !f.flags.in_break {
                    f.round = 1;
                }
                f.timer = ClockTime::ZERO;
                self.send_frame(mat);
                self.finished = true;
            }
            Request::Confirm => {
                if !self.finished {
                    return Err("save or finish first".into());
                }
                let v = mat.operator_view();
                let panel = v.bout.ok_or("no bout")?;
                let PrimaryAction::ConfirmWinner { winner, by, .. } = v.primary_action else {
                    return Err("no winner".into());
                };
                dispatch(
                    mat,
                    MatCommand::ConfirmResult {
                        winner,
                        by,
                        target: None,
                    },
                )?;
                let bracket = mat
                    .store()
                    .load_division(panel.division)
                    .unwrap()
                    .1
                    .unwrap();
                self.decision = json!(bracket.bouts[&panel.key].winner);
                self.raw = None;
                self.finished = false;
            }
            Request::PowerCycle => {
                let f = self.raw.as_mut().ok_or("no bout")?;
                if self.finished || f.mode != Mode::Sparring {
                    return Err("no live sparring".into());
                }
                f.flags.main_timer_running = false;
                f.red.points = [0; 5];
                f.blue.points = [0; 5];
                self.sim
                    .0
                    .lock()
                    .unwrap()
                    .events
                    .push_back(DeviceEvent::Link(LinkEvent::Restarted));
                self.send_frame(mat);
            }
            Request::ResumePanel { attempt } => {
                dispatch(mat, MatCommand::ResumePanel { attempt })?;
            }
            Request::Drop | Request::Reconnect => {
                let mut wire = self.sim.0.lock().unwrap();
                wire.disconnected = matches!(r, Request::Drop);
                let link = if wire.disconnected {
                    LinkEvent::Lost
                } else {
                    LinkEvent::Connected(self.sim.info())
                };
                wire.events.push_back(DeviceEvent::Link(link));
                drop(wire);
                mat.pump(SystemClock.now());
                if matches!(r, Request::Reconnect) && self.raw.is_some() {
                    self.send_frame(mat)
                }
            }
            Request::View | Request::Quit => {}
        }
        publish(mat, server);
        let v = mat.operator_view();
        let status = server.status();
        let divisions = mat.store().list_divisions().unwrap();
        let played: usize = [0, 2]
            .into_iter()
            .map(|idx| {
                mat.store()
                    .load_division(divisions[idx])
                    .unwrap()
                    .1
                    .unwrap()
                    .bouts
                    .values()
                    .filter(|b| b.winner.is_some())
                    .count()
            })
            .sum();
        Ok(json!({
            "attempt": v.phone_attempt,
            "judgeLocked": v.judge_locked,
            "panelResume": v.panel_resume,
            "panelCarryActive": v.panel_carry_active,
            "board": mat.board_view(),
            "red": mat.frame().map(|f| f.red.points),
            "blue": mat.frame().map(|f| f.blue.points),
            "hybridJudges": v.hybrid_judges,
            "linked": !self.sim.0.lock().unwrap().disconnected,
            "played": played,
            "capture": v.tul_capture,
            "action": v.primary_action,
            "outbox": mat.store().load_outbox().unwrap().len(),
            "decision": self.decision,
            "seats": status.seats,
            "phase": v.bout.map(|b| b.phase)
        }))
    }
}

fn reply(value: Value) {
    println!("{value}");
    io::stdout().flush().unwrap()
}
fn main() {
    let dist = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/desktop/ui/dist")
        .canonicalize()
        .expect("build UI first");
    assert!(dist.join("judge.html").is_file(), "build UI first");
    let path =
        std::env::temp_dir().join(format!("champ-phone-sim-{:x}", getrandom::u64().unwrap()));
    std::fs::create_dir(&path).unwrap();
    let dir = Scratch(path);
    let store = create_training_tournament(&dir.0.join("fixture.champ"), Lang::Ru, 7).unwrap();
    let sim = Sim::default();
    let mat = Arc::new(Mutex::new(
        MatSession::open(
            store,
            dir.0.join("journal"),
            DeviceSlot::Hardware(Box::new(sim.clone())),
            Box::new(|_| panic!("unexpected switch")),
            SystemClock.now(),
        )
        .unwrap()
        .with_explicit_hardware_tul(),
    ));
    let sink = mat.clone();
    let server = Arc::new_cyclic(|weak: &Weak<PhoneServer>| {
        let weak = weak.clone();
        PhoneServer::start(
            (Ipv4Addr::LOCALHOST, 0).into(),
            Ipv4Addr::LOCALHOST.into(),
            vec!["127.0.0.1".into()],
            Arc::new(move |name| {
                if name != "judge.html" && !name.starts_with("assets/") {
                    return None;
                }
                let path = dist.join(name).canonicalize().ok()?;
                if !path.starts_with(&dist) {
                    return None;
                }
                Some((std::fs::read(path).ok()?, mime_for_path(name)))
            }),
            Arc::new(move |cmd| {
                let mut m = sink.lock().unwrap();
                dispatch(&mut m, cmd)?;
                if let Some(server) = weak.upgrade() {
                    publish(&m, &server)
                }
                Ok(())
            }),
        )
        .unwrap()
    });
    server.set_auto_hybrid(true);
    publish(&mat.lock().unwrap(), &server);
    reply(json!({"port":server.port(),"pin":server.pin(),"viewerPin":server.status().viewer_pin}));
    let mut run = Run {
        sim,
        raw: None,
        finished: false,
        decision: Value::Null,
    };
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let r = serde_json::from_str::<Request>(&line).map_err(|e| e.to_string());
        let stop = matches!(r, Ok(Request::Quit));
        let result = r.and_then(|r| run.execute(r, &mut mat.lock().unwrap(), &server));
        reply(result.unwrap_or_else(|e| json!({"error":e})));
        if stop {
            break;
        }
    }
}
