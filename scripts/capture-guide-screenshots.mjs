#!/usr/bin/env node
/**
 * Reproducible screenshot server & capture utility for ChampTKD user guides (`docs/guide/images/`).
 *
 * Serves the real built production bundle (`apps/desktop/ui/dist`) with synthetic Russian tournament
 * data (zero PII) injected via `/__mock_tauri.js` (for desktop screens) and `/api/*` (for `judge.html`).
 *
 * Usage:
 *   node scripts/capture-guide-screenshots.mjs --serve [--port 4173]
 *   node scripts/capture-guide-screenshots.mjs               # captures SCENES via headless Chrome/Edge
 */

import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { execFile } from "node:child_process";
import { promisify } from "node:util";

const REPO_ROOT = path.resolve(import.meta.dirname, "..");
const DIST_DIR = process.env.CHAMPTKD_TEST_DIST ?? path.join(REPO_ROOT, "apps", "desktop", "ui", "dist");
const OUT_DIR = process.env.CHAMPTKD_GUIDE_OUT ?? path.join(REPO_ROOT, "docs", "guide", "images");

const APP_VERSION = JSON.parse(fs.readFileSync(path.join(REPO_ROOT, "apps/desktop/ui/package.json"), "utf8")).version;

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".json": "application/json; charset=utf-8",
  ".ico": "image/x-icon",
  ".woff2": "font/woff2",
};

/** Generate a crisp authentic-looking QR SVG for demo URL `http://192.168.1.42:47832/?pin=4829`. */
function makeDemoQrSvg() {
  const n = 29;
  const grid = Array.from({ length: n }, () => Array(n).fill(false));
  const finder = (r0, c0) => {
    for (let r = 0; r < 7; r++) {
      for (let c = 0; c < 7; c++) {
        const edge = r === 0 || r === 6 || c === 0 || c === 6;
        const inner = r >= 2 && r <= 4 && c >= 2 && c <= 4;
        grid[r0 + r][c0 + c] = edge || inner;
      }
    }
  };
  finder(0, 0);
  finder(0, n - 7);
  finder(n - 7, 0);
  for (let i = 8; i < n - 8; i++) {
    grid[6][i] = i % 2 === 0;
    grid[i][6] = i % 2 === 0;
  }
  // Alignment pattern at (20, 20)
  for (let r = -2; r <= 2; r++) {
    for (let c = -2; c <= 2; c++) {
      grid[22 + r][22 + c] = Math.abs(r) === 2 || Math.abs(c) === 2 || (r === 0 && c === 0);
    }
  }
  let seed = 4829173;
  const next = () => {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    return seed;
  };
  const inReserved = (r, c) =>
    (r < 8 && c < 8) ||
    (r < 8 && c >= n - 8) ||
    (r >= n - 8 && c < 8) ||
    r === 6 ||
    c === 6 ||
    (r >= 20 && r <= 24 && c >= 20 && c <= 24);
  for (let r = 0; r < n; r++) {
    for (let c = 0; c < n; c++) {
      if (!inReserved(r, c)) grid[r][c] = ((next() >>> 16) & 1) === 1;
    }
  }
  const quiet = 3;
  const size = n + quiet * 2;
  let d = "";
  for (let r = 0; r < n; r++) {
    for (let c = 0; c < n; c++) {
      if (grid[r][c]) d += `M${c + quiet} ${r + quiet}h1v1h-1z`;
    }
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${size} ${size}" shape-rendering="crispEdges"><rect width="100%" height="100%" fill="#ffffff"/><path d="${d}" fill="#0f172a"/></svg>`;
}

const DEMO_QR_SVG = makeDemoQrSvg();

const SPARRING_BOARD = {
  screen: "sparring",
  header: {
    mat: 1,
    category: "Юниоры 14–15 лет, до 60 кг",
    position: { stage: { kind: "semifinal" }, index: 1, count: 2 },
  },
  time: "01:18",
  round: { kind: "Regular", index: 2, count: 2 },
  paused: false,
  inBreak: false,
  red: {
    name: "Соколов Д. А.",
    club: "СК «Олимп»",
    cells: [14, 15, 13, 16, null],
    remarks: 1,
    warnings: 0,
    total: null,
  },
  blue: {
    name: "Морозов И. В.",
    club: "СК «Титан»",
    cells: [11, 12, 13, 12, null],
    remarks: 2,
    warnings: 1,
    total: null,
  },
  votes: { red: 3, blue: 0, draw: 1 },
  winner: null,
};

const TUL_BOARD = {
  screen: "tul",
  header: {
    mat: 1,
    category: "Туль, Юниорки, 14–15 лет, II дан",
    position: { stage: { kind: "final" }, index: 1, count: 1 },
  },
  team: false,
  tulName: "Чун-Му",
  stage: { stage: "firstTul", attempt: 1, tieBreak: false, tuls: 2 },
  red: {
    name: "Ковалёва А. С.",
    club: "СК «Витязь»",
    cells: [94, 94, 96, 92, 94],
    remarks: 0,
    warnings: 0,
    total: 470,
  },
  blue: {
    name: "Орлова Е. П.",
    club: "СК «Авангард»",
    cells: [92, 92, 90, 94, 90],
    remarks: 0,
    warnings: 0,
    total: 458,
  },
  votes: { red: 4, blue: 1, draw: 0 },
  winner: null,
};

const CALL_SHEET = [
  {
    category: "Юниоры 14–15 лет, до 60 кг",
    boutNumber: 12,
    stage: "1/2",
    redName: "Соколов Д. А.",
    redClub: "СК «Олимп»",
    blueName: "Морозов И. В.",
    blueClub: "СК «Титан»",
    onBoard: true,
  },
  {
    category: "Юниоры 14–15 лет, до 60 кг",
    boutNumber: 13,
    stage: "1/2",
    redName: "Волков А. Н.",
    redClub: "СК «Витязь»",
    blueName: "Лебедев К. П.",
    blueClub: "СК «Авангард»",
    onBoard: false,
  },
  {
    category: "Туль, Юниорки, 14–15 лет, II дан",
    boutNumber: 14,
    stage: "Final",
    redName: "Ковалёва А. С.",
    redClub: "СК «Витязь»",
    blueName: "Орлова Е. П.",
    blueClub: "СК «Авангард»",
    onBoard: false,
  },
  {
    category: "Мужчины 18+, до 71 кг",
    boutNumber: 15,
    stage: "1/4",
    redName: "Кузнецов М. О.",
    redClub: "СК «Север»",
    blueName: "Павлов С. Е.",
    blueClub: "СК «Олимп»",
    onBoard: false,
  },
].map((entry) => ({
  ...entry,
  redKey: "red-" + entry.boutNumber,
  blueKey: "blue-" + entry.boutNumber,
}));

const OPERATOR_VIEW = {
  device: { kind: "Emulator", link: null },
  banner: null,
  resultsBehind: 0,
  hints: [],
  divisions: [
    {
      id: 1,
      label: "Спарринг, Юниоры, 14–15 лет, до 60 кг",
      state: "Running",
      played: 2,
      bouts: 5,
      scored: false,
      selected: true,
      onBoard: true,
    },
    {
      id: 2,
      label: "Туль, Юниорки, 14–15 лет, II дан",
      state: "Drawn",
      played: 0,
      bouts: 3,
      scored: false,
      selected: false,
      onBoard: false,
    },
    {
      id: 3,
      label: "Спарринг, Мужчины, 18+, до 71 кг",
      state: "Drawn",
      played: 0,
      bouts: 7,
      scored: false,
      selected: false,
      onBoard: false,
    },
  ],
  selectedDivision: {
    id: 1,
    label: "Спарринг, Юниоры, 14–15 лет, до 60 кг",
    bracket: {
      rounds: [
        [
          {
            key: { round: 0, slot: 0 },
            number: 10,
            position: { stage: { kind: "quarterfinal" }, index: 1, count: 2 },
            red: { number: 1, name: "Соколов Д. А.", club: "СК «Олимп»", team: false },
            blue: { number: 2, name: "Фёдоров Р. И.", club: "СК «Север»", team: false },
            winner: "Red",
            state: "played",
          },
          {
            key: { round: 0, slot: 1 },
            number: 11,
            position: { stage: { kind: "quarterfinal" }, index: 2, count: 2 },
            red: { number: 3, name: "Громов Е. В.", club: "СК «Барс»", team: false },
            blue: { number: 4, name: "Морозов И. В.", club: "СК «Титан»", team: false },
            winner: "Blue",
            state: "played",
          },
        ],
        [
          {
            key: { round: 1, slot: 0 },
            number: 12,
            position: { stage: { kind: "semifinal" }, index: 1, count: 2 },
            red: { number: 1, name: "Соколов Д. А.", club: "СК «Олимп»", team: false },
            blue: { number: 4, name: "Морозов И. В.", club: "СК «Титан»", team: false },
            winner: null,
            state: "onBoard",
          },
          {
            key: { round: 1, slot: 1 },
            number: 13,
            position: { stage: { kind: "semifinal" }, index: 2, count: 2 },
            red: { number: 5, name: "Волков А. Н.", club: "СК «Витязь»", team: false },
            blue: { number: 6, name: "Лебедев К. П.", club: "СК «Авангард»", team: false },
            winner: null,
            state: "ready",
          },
        ],
        [
          {
            key: { round: 2, slot: 0 },
            number: 14,
            position: { stage: { kind: "final" }, index: 1, count: 1 },
            red: null,
            blue: null,
            winner: null,
            state: "waiting",
          },
        ],
      ],
      thirdPlace: null,
      places: [],
    },
    scored: null,
  },
  bout: {
    division: 1,
    key: { round: 1, slot: 0 },
    number: 12,
    onBoard: true,
    phase: "running",
    board: SPARRING_BOARD,
  },
  prompts: [],
  ruleTimers: { active: null, medicalLeft: { red: 120, blue: 120 } },
  primaryAction: { action: "none" },
  canUndo: false,
  hybridJudges: ["Default", "Phone", "Default", "Default", "Phone"],
};

const PHONE_SERVER_STATUS = {
  running: true,
  port: 47832,
  url: "http://192.168.1.42:47832",
  addresses: ["192.168.1.42"],
  qrSvg: DEMO_QR_SVG,
  pin: "4829",
  viewerPin: "3105",
  attendance: { "red-13": "called" },
  attendanceDetails: [{
    key: CALL_SHEET[1].redKey, name: CALL_SHEET[1].redName, category: CALL_SHEET[1].category,
    status: "called", changedMs: Date.now() - 15000,
  }],
  locked: false,
  allowTimekeeper: true,
  autoHybrid: true,
  seats: [
    {
      role: { kind: "judge", judge: 2 },
      label: "iPhone 14 (Судья 2)",
      online: true,
      lastSeenMs: 320,
      rttMs: 14,
      batteryPct: 86,
      lastPressMs: 1200,
    },
    {
      role: { kind: "judge", judge: 5 },
      label: "Samsung A54 (5-й на туль)",
      online: true,
      lastSeenMs: 410,
      rttMs: 19,
      batteryPct: 74,
      lastPressMs: 4800,
    },
    {
      role: { kind: "timekeeper" },
      label: "iPad mini (Арбитр)",
      online: true,
      lastSeenMs: 280,
      rttMs: 11,
      batteryPct: 92,
      lastPressMs: 900,
    },
  ],
  callSheetViewers: 2,
};

const EQUIPMENT_STATUS = {
  link: { Connected: { port: "COM4" } },
  driverMissing: false,
  sound: true,
  monitors: [
    { name: "DISPLAY1", width: 1920, height: 1080, primary: true },
    { name: "DISPLAY2 (HDMI ТВ)", width: 1920, height: 1080, primary: false },
  ],
  boardOn: "DISPLAY2 (HDMI ТВ)",
  boardMonitor: "DISPLAY2 (HDMI ТВ)",
  previewOn: false,
  portOverride: null,
  ports: ["COM4"],
  activeJudges: [1, 3, 4],
  testPicture: false,
  simulationAllowed: true,
  winnerDisplay: { seconds: 10, showScore: true },
  device: "Hardware",
  animations: true,
};

const SECRETARY_WORKSPACE = {
  path: "C:\\Турниры\\Кубок-Содружества-2026.champ",
  input: {
    name: "Кубок Содружества 2026",
    date: { year: 2026, month: 11, day: 14 },
    signups:
      "Соколов Дмитрий Андреевич;2011;М;58.4;СК «Олимп»;Москва;Иванов А.П.;1 дан\n" +
      "Морозов Илья Викторович;2011;М;59.1;СК «Титан»;Московская обл.;Петров С.В.;1 дан\n" +
      "Волков Алексей Николаевич;2012;М;57.8;СК «Витязь»;Тульская обл.;Смирнов К.А.;1 гуп\n" +
      "Лебедев Кирилл Павлович;2011;М;59.5;СК «Авангард»;Калужская обл.;Кузнецов В.И.;1 дан\n" +
      "Ковалёва Анна Сергеевна;2011;Ж;51.2;СК «Витязь»;Тульская обл.;Смирнов К.А.;2 дан\n" +
      "Орлова Елена Петровна;2012;Ж;50.4;СК «Авангард»;Калужская обл.;Кузнецов В.И.;2 дан",
    discipline: "both",
    drawMode: "Spread",
    separation: "Hierarchy",
    ageRule: "ByYear",
    tiedThird: "ShareTwoBronzes",
    matByDivision: { "1": 1, "2": 1, "3": 2 },
    categoryCodes: { "1": "10101", "2": "10102", "3": "10201" },
  },
  preview: {
    athleteCount: 48,
    clubCount: 8,
    divisionCount: 6,
    boutCount: 42,
    athletes: [
      { id: 1, name: "Соколов Дмитрий Андреевич", club: "СК «Олимп»", region: "Москва", coach: "Иванов А.П.", weightGrams: 58400, admitted: true, qualification: "1 дан" },
      { id: 2, name: "Морозов Илья Викторович", club: "СК «Титан»", region: "Московская обл.", coach: "Петров С.В.", weightGrams: 59100, admitted: true, qualification: "1 дан" },
      { id: 3, name: "Волков Алексей Николаевич", club: "СК «Витязь»", region: "Тульская обл.", coach: "Смирнов К.А.", weightGrams: 57800, admitted: true, qualification: "1 гуп" },
      { id: 4, name: "Лебедев Кирилл Павлович", club: "СК «Авангард»", region: "Калужская обл.", coach: "Кузнецов В.И.", weightGrams: 59500, admitted: true, qualification: "1 дан" },
      { id: 5, name: "Ковалёва Анна Сергеевна", club: "СК «Витязь»", region: "Тульская обл.", coach: "Смирнов К.А.", weightGrams: 51200, admitted: true, qualification: "2 дан" },
      { id: 6, name: "Орлова Елена Петровна", club: "СК «Авангард»", region: "Калужская обл.", coach: "Кузнецов В.И.", weightGrams: 50400, admitted: true, qualification: "2 дан" },
    ],
    divisions: [
      {
        id: "1", name: "Спарринг, Юниоры, 14–15 лет, до 60 кг", code: "10101", athleteCount: 8, boutCount: 7, mat: 1, discipline: "sparring", hasBracket: true,
        boutFormat: { kind: "sparring", rounds: 2, roundSeconds: 120 },
        matches: [
          { number: 10, round: 1, red: "Соколов Д. А.", blue: "Фёдоров Р. И.", redId: 1, blueId: 2, canSwap: false, winner: "Соколов Д. А." },
          { number: 11, round: 1, red: "Громов Е. В.", blue: "Морозов И. В.", redId: 3, blueId: 4, canSwap: false, winner: "Морозов И. В." },
          { number: 12, round: 2, red: "Соколов Д. А.", blue: "Морозов И. В.", redId: 1, blueId: 4, canSwap: false },
          { number: 13, round: 2, red: "Волков А. Н.", blue: "Лебедев К. П.", redId: 5, blueId: 6, canSwap: true },
          { number: 14, round: 3, red: null, blue: null, canSwap: false },
        ],
      },
      {
        id: "2", name: "Туль, Юниорки, 14–15 лет, II дан", code: "10102", athleteCount: 6, boutCount: 5, mat: 1, discipline: "tul", hasBracket: true,
        boutFormat: { kind: "tul", tuls: 1 },
        matches: [
          { number: 14, round: 2, red: "Ковалёва А. С.", blue: "Орлова Е. П.", redId: 5, blueId: 6, canSwap: true },
        ],
      },
      {
        id: "3", name: "Спарринг, Мужчины, 18+, до 71 кг", code: "10201", athleteCount: 10, boutCount: 9, mat: 2, discipline: "sparring", hasBracket: true,
        boutFormat: { kind: "sparring", rounds: 2, roundSeconds: 120 },
        matches: [
          { number: 15, round: 1, red: "Кузнецов М. О.", blue: "Павлов С. Е.", redId: 7, blueId: 8, canSwap: true },
        ],
      },
      {
        id: "4", name: "Спарринг, Юноши, 11–13 лет, до 45 кг", code: "10202", athleteCount: 12, boutCount: 11, mat: 2, discipline: "sparring", hasBracket: true,
        boutFormat: { kind: "sparring", rounds: 2, roundSeconds: 120 },
        matches: [
          { number: 21, round: 1, red: "Тихонов А. Д.", blue: "Романов Н. П.", redId: 9, blueId: 10, canSwap: true },
        ],
      },
      {
        id: "5", name: "Спарринг, Женщины, 18+, до 62 кг", code: "10301", athleteCount: 6, boutCount: 5, mat: 3, discipline: "sparring", hasBracket: true,
        boutFormat: { kind: "sparring", rounds: 2, roundSeconds: 120 },
        matches: [
          { number: 31, round: 1, red: "Белова Е. А.", blue: "Зайцева М. И.", redId: 11, blueId: 12, canSwap: true },
        ],
      },
      {
        id: "6", name: "Туль, Юниоры, 14–15 лет, I дан", code: "10302", athleteCount: 6, boutCount: 5, mat: 3, discipline: "tul", hasBracket: true,
        boutFormat: { kind: "tul", tuls: 1 },
        matches: [
          { number: 36, round: 1, red: "Миронов В. С.", blue: "Егоров И. К.", redId: 13, blueId: 14, canSwap: true },
        ],
      },
    ],
  },
  lanHost: { address: "192.168.1.42:47831", code: "739142" },
  reportOfficials: { chiefJudge: "Соколов В. Н.", chiefSecretary: "Белова Е. А." },
};

function buildMockTauriScript(scene) {
  const isBoardTul = scene === "board-tul";
  const isStart = scene === "start-light" || scene === "start-dark";
  const isPhonesModal = scene === "operator-phones" || scene === "hardware";
  const opView = isPhonesModal
    ? { ...OPERATOR_VIEW, device: { kind: "Hardware", link: { Connected: { port: "COM4" } } } }
    : scene === "manual" ? { ...OPERATOR_VIEW, device: { kind: "Manual", link: null } } : OPERATOR_VIEW;
  const boardView = isBoardTul ? TUL_BOARD : SPARRING_BOARD;

  return `
(function () {
  const SCENE = ${JSON.stringify(scene)};
  const THEME = SCENE === "start-dark" ? "dark" : "light";
  try { localStorage.setItem("champtkd.theme", THEME); } catch {}
  document.documentElement.dataset.theme = THEME;

  const callbacks = new Map();
  let nextCbId = 1;
  const listeners = new Map();

  const STATUS = {
    open: ${JSON.stringify(!isStart)},
    notice: null,
    trainingExists: true,
  };
  const SETTINGS = {
    schema: 2,
    language: new URLSearchParams(location.search).get("lang") === "en" ? "en" : "ru",
    board_monitor: "DISPLAY2 (HDMI ТВ)",
    animations: true,
    device: ${JSON.stringify(isPhonesModal ? "Hardware" : scene === "manual" ? "Manual" : "Emulator")},
    last_tournament: "C:\\\\Турниры\\\\Кубок-Содружества-2026.champ",
  };
  const OP_VIEW = ${JSON.stringify(opView)};
  const BOARD_VIEW = ${JSON.stringify(boardView)};
  const PHONE_STATUS = ${JSON.stringify(PHONE_SERVER_STATUS)};
  const EQUIP_STATUS = ${JSON.stringify(EQUIPMENT_STATUS)};
  const SEC_DOC = ${JSON.stringify(SECRETARY_WORKSPACE)};
  if (SCENE === "stages") {
    for (const d of SEC_DOC.preview.divisions) {
      d.boutFormat = d.discipline === "tul" ? { kind: "tul", tuls: 1 }
        : { kind: "sparring", rounds: 1, roundSeconds: 90 };
    }
    SEC_DOC.preview.divisions[0].formatLock = "started";
    SEC_DOC.preview.divisions[4].formatLock = "shared";
    window.stageWrites = [];
  }
  const journey = SCENE === "secretary-journey";
  if (journey) {
    STATUS.open = false;
    window.__secretaryJourney = { saveAttempts: 0, opened: null };
  }
  function previewSample(input) {
    const rows = input.signups.trim().split("\\n").slice(1).map(row => row.split("\\t"));
    const athletes = rows.map(([name, club], index) => ({ id: index + 1, name, club, admitted: true }));
    const divisions = ["Юниоры до 60 кг", "Юниорки до 55 кг"].map((name, i) => ({
      id: String(i + 1), name, code: String(10101 + i), mat: 1, discipline: "sparring", athleteCount: 4, boutCount: 3
    }));
    SEC_DOC.input = input;
    SEC_DOC.preview = { athleteCount: athletes.length, athletes, clubCount: 3, divisionCount: 2, boutCount: 6, divisions };
    return SEC_DOC.preview;
  }
  function openSample(args) {
    window.__secretaryJourney.opened = args;
    STATUS.open = true;
    const { athletes, divisions } = SEC_DOC.preview;
    const board = OP_VIEW.bout.board;
    board.header.category = divisions[0].name;
    board.header.mat = args.mat;
    board.header.position.stage.kind = "semifinal";
    board.time = "02:00";
    board.round.index = 1;
    board.votes = { red: 0, draw: 4, blue: 0 };
    for (const [i, side] of [board.red, board.blue].entries()) {
      Object.assign(side, { name: athletes[i].name, club: athletes[i].club, cells: [0, 0, 0, 0, null], remarks: 0, warnings: 0 });
    }
    OP_VIEW.bout.key = { round: 0, slot: 0 };
    OP_VIEW.bout.number = 1;
    OP_VIEW.divisions = divisions.map((d, i) => ({ ...OP_VIEW.divisions[i], label: d.name, played: 0, bouts: 3 }));
    OP_VIEW.selectedDivision.label = divisions[0].name;
    const bracket = OP_VIEW.selectedDivision.bracket;
    const entrant = i => ({ number: i + 1, name: athletes[i].name, club: athletes[i].club, team: false });
    bracket.rounds = [[0, 1].map(i => ({
      key: { round: 0, slot: i }, number: i + 1, position: { stage: { kind: "semifinal" }, index: i + 1, count: 2 },
      red: entrant(i * 2), blue: entrant(i * 2 + 1), winner: null, state: i ? "ready" : "onBoard"
    })), [{ ...bracket.rounds[2][0], key: { round: 1, slot: 0 }, number: 3 }]];
  }

  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener(event, eventId) {
      const set = listeners.get(event);
      if (set) set.delete(eventId);
    },
  };

  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: SCENE.startsWith("board") ? "board" : "main" },
      currentWebview: { label: SCENE.startsWith("board") ? "board" : "main" },
    },
    transformCallback(cb) {
      const id = nextCbId++;
      callbacks.set(id, cb);
      return id;
    },
    unregisterCallback(id) {
      callbacks.delete(id);
    },
    async invoke(cmd, args) {
      if (cmd === "plugin:event|listen") {
        const ev = args.event;
        if (!listeners.has(ev)) listeners.set(ev, new Set());
        listeners.get(ev).add(args.handler);
        return args.handler;
      }
      if (cmd === "plugin:event|unlisten") {
        const set = listeners.get(args.event);
        if (set) set.delete(args.eventId);
        return null;
      }
      switch (cmd) {
        case "app_version": return ${JSON.stringify(APP_VERSION)};
        case "get_settings": return SETTINGS;
        case "get_board_settings": return { language: SETTINGS.language, animations: true };
        case "tournament_open": return STATUS;
        case "secretary_has_prepared": return !journey || window.__secretaryJourney.saveAttempts >= 2;
        case "lan_rebind_available": return false;
        case "get_operator_view": return OP_VIEW;
        case "get_board_view": return BOARD_VIEW;
        case "phone_server_status": return PHONE_STATUS;
        case "start_phone_server": return PHONE_STATUS;
        case "equipment_status": return EQUIP_STATUS;
        case "secretary_load": return journey && window.__secretaryJourney.saveAttempts < 2 ? null : SEC_DOC;
        case "secretary_preview": return journey ? previewSample(args.input) : SEC_DOC.preview;
        case "secretary_prepare":
          if (journey && ++window.__secretaryJourney.saveAttempts === 1) throw "secretary.errors.exists";
          return journey ? previewSample(args.input) : SEC_DOC.preview;
        case "secretary_open_mat":
          if (journey) openSample(args);
          return null;
        case "secretary_save_plan": {
          if (SCENE !== "stages" || !args.plan.boutFormats) throw Error("Unexpected plan edit");
          const formats = args.plan.boutFormats;
          window.stageWrites.push(formats);
          for (const d of SEC_DOC.preview.divisions) {
            if (formats[d.id]) d.boutFormat = formats[d.id];
          }
          return structuredClone(SEC_DOC);
        }
        case "secretary_save_report_officials": return SEC_DOC.reportOfficials = args.officials;
        case "secretary_results": return {
          tournament: SEC_DOC.input.name,
          provisional: true,
          officials: SEC_DOC.reportOfficials,
          divisions: SEC_DOC.preview.divisions.map(({ id, name, code }) => ({
            id, label: name, code, state: id === "1" ? "Running" : "Drawn",
            canExportBrackets: false,
            rows: SEC_DOC.preview.athletes
              .filter((athlete) => (athlete.id <= 4 ? "1" : "2") === id)
              .map(({ id, name, club, region }) => ({
                id: String(id), name, club, region, team: false, place: null, festivalMedals: 0,
              })),
          })),
          standings: [],
          standingsSettings: { order: "Medals", level: "Club", medalMinEntrants: 3, countFestivalMedals: false, points: [] },
        };
        case "secretary_live_mat_context": return { sameWorkspace: true, mat: 1 };
        case "host_category_overview": return null;
        case "log_ui_error": return null;
        default: return null;
      }
    },
  };

  if (SCENE === "quick-diagnostics" || SCENE === "quick-operator") {
    window.addEventListener("load", () => {
      let retries = 25;
      const open = () => {
        const tools = document.querySelector(".op-bout-tools summary");
        const target = SCENE === "quick-operator"
          ? tools
          : tools && [...document.querySelectorAll("button")].find((b) => b.textContent === "Настройки и сервис");
        if (target) target.click();
        else if (--retries > 0) setTimeout(open, 80);
      };
      open();
    });
  }
  if (SCENE === "results") {
    window.addEventListener("load", () => {
      let retries = 25;
      const open = () => {
        const tab = [...document.querySelectorAll(".secretary-tabs button")].find(b => b.textContent.trim() === "Результаты");
        if (tab) tab.click();
        else if (--retries > 0) setTimeout(open, 80);
      };
      open();
    });
  }
  if (SCENE === "operator-phones") {
    window.addEventListener("load", () => {
      setTimeout(() => {
        const btns = Array.from(document.querySelectorAll("button"));
        const target = btns.find((b) => /Телефоны|Phones/i.test(b.textContent || ""));
        if (target) target.click();
      }, 350);
    });
  }
})();
`;
}

function buildPhoneState(scene) {
  const tul = scene === "phone-tul";
  const role = scene === "phone-viewer" ? { kind: "viewer" }
    : scene === "phone-callsheet" ? { kind: "callSheet" }
    : { kind: "judge", judge: tul ? 5 : 2 };
  return {
    role,
    allowTimekeeper: true,
    state: {
      mat: 1,
      attempt: tul ? 14 : 12,
      tournament: SECRETARY_WORKSPACE.input.name,
      deviceKind: "Hardware",
      hybridJudges: tul ? ["Default", "Default", "Default", "Default", "Phone"] : OPERATOR_VIEW.hybridJudges,
      board: tul ? TUL_BOARD : SPARRING_BOARD,
      boutOnBoard: true,
      callSheet: CALL_SHEET,
      attendance: PHONE_SERVER_STATUS.attendance,
      athletes: SECRETARY_WORKSPACE.preview.athletes.map(({ id, name, club, region, coach }) => {
        const pair = CALL_SHEET[Math.floor((id - 1) / 2)];
        return { key: id % 2 ? pair.redKey : pair.blueKey, name, club, region, coach, drawNumber: id };
      }),
    },
  };
}

let activePhoneScene = "phone-sparring";

function createServer() {
  return http.createServer((req, res) => {
    const url = new URL(req.url || "/", "http://127.0.0.1");
    const pathname = url.pathname;
    const scene = url.searchParams.get("scene") || "start-light";

    if (pathname === "/__mock_tauri.js") {
      res.writeHead(200, { "Content-Type": "application/javascript; charset=utf-8" });
      res.end(buildMockTauriScript(scene));
      return;
    }

    if (pathname === "/api/info") {
      res.writeHead(200, { "Content-Type": "application/json; charset=utf-8" });
      res.end(
        JSON.stringify({
          mat: 1,
          tournament: "Кубок Содружества 2026",
          locked: false,
          allowTimekeeper: true,
          deviceKind: "Hardware",
          occupiedJudges: [2, 5],
          timekeeperOccupied: true,
          hybridJudges: OPERATOR_VIEW.hybridJudges,
        }),
      );
      return;
    }

    if (pathname === "/api/state") {
      res.writeHead(200, { "Content-Type": "application/json; charset=utf-8" });
      res.end(JSON.stringify(buildPhoneState(activePhoneScene)));
      return;
    }

    if (pathname === "/api/events") {
      res.writeHead(200, {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
      });
      res.write(`data: ${JSON.stringify(buildPhoneState(activePhoneScene))}\n\n`);
      const timer = setInterval(() => res.write(": keepalive\n\n"), 10000);
      req.on("close", () => clearInterval(timer));
      return;
    }

    if (pathname === "/api/join" || pathname === "/api/press" || pathname === "/api/heartbeat" || pathname === "/api/leave") {
      const st = buildPhoneState(activePhoneScene);
      res.writeHead(200, { "Content-Type": "application/json; charset=utf-8" });
      res.end(JSON.stringify({ ok: true, token: "demo-token", role: st.role, state: st.state }));
      return;
    }

    // HTML entry points with injected preload
    if (pathname === "/" || pathname === "/index.html") {
      let html = fs.readFileSync(path.join(DIST_DIR, "index.html"), "utf8");
      html = html.replace("<head>", `<head><script src="/__mock_tauri.js?scene=${encodeURIComponent(scene)}"></script>`);
      res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
      res.end(html);
      return;
    }

    if (pathname === "/judge.html" || pathname === "/judge") {
      if (url.searchParams.get("scene")) {
        activePhoneScene = url.searchParams.get("scene");
      }
      const st = buildPhoneState(activePhoneScene);
      const preload = activePhoneScene === "phone-join"
        ? `<script>try { sessionStorage.clear(); localStorage.setItem("champtkd.phone.lang", "ru"); } catch {}</script>`
        : `<script>
        try {
          sessionStorage.setItem("champtkd.phone.token", "demo-token");
          sessionStorage.setItem("champtkd.phone.role", ${JSON.stringify(JSON.stringify(st.role))});
          sessionStorage.setItem("champtkd.phone.pin", ${JSON.stringify(st.role.kind === "viewer" ? PHONE_SERVER_STATUS.viewerPin : PHONE_SERVER_STATUS.pin)});
          localStorage.setItem("champtkd.phone.lang", "ru");
        } catch {}
      </script>`;
      let html = fs.readFileSync(path.join(DIST_DIR, "judge.html"), "utf8");
      html = html.replace("<head>", `<head>${preload}`);
      res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
      res.end(html);
      return;
    }

    // Static asset from dist
    const safeRel = path.normalize(pathname).replace(/^(\.\.(\/|\\|$))+/, "");
    const filePath = path.join(DIST_DIR, safeRel);
    if (filePath.startsWith(DIST_DIR) && fs.existsSync(filePath) && fs.statSync(filePath).isFile()) {
      const ext = path.extname(filePath).toLowerCase();
      res.writeHead(200, { "Content-Type": MIME[ext] || "application/octet-stream" });
      fs.createReadStream(filePath).pipe(res);
      return;
    }

    res.writeHead(404);
    res.end("Not found");
  });
}

export const SCENES = [
  { file: "results.png", url: "/?scene=results#/secretary", width: 1360, height: 970 },
  { file: "quick-secretary.png", url: "/?scene=secretary#/secretary", width: 1024, height: 600 },
  { file: "quick-operator.png", url: "/?scene=quick-operator", width: 1024, height: 600 },
  { file: "quick-diagnostics.png", url: "/?scene=quick-diagnostics", width: 1024, height: 600 },
  { file: "01-start-light.png", url: "/?scene=start-light", width: 1280, height: 1240 },
  { file: "02-start-dark.png", url: "/?scene=start-dark", width: 1280, height: 1240 },
  { file: "03-secretary.png", url: "/?scene=secretary#/secretary", width: 1360, height: 860 },
  { file: "04-operator-mat.png", url: "/?scene=operator", width: 1360, height: 860 },
  { file: "05-phones-qr-hybrid.png", url: "/?scene=operator-phones", width: 1360, height: 1540 },
  { file: "06-board-sparring.png", url: "/?scene=board-sparring#/board", width: 1280, height: 720 },
  { file: "07-board-tul.png", url: "/?scene=board-tul#/board", width: 1280, height: 720 },
  { file: "08-phone-join.png", url: "/judge.html?scene=phone-join", width: 390, height: 844 },
  { file: "09-phone-judge-sparring.png", url: "/judge.html?scene=phone-sparring", width: 390, height: 844 },
  { file: "10-phone-judge-tul.png", url: "/judge.html?scene=phone-tul", width: 390, height: 844 },
  { file: "12-phone-callsheet.png", url: "/judge.html?scene=phone-callsheet", width: 390, height: 844 },
  { file: "11-equipment.png", url: "/?scene=equipment#/equipment", width: 1280, height: 2000 },
];

function findBrowser() {
  const candidates = [
    process.env.CHROME_PATH,
    "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
    "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
    "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  ].filter(Boolean);
  return candidates.find((p) => fs.existsSync(p));
}

async function main() {
  const args = process.argv.slice(2);
  const serveOnly = args.includes("--serve");
  const portIdx = args.indexOf("--port");
  const port = portIdx >= 0 ? Number(args[portIdx + 1]) : 4173;

  const server = createServer();
  await new Promise((resolve) => server.listen(port, "127.0.0.1", resolve));
  const base = `http://127.0.0.1:${port}`;
  console.log(`ChampTKD guide screenshot server running on ${base}`);

  if (serveOnly) {
    for (const s of SCENES) {
      console.log(`  ${s.file} -> ${base}${s.url} (${s.width}x${s.height})`);
    }
    return;
  }

  const browser = findBrowser();
  if (!browser) {
    console.error("No Chrome/Edge browser found. Set CHROME_PATH or run with --serve.");
    server.close();
    process.exit(1);
  }
  fs.mkdirSync(OUT_DIR, { recursive: true });
  // The headless Chrome CLI clamps narrow windows and waits on the live SSE connection.
  // Playwright sets the content viewport independently of the OS window size.
  const { stdout } = await promisify(execFile)(
    process.env.PYTHON || (process.platform === "win32" ? "py" : "python3"),
    [path.join(REPO_ROOT, "scripts", "capture-scenes.py"), base, browser, OUT_DIR, JSON.stringify(SCENES)],
    { windowsHide: true, timeout: 120000 },
  );
  console.log(stdout.trim());
  server.close();
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
