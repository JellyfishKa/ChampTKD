import { useState } from "react";
import { useTranslation } from "react-i18next";
import { SIDES, type Edit, type Side } from "../lib/view";
import type { Notice } from "./BoutPanel";
import { EmulatorPanel, judgesFor, type HandsetBoard, type HandsetCommands } from "./EmulatorPanel";

export const EDIT_REFUSALS = [
  "Finished",
  "PointsAboveCap",
  "RoundOutOfRange",
  "TimerAboveRoundLength",
  "TimerNotNormalised",
  "PenaltiesWouldEndBout",
  "NotDeclarable",
  "CellShowsTally",
  "FightClosed",
  "TimerIsTheStage",
];

function ManualFields({
  board,
  commands,
  notice,
}: {
  board: HandsetBoard;
  commands: HandsetCommands;
  notice: Notice | null;
}) {
  const { t } = useTranslation();
  const [side, setSide] = useState<Side>("Red");
  const [field, setField] = useState("1");
  const [cell, setCell] = useState<string | null>(null);
  const [time, setTime] = useState<string | null>(null);
  const [badNumber, setBadNumber] = useState(false);
  const [badTime, setBadTime] = useState(false);

  const cards = side === "Red" ? board.red : board.blue;
  const fields = [
    ...judgesFor(board).map((judge) => ({
      id: String(judge),
      label: t("operator.handsets.manual.judge", { judge }),
      current: cards.cells[judge - 1],
      edit: (value: number): Edit => ({ Points: { side, judge, value } }),
    })),
    {
      id: "remarks",
      label: t("operator.handsets.penalty.Remark.short"),
      current: cards.remarks,
      edit: (value: number): Edit => ({ Remarks: { side, value } }),
    },
    {
      id: "warnings",
      label: t("operator.handsets.penalty.Warning.short"),
      current: cards.warnings,
      edit: (value: number): Edit => ({ Warnings: { side, value } }),
    },
  ];
  const target = fields.find((item) => item.id === field) ?? fields[0];
  const numberText = cell ?? String(target.current ?? "");
  const timeText = time ?? ("time" in board ? board.time : "");

  const write = (edit: Edit) => {
    if (commands.ready()) void commands.run({ ManualEdit: edit });
  };
  const saveNumber = () => {
    const raw = numberText.trim().replace(",", ".");
    const isTulJudgeCell =
      (board.screen === "tul" || board.screen === "traditional") &&
      target.id !== "remarks" &&
      target.id !== "warnings";
    let value: number;
    if (isTulJudgeCell && /^\d{1,2}\.\d$/.test(raw)) {
      value = Math.round(Number(raw) * 10);
    } else {
      value = Number(raw);
    }
    if (!raw || !Number.isInteger(value) || value < 0 || value > 255) {
      setBadNumber(true);
      return;
    }
    write(target.edit(value));
  };
  const saveTime = () => {
    // Traditional sparring uses 0:00–0:75. The engine knows the bounds for each mode and phase.
    const parts = /^(\d{1,2}):(\d{2})$/.exec(timeText.trim());
    if (!parts) {
      setBadTime(true);
      return;
    }
    write({ Timer: { minutes: Number(parts[1]), seconds: Number(parts[2]) } });
  };

  return (
    <fieldset className="op-handset op-manual" disabled={commands.busy}>
      <legend className="op-sr-only">{t("operator.handsets.manual.title")}</legend>
      <form
        className="op-manual-cells"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          saveNumber();
        }}
      >
        <label>
          {t("operator.handsets.manual.side")}
          <select
            value={side}
            onChange={(e) => {
              setSide(e.target.value === "Blue" ? "Blue" : "Red");
              setCell(null);
              setBadNumber(false);
            }}
          >
            {SIDES.map((option) => <option key={option} value={option}>{t(`operator.handsets.side.${option}`)}</option>)}
          </select>
        </label>
        <label>
          {t("operator.handsets.manual.cell")}
          <select
            value={target.id}
            onChange={(e) => {
              setField(e.target.value);
              setCell(null);
              setBadNumber(false);
            }}
          >
            {fields.map((option) => <option key={option.id} value={option.id}>{option.label}</option>)}
          </select>
        </label>
        <label>
          {t("operator.handsets.manual.value")}
          <input
            type="number"
            min="0"
            max="255"
            value={numberText}
            onChange={(e) => {
              setCell(e.target.value);
              setBadNumber(false);
            }}
          />
        </label>
        <button type="submit">{t("operator.handsets.manual.saveCell")}</button>
        {(board.screen === "tul" || board.screen === "traditional") && (
          <p className="op-handset-help">{t("operator.handsets.manual.tenths")}</p>
        )}
        {badNumber && <p role="alert">{t("operator.handsets.manual.badNumber")}</p>}
      </form>
      {"time" in board ? (
        <form
          className="op-manual-time"
          onSubmit={(e) => {
            e.preventDefault();
            saveTime();
          }}
        >
          <label>
            {t("operator.handsets.manual.time")}
            <input
              type="text"
              value={timeText}
              onChange={(e) => {
                setTime(e.target.value);
                setBadTime(false);
              }}
            />
          </label>
          <button type="submit">{t("operator.handsets.manual.saveTime")}</button>
          {badTime && <p role="alert">{t("operator.handsets.manual.badTime")}</p>}
        </form>
      ) : (
        <p className="op-handset-help">{t("operator.bout.notice.TimerIsTheStage")}</p>
      )}
      {notice && (
        <div className={`op-notice op-notice-${notice.tone}`} role="alert" data-testid="handsets-notice">
          {notice.text}
        </div>
      )}
    </fieldset>
  );
}

export function ManualPanel({
  board,
  commands,
  notice,
}: {
  board: HandsetBoard | null;
  commands: HandsetCommands;
  notice: Notice | null;
}) {
  const { t } = useTranslation();
  return (
    <>
      {board && <details className="op-handset-more op-all-keys">
        <summary>{t("operator.handsets.manual.title")}</summary>
        <ManualFields board={board} commands={commands} notice={notice} />
      </details>}
      <EmulatorPanel board={board} commands={commands} />
    </>
  );
}
