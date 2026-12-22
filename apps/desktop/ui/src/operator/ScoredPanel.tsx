import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { DivisionId, EntrantLine, MatCommand, ReroundBasis, ScoredRound, ScoredView, StrikeLabel, StrikeResult } from "../lib/view";
import type { Commands } from "./BoutPanel";
import { Dialog } from "./Dialog";
import { PowerPrintButton } from "../print/PowerPrint";
import { EntrantCard } from "./Bracket";

interface StrikeCell {
  roundNo: number;
  strikeNo: number;
  title: string;
  entrant: number;
  result: StrikeResult | null;
  revision: number;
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

function ReroundEditor({ strikes, powerMeter, save }: {
  strikes: StrikeLabel[];
  powerMeter?: boolean;
  save: (basis: ReroundBasis, boards: number | null) => void;
}) {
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
        {t(powerMeter ? "operator.scored.reroundStrike" : "operator.scored.reroundBasis")}
        <select required value={basis} onChange={(event) => setBasis(event.target.value)}>
          <option value="">{t("operator.events.choose")}</option>
          {strikes.map((strike) => (
            <option key={strike.number} value={strike.number}>
              {strike.name || t("operator.scored.strike", { number: strike.number })}
            </option>
          ))}
          {!powerMeter && <>
            <option value="Hand">{t("operator.scored.hand")}</option>
            <option value="Foot">{t("operator.scored.foot")}</option>
          </>}
        </select>
      </label>
      {!powerMeter && (
        <label>
          {t("operator.scored.target")}
          <input type="number" min={1} max={255} value={boards} onChange={(event) => setBoards(event.target.value)} />
        </label>
      )}
      <button type="submit" className="op-button op-button-main" disabled={!basis}>{t("operator.scored.startReround")}</button>
    </form>
  );
}

function StrikeTable({ round, edit, busy, showPerson }: { round: ScoredRound; edit: (cell: StrikeCell) => void; busy: boolean; showPerson: (person: EntrantLine) => void }) {
  const { t } = useTranslation();
  const limb = round.basis && "ChairChoice" in round.basis ? round.basis.ChairChoice : null;
  const choice = limb && t(limb === "Hand" ? "operator.scored.hand" : "operator.scored.foot");
  const place = round.contestedPlace;
  const strikeName = (label: StrikeLabel) => choice || label.name || t("operator.scored.strike", { number: label.number });
  return (
    <table className="op-event-table op-strikes">
      <caption>
        {place === null
          ? t("operator.scored.main")
          : t("operator.scored.round", { round: round.roundNo, place })}
        {round.targetBoards != null && <small>{t("operator.scored.boards", { count: round.targetBoards })}</small>}
      </caption>
      <thead>
        <tr>
          <th scope="col">{t("operator.scored.entrant")}</th>
          {round.strikeLabels.map((label) => (
            <th key={label.number} scope="col">
              {strikeName(label)}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {round.entries.map((entry) => (
          <tr key={entry.entrant}>
            <th scope="row">
              <button type="button" className="op-button" onClick={() => showPerson(entry.details ?? { name: entry.name, club: "", number: null, team: false })}>
                {entry.name}
              </button>
            </th>
            {entry.strikes.map((result, index) => {
              const label = round.strikeLabels[index];
              const strikeNo = index + 1;
              const title = place !== null
                ? t("operator.scored.reroundCell", {
                    name: entry.name, round: round.roundNo, place, strike: strikeName(label),
                  })
                : t("operator.scored.cell", { name: entry.name, number: label.number });
              const text = result === null
                ? t("operator.events.empty")
                : typeof result === "object" ? result.Points : t(`operator.scored.${result}`);
              return (
                <td key={strikeNo}>
                  <button
                    type="button"
                    className="op-button op-strike"
                    disabled={busy || entry.withdrawn}
                    aria-label={title}
                    onClick={() => edit({
                      roundNo: round.roundNo,
                      strikeNo,
                      title,
                      entrant: entry.entrant,
                      result,
                      revision: entry.revisions?.[index] ?? 0,
                    })}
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

function TopPlaces({ rows }: { rows: ScoredView["rows"] }) {
  const { t } = useTranslation();
  const ranked = rows.filter(({ rank }) => rank !== null && rank <= 3);
  const sharedBronze = ranked[3]?.rank === 3 && !ranked[3].inReround;
  const leaders = ranked.slice(0, sharedBronze ? 4 : 3);
  return (
    <section className="op-scored-leaders" aria-label={t("operator.scored.topPlaces")}>
      <h3>{t("operator.scored.topPlaces")}</h3>
      {leaders.length > 0 ? (
        <table className="op-event-table">
          <thead>
            <tr>
              <th scope="col">{t("operator.scored.place")}</th>
              <th scope="col">{t("operator.scored.entrant")}</th>
              <th scope="col">{t("operator.scored.points")}</th>
            </tr>
          </thead>
          <tbody>
            {leaders.map((row, index) => (
              <tr key={index}>
                <td>{row.rank}</td>
                <th scope="row">
                  {row.name}
                  {row.inReround && <small>{t("operator.scored.reroundPending")}</small>}
                </th>
                <td>{row.total}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : <p>{t("operator.scored.noScores")}</p>}
    </section>
  );
}

export function ScoredPanel({
  scored, division, label, commands,
}: {
  scored: ScoredView;
  division: DivisionId;
  label: string;
  commands: Commands;
}) {
  const { t } = useTranslation();
  const [cell, setCell] = useState<StrikeCell | null>(null);
  const [place, setPlace] = useState<number | null>(null);
  const [person, setPerson] = useState<EntrantLine | null>(null);
  const close = () => {
    setFailed(false);
    setCell(null);
    setPlace(null);
    setPerson(null);
    commands.dialogClosed();
  };
  const [failed, setFailed] = useState(false);
  const submit = (cmd: MatCommand) => {
    if (!commands.ready()) return;
    setFailed(false);
    void commands.run(cmd).then((saved) => {
      if (saved === false) setFailed(true);
      else close();
    });
  };
  const cancel = [{ label: t("operator.events.close"), onClick: close }];
  const command = (cmd: MatCommand) => {
    if (commands.ready()) void commands.run(cmd);
  };
  const mainStrikes = scored.rounds[0]?.strikeLabels ?? [];
  const isPendingReround = (round: ScoredRound) => round.contestedPlace !== null
    && round.entries.some((entry) => !entry.withdrawn && entry.strikes.includes(null));
  const rounds = [...scored.rounds].sort((a, b) => Number(isPendingReround(b)) - Number(isPendingReround(a)));
  const openReround = (contested_place: number) => {
    if (scored.powerMeter && mainStrikes.length === 1) {
      command({ OpenReround: { division, contested_place, basis: { DrawnStrike: mainStrikes[0].number }, target_boards: null } });
    } else {
      setPlace(contested_place);
    }
  };
  return (
    <section className="op-scored" aria-label={t("operator.scored.title")} tabIndex={0}>
      {scored.powerMeter && <>
        <p className="op-hint">{t("operator.scored.manualPower")}</p>
        <TopPlaces rows={scored.rows} />
      </>}
      <div className="op-event-actions">
        <button
          type="button"
          className="op-button op-button-main"
          disabled={commands.busy}
          onClick={() => command({ ShowLeaders: { division } })}
        >
          {t("operator.scored.leaders")}
        </button>
        <PowerPrintButton label={label} scored={scored} />
        {scored.powerMeter && scored.closed && <span role="status">{t("operator.scored.closed")}</span>}
        {scored.powerMeter && (scored.canClose || scored.closed) && (
          <button
            type="button"
            className={scored.closed ? "op-button" : "op-button op-button-main"}
            disabled={commands.busy}
            onClick={() => command({ SetScoredClosed: { division, closed: !scored.closed } })}
          >
            {t(scored.closed ? "operator.scored.reopen" : "operator.scored.finish")}
          </button>
        )}
        {!scored.closed && scored.rerounds.map((p) => (
          <button type="button" className="op-button" key={p} onClick={() => openReround(p)} disabled={commands.busy}>
            {t("operator.scored.reround", { place: p })}
          </button>
        ))}
      </div>
      {rounds.map((round) => (
        <StrikeTable key={round.roundNo} round={round} edit={setCell} busy={commands.busy || Boolean(scored.closed)} showPerson={setPerson} />
      ))}
      {cell && (
        <Dialog
          title={cell.title}
          onClose={close}
          actions={cancel}
          focusInput
        >
          {failed && <p role="alert">{t("operator.failed")}</p>}
          <fieldset disabled={commands.busy} style={{ border: 0, padding: 0 }}><StrikeEditor
            cell={cell}
            save={(result) => submit({
              SetStrike: {
                division,
                entrant: cell.entrant,
                round_no: cell.roundNo,
                strike_no: cell.strikeNo,
                result,
                expected_revision: cell.revision,
              },
            })}
          /></fieldset>
        </Dialog>
      )}
      {place !== null && (
        <Dialog title={t("operator.scored.reround", { place })} onClose={close} actions={cancel}>
          {failed && <p role="alert">{t("operator.failed")}</p>}
          <fieldset disabled={commands.busy} style={{ border: 0, padding: 0 }}><ReroundEditor
            strikes={mainStrikes}
            powerMeter={scored.powerMeter}
            save={(basis, target_boards) => submit({ OpenReround: { division, contested_place: place, basis, target_boards } })}
          /></fieldset>
        </Dialog>
      )}
      {person && (
        <Dialog title={person.name} onClose={close} actions={cancel}>
          <EntrantCard side={null} person={person} winner={null} full />
        </Dialog>
      )}
    </section>
  );
}
