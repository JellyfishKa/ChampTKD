import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { DivisionId, MatCommand, ReroundBasis, ScoredRound, ScoredView, StrikeLabel, StrikeResult } from "../lib/view";
import type { Commands } from "./BoutPanel";
import { Dialog } from "./Dialog";

interface StrikeCell {
  roundNo: number;
  strikeNo: number;
  label: StrikeLabel;
  entrant: number;
  name: string;
  result: StrikeResult | null;
}

function StrikeEditor({ cell, save }: { cell: StrikeCell; save: (result: StrikeResult) => void }) {
  const { t } = useTranslation();
  const [text, setText] = useState(cell.result && typeof cell.result === "object" ? String(cell.result.Points) : "");
  const points = Number(text);
  const valid = /^[0-9]+$/.test(text) && points <= 0xffffffff;
  return (
    <form
      className="op-event-fields"
      onSubmit={(event) => {
        event.preventDefault();
        if (valid) save({ Points: points });
      }}
    >
      <label>
        {t("operator.scored.points")}
        <input inputMode="numeric" value={text} onChange={(event) => setText(event.target.value)} />
      </label>
      <button type="submit" className="op-button op-button-main" disabled={!valid}>{t("operator.scored.savePoints")}</button>
      <button type="button" className="op-button" onClick={() => save("Refused")}>{t("operator.scored.Refused")}</button>
      <button type="button" className="op-button" onClick={() => save("Void")}>{t("operator.scored.Void")}</button>
    </form>
  );
}

function ReroundEditor({ strikes, save }: { strikes: StrikeLabel[]; save: (basis: ReroundBasis, boards: number | null) => void }) {
  const { t } = useTranslation();
  const [basis, setBasis] = useState("");
  const [boards, setBoards] = useState("");
  return (
    <form
      className="op-event-fields"
      onSubmit={(event) => {
        event.preventDefault();
        if (!basis) return;
        const selection: ReroundBasis = basis === "Hand" || basis === "Foot"
          ? { ChairChoice: basis }
          : { DrawnStrike: Number(basis) };
        save(selection, boards ? Number(boards) : null);
      }}
    >
      <label>
        {t("operator.scored.reroundBasis")}
        <select required value={basis} onChange={(event) => setBasis(event.target.value)}>
          <option value="">{t("operator.events.choose")}</option>
          {strikes.map((strike) => (
            <option key={strike.number} value={strike.number}>
              {strike.name || t("operator.scored.strike", { number: strike.number })}
            </option>
          ))}
          <option value="Hand">{t("operator.scored.hand")}</option>
          <option value="Foot">{t("operator.scored.foot")}</option>
        </select>
      </label>
      <label>
        {t("operator.scored.target")}
        <input type="number" min={1} max={255} value={boards} onChange={(event) => setBoards(event.target.value)} />
      </label>
      <button type="submit" className="op-button op-button-main" disabled={!basis}>{t("operator.scored.startReround")}</button>
    </form>
  );
}

function StrikeTable({ round, edit, busy }: { round: ScoredRound; edit: (cell: StrikeCell) => void; busy: boolean }) {
  const { t } = useTranslation();
  return (
    <table className="op-event-table op-strikes">
      <caption>
        {round.contestedPlace === null
          ? t("operator.scored.main")
          : t("operator.scored.round", { round: round.roundNo, place: round.contestedPlace })}
      </caption>
      <thead>
        <tr>
          <th scope="col">{t("operator.scored.entrant")}</th>
          {round.strikeLabels.map((label) => (
            <th key={label.number} scope="col">{label.name || t("operator.scored.strike", { number: label.number })}</th>
          ))}
        </tr>
      </thead>
      <tbody>
        {round.entries.map((entry) => (
          <tr key={entry.entrant}>
            <th scope="row">{entry.name}</th>
            {entry.strikes.map((result, index) => {
              const label = round.strikeLabels[index];
              const strikeNo = index + 1;
              const text = result === null
                ? t("operator.events.empty")
                : typeof result === "object" ? result.Points : t(`operator.scored.${result}`);
              return (
                <td key={strikeNo}>
                  <button
                    type="button"
                    className="op-button op-strike"
                    disabled={busy || entry.withdrawn}
                    aria-label={t("operator.scored.cell", { name: entry.name, number: label.number })}
                    onClick={() => edit({ roundNo: round.roundNo, strikeNo, label, entrant: entry.entrant, name: entry.name, result })}
                  >
                    {text}
                  </button>
                </td>
              );
            })}
          </tr>
        ))}
      </tbody>
    </table>
  );
}

export function ScoredPanel({
  scored, division, commands,
}: {
  scored: ScoredView;
  division: DivisionId;
  commands: Commands;
}) {
  const { t } = useTranslation();
  const [cell, setCell] = useState<StrikeCell | null>(null);
  const [place, setPlace] = useState<number | null>(null);
  const close = () => {
    setCell(null);
    setPlace(null);
    commands.dialogClosed();
  };
  const submit = (cmd: MatCommand) => {
    if (!commands.ready()) return;
    close();
    void commands.run(cmd);
  };
  const cancel = [{ label: t("operator.events.close"), onClick: close }];
  return (
    <section className="op-scored" aria-label={t("operator.scored.title")}>
      <div className="op-event-actions">
        <button
          type="button"
          className="op-button op-button-main"
          disabled={commands.busy}
          onClick={() => { if (commands.ready()) void commands.run({ ShowLeaders: { division } }); }}
        >
          {t("operator.scored.leaders")}
        </button>
        {scored.rerounds.map((p) => (
          <button type="button" className="op-button" key={p} onClick={() => setPlace(p)} disabled={commands.busy}>
            {t("operator.scored.reround", { place: p })}
          </button>
        ))}
      </div>
      {scored.rounds.map((round) => (
        <StrikeTable key={round.roundNo} round={round} edit={setCell} busy={commands.busy} />
      ))}
      {cell && (
        <Dialog
          title={t("operator.scored.cell", { name: cell.name, number: cell.label.number })}
          onClose={close}
          actions={cancel}
          focusInput
        >
          <StrikeEditor
            cell={cell}
            save={(result) => submit({
              SetStrike: { division, entrant: cell.entrant, round_no: cell.roundNo, strike_no: cell.strikeNo, result },
            })}
          />
        </Dialog>
      )}
      {place !== null && (
        <Dialog title={t("operator.scored.reround", { place })} onClose={close} actions={cancel}>
          <ReroundEditor
            strikes={scored.rounds[0]?.strikeLabels ?? []}
            save={(basis, target_boards) => submit({ OpenReround: { division, contested_place: place, basis, target_boards } })}
          />
        </Dialog>
      )}
    </section>
  );
}
