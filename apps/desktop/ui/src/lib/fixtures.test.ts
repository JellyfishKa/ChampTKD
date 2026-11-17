import { readdirSync } from "node:fs";
import { join } from "node:path";
import {
  BOARD_SCREENS,
  FREE_TEXT_FIELDS,
  KNOWN_KEYS,
  KNOWN_LITERALS,
  type BoardView,
  type OperatorView,
} from "./view";
import f_board_leaders from "../fixtures/board-leaders.json";
import f_board_sparring_break from "../fixtures/board-sparring-break.json";
import f_board_sparring_confirmed from "../fixtures/board-sparring-confirmed.json";
import f_board_sparring_extra from "../fixtures/board-sparring-extra.json";
import f_board_sparring_paused from "../fixtures/board-sparring-paused.json";
import f_board_sparring_tied_wait from "../fixtures/board-sparring-tied-wait.json";
import f_board_sparring_winner from "../fixtures/board-sparring-winner.json";
import f_board_sparring from "../fixtures/board-sparring.json";
import f_board_stale from "../fixtures/board-stale.json";
import f_board_team_sparring from "../fixtures/board-team-sparring.json";
import f_board_team_tul from "../fixtures/board-team-tul.json";
import f_board_traditional_ended from "../fixtures/board-traditional-ended.json";
import f_board_traditional from "../fixtures/board-traditional.json";
import f_board_tul_result from "../fixtures/board-tul-result.json";
import f_board_tul_tie_break from "../fixtures/board-tul-tie-break.json";
import f_board_tul from "../fixtures/board-tul.json";
import f_board_waiting_empty from "../fixtures/board-waiting-empty.json";
import f_board_waiting from "../fixtures/board-waiting.json";
import f_operator_after_confirm from "../fixtures/operator-after-confirm.json";
import f_operator_bracket_finished from "../fixtures/operator-bracket-finished.json";
import f_operator_bracket from "../fixtures/operator-bracket.json";
import f_operator_break from "../fixtures/operator-break.json";
import f_operator_confirm from "../fixtures/operator-confirm.json";
import f_operator_device_emulator from "../fixtures/operator-device-emulator.json";
import f_operator_device_manual from "../fixtures/operator-device-manual.json";
import f_operator_device_no_driver from "../fixtures/operator-device-no-driver.json";
import f_operator_device_none from "../fixtures/operator-device-none.json";
import f_operator_device_silent from "../fixtures/operator-device-silent.json";
import f_operator_doctor from "../fixtures/operator-doctor.json";
import f_operator_journal_behind from "../fixtures/operator-journal-behind.json";
import f_operator_journal_failed from "../fixtures/operator-journal-failed.json";
import f_operator_link_lost from "../fixtures/operator-link-lost.json";
import f_operator_next_bout from "../fixtures/operator-next-bout.json";
import f_operator_no_ready_bouts from "../fixtures/operator-no-ready-bouts.json";
import f_operator_restarted from "../fixtures/operator-restarted.json";
import f_operator_running from "../fixtures/operator-running.json";
import f_operator_scored from "../fixtures/operator-scored.json";
import f_operator_selected from "../fixtures/operator-selected.json";
import f_operator_set_up_the_box from "../fixtures/operator-set-up-the-box.json";
import f_operator_setup_refused from "../fixtures/operator-setup-refused.json";
import f_operator_stale_board from "../fixtures/operator-stale-board.json";
import f_operator_team from "../fixtures/operator-team.json";
import f_operator_tied_wait from "../fixtures/operator-tied-wait.json";
import f_operator_traditional_ended from "../fixtures/operator-traditional-ended.json";
import f_operator_tul_tied from "../fixtures/operator-tul-tied.json";
import f_operator_tul from "../fixtures/operator-tul.json";

// A JSON import types every string as `string`, so the type check is on structure: every field
// of the hand-written type must be present with the right kind of value. The `screen` tags are
// checked at run time. The wire strings themselves are the Rust enums' names.
type Widen<T> = T extends string
  ? string
  : T extends readonly unknown[]
    ? Widen<T[number]>[]
    : T extends object
      ? { [K in keyof T]: Widen<T[K]> }
      : T;

const operator: Record<string, Widen<OperatorView>> = {
  "operator-after-confirm": f_operator_after_confirm,
  "operator-bracket-finished": f_operator_bracket_finished,
  "operator-bracket": f_operator_bracket,
  "operator-break": f_operator_break,
  "operator-confirm": f_operator_confirm,
  "operator-device-emulator": f_operator_device_emulator,
  "operator-device-manual": f_operator_device_manual,
  "operator-device-no-driver": f_operator_device_no_driver,
  "operator-device-none": f_operator_device_none,
  "operator-device-silent": f_operator_device_silent,
  "operator-doctor": f_operator_doctor,
  "operator-journal-behind": f_operator_journal_behind,
  "operator-journal-failed": f_operator_journal_failed,
  "operator-link-lost": f_operator_link_lost,
  "operator-next-bout": f_operator_next_bout,
  "operator-no-ready-bouts": f_operator_no_ready_bouts,
  "operator-restarted": f_operator_restarted,
  "operator-running": f_operator_running,
  "operator-scored": f_operator_scored,
  "operator-selected": f_operator_selected,
  "operator-set-up-the-box": f_operator_set_up_the_box,
  "operator-setup-refused": f_operator_setup_refused,
  "operator-stale-board": f_operator_stale_board,
  "operator-team": f_operator_team,
  "operator-tied-wait": f_operator_tied_wait,
  "operator-traditional-ended": f_operator_traditional_ended,
  "operator-tul-tied": f_operator_tul_tied,
  "operator-tul": f_operator_tul,
};

const board: Record<string, Widen<BoardView>> = {
  "board-leaders": f_board_leaders,
  "board-sparring-break": f_board_sparring_break,
  "board-sparring-confirmed": f_board_sparring_confirmed,
  "board-sparring-extra": f_board_sparring_extra,
  "board-sparring-paused": f_board_sparring_paused,
  "board-sparring-tied-wait": f_board_sparring_tied_wait,
  "board-sparring-winner": f_board_sparring_winner,
  "board-sparring": f_board_sparring,
  "board-stale": f_board_stale,
  "board-team-sparring": f_board_team_sparring,
  "board-team-tul": f_board_team_tul,
  "board-traditional-ended": f_board_traditional_ended,
  "board-traditional": f_board_traditional,
  "board-tul-result": f_board_tul_result,
  "board-tul-tie-break": f_board_tul_tie_break,
  "board-tul": f_board_tul,
  "board-waiting-empty": f_board_waiting_empty,
  "board-waiting": f_board_waiting,
};

const SCREENS: readonly string[] = BOARD_SCREENS;

test("every fixture on disk is checked against its type", () => {
  const onDisk = readdirSync(join(__dirname, "..", "fixtures"))
    .filter((f) => f.endsWith(".json"))
    .map((f) => f.slice(0, -5))
    .sort();
  expect([...Object.keys(operator), ...Object.keys(board)].sort()).toEqual(onDisk);
});

test("board fixtures carry a known screen tag", () => {
  for (const [name, view] of Object.entries(board)) {
    expect(SCREENS, name).toContain(view.screen);
  }
});

test("the operator's panel board carries a known screen tag", () => {
  for (const [name, view] of Object.entries(operator)) {
    if (view.bout) expect(SCREENS, name).toContain(view.bout.board.screen);
  }
});

/** What is wrong in a value: keys view.ts does not know, strings that are no known literal. */
function problems(value: unknown, field: string, path: string): string[] {
  if (typeof value === "string") {
    return FREE_TEXT_FIELDS.has(field) || KNOWN_LITERALS.has(value)
      ? []
      : [`${path}: unknown string "${value}"`];
  }
  if (Array.isArray(value)) return value.flatMap((v, i) => problems(v, field, `${path}[${i}]`));
  if (value && typeof value === "object") {
    return Object.entries(value).flatMap(([k, v]) => [
      ...(KNOWN_KEYS.has(k) ? [] : [`${path}.${k}: unknown key`]),
      ...problems(v, k, `${path}.${k}`),
    ]);
  }
  return [];
}

test("every string and key of every fixture is known to view.ts", () => {
  for (const [name, view] of Object.entries({ ...operator, ...board })) {
    expect(problems(view, "", name), name).toEqual([]);
  }
});

test("bracket entrants carry their draw number", () => {
  const cells = operator["operator-bracket"].selectedDivision!.bracket!.rounds.flat();
  const numbers = cells.flatMap((c) => [c.red?.number, c.blue?.number]).filter((n) => n != null);
  expect(numbers.length).toBeGreaterThan(0);
  expect(numbers.every((n) => typeof n === "number" && n > 0)).toBe(true);
});

test("the walk catches an unknown string and an unknown key, also in bout.board", () => {
  const view = structuredClone(operator["operator-running"]) as unknown as {
    bout: { board: { winner: string; extraField?: number } };
  };
  view.bout.board.winner = "Green";
  view.bout.board.extraField = 1;
  expect(problems(view, "", "v")).toEqual([
    `v.bout.board.winner: unknown string "Green"`,
    "v.bout.board.extraField: unknown key",
  ]);
});
