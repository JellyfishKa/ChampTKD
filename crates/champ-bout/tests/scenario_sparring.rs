//! A whole 1:30 x 2 bout, driven through the emulator only.

use champ_bout::{
    BoutSetup, BoutState, DeviceEvent, Emulator, Input, JudgeButton, JudgeId, JudgingDevice,
    Outcome, PenaltyKind, Phase, Side, SoundCue, Ticks, TkButton, Votes, WinBy, ROUND_PRESETS,
};

struct Run {
    em: Emulator,
    now: u64,
    /// Inputs that were accepted and changed the board, and ticks that changed it.
    changes: usize,
}

impl Run {
    fn key(&mut self, button: TkButton) {
        self.press(Input::Timekeeper(button));
    }

    fn points(&mut self, judge: u8, side: Side, value: u8) {
        self.press(Input::Judge {
            judge: JudgeId::new(judge).unwrap(),
            button: JudgeButton::Point { side, value },
        });
    }

    fn press(&mut self, input: Input) {
        let before = self.em.engine().state().clone();
        self.em.press(input, Ticks(self.now));
        if *self.em.engine().state() != before {
            self.changes += 1;
        }
    }

    /// Advances tick by tick, counting the ticks that change the board.
    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            let before = self.em.engine().state().clone();
            self.now += 1;
            self.em.advance(Ticks(self.now));
            if *self.em.engine().state() != before {
                self.changes += 1;
            }
        }
    }

    fn seconds(&mut self, seconds: u64) {
        self.run(seconds * 100);
    }
}

#[test]
fn full_sparring_bout_through_the_emulator() {
    let mut run = Run {
        em: Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap(),
        now: 0,
        changes: 0,
    };
    run.em.power_on(Ticks(0));
    // F1 once: 2:00 x 2 -> 1:30 x 2.
    run.key(TkButton::F1);
    assert_eq!(run.em.engine().setup().round_seconds, 90);

    // Round 1.
    run.key(TkButton::Start);
    run.seconds(5);
    for judge in 1..=4 {
        run.points(judge, Side::Red, 1);
        run.points(judge, Side::Blue, 1);
    }
    run.seconds(10);
    run.press(Input::Penalty {
        side: Side::Blue,
        kind: PenaltyKind::Remark,
        cancel: false,
    });
    run.press(Input::Penalty {
        side: Side::Blue,
        kind: PenaltyKind::Warning,
        cancel: false,
    });
    run.seconds(10);
    run.key(TkButton::Pause);
    run.seconds(5);
    run.key(TkButton::Start);
    run.seconds(70); // 90 s on the clock, 25 s elapsed or paused, the rest runs out
    assert_eq!(run.em.phase(), Phase::Break);

    // Break, then round 2.
    run.key(TkButton::Start);
    assert_eq!(run.em.phase(), Phase::Running);
    run.seconds(50); // 0:40 left
    for judge in [1, 2, 4] {
        run.points(judge, Side::Red, 2);
    }
    run.points(3, Side::Red, 1);
    run.points(3, Side::Blue, 3);
    run.points(3, Side::Blue, 3);
    run.key(TkButton::Equipment);
    run.seconds(61); // left to expire
    run.key(TkButton::Start);
    run.seconds(41);
    assert_eq!(run.em.phase(), Phase::Finished);

    let outcome = run.em.engine().outcome();
    assert_eq!(
        outcome,
        Some(Outcome {
            winner: Side::Red,
            by: WinBy::Votes
        })
    );
    let final_state: BoutState = run.em.engine().state().clone();
    assert_eq!(
        final_state.votes,
        Votes {
            red: 3,
            draw: 0,
            blue: 1
        }
    );
    run.key(TkButton::Stop);
    assert_eq!(run.em.phase(), Phase::Finished);

    let mut sounds = Vec::new();
    let mut states = 0;
    while let Some(event) = run.em.poll() {
        match event {
            DeviceEvent::Sound(cue) => sounds.push(cue),
            DeviceEvent::State(_) => states += 1,
            DeviceEvent::Link(_) | DeviceEvent::Raw(_) => {}
        }
    }
    // 03-sparring-2, -4, -5: `Silence` at each round start and round end, `Stop` only where it is
    // pressed. The decided last round ends on `TIMED_WIN_END_CUE`.
    let expected = vec![
        SoundCue::Silence,
        SoundCue::Silence,
        SoundCue::Silence,
        SoundCue::EquipmentEnd,
        SoundCue::Silence,
        SoundCue::Stop,
    ];
    assert_eq!(sounds, expected);

    // The power-on frame is the only State that no tick or input caused.
    assert_eq!(states, run.changes + 1);
}
