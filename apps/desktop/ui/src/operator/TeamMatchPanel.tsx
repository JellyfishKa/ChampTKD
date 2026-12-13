import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { MatCommand, Side, TeamFighter, TeamMatchView } from "../lib/view";
import type { Commands } from "./BoutPanel";
import { Dialog } from "./Dialog";

function MatchSetup({ match, onSubmit }: { match: TeamMatchView; onSubmit: (cmd: MatCommand) => void }) {
  const { t } = useTranslation();
  const [coin, setCoin] = useState<Side | "">("");
  const [firstOut, setFirstOut] = useState<Side | "">("");
  const [red, setRed] = useState(match.redAbsent);
  const [blue, setBlue] = useState(match.blueAbsent);
  const sideField = (label: string, value: Side | "", set: (side: Side | "") => void) => (
    <label>
      {label}
      <select value={value} onChange={(event) => set(event.target.value as Side | "")}>
        <option value="">{t("operator.events.choose")}</option>
        <option value="Red">{t("operator.bout.timers.Red")}</option>
        <option value="Blue">{t("operator.bout.timers.Blue")}</option>
      </select>
    </label>
  );
  const absenceField = (label: string, count: number, set: (count: number) => void) => (
    <label>
      {label}
      <select value={count} onChange={(event) => set(Number(event.target.value))}>
        {[0, 1, 2].map((n) => <option key={n}>{n}</option>)}
      </select>
    </label>
  );
  return (
    <form
      className="op-event-fields"
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit({
          StartTeamMatch: {
            coin_winner: coin || null, first_out: firstOut || null,
            red_absent: red, blue_absent: blue, absent_penalty: match.absentPenalty,
          },
        });
      }}
    >
      {sideField(t("operator.team.coin"), coin, setCoin)}
      {sideField(t("operator.team.first"), firstOut, setFirstOut)}
      {absenceField(t("operator.team.redAbsent"), red, setRed)}
      {absenceField(t("operator.team.blueAbsent"), blue, setBlue)}
      <p>{t("operator.team.repeat", { points: match.absentPenalty })}</p>
      <button type="submit" className="op-button op-button-main">{t("operator.team.save")}</button>
    </form>
  );
}

function fighterName(roster: TeamFighter[], id: number) {
  const fighter = roster.find((person) => person.id === id);
  if (!fighter) return `#${id}`;
  return roster.some((person) => person.id !== id && person.name === fighter.name)
    ? `${fighter.name} #${id}` : fighter.name;
}

function RegularFighters({ match, fight, onSubmit }: {
  match: TeamMatchView;
  fight: number;
  onSubmit: (cmd: MatCommand) => void;
}) {
  const { t } = useTranslation();
  const { redRoster = [], blueRoster = [], lineup = [] } = match;
  const current = lineup.find((pair) => pair.fight === fight);
  const [red, setRed] = useState(current?.red);
  const [blue, setBlue] = useState(current?.blue);
  const valid = redRoster.some((person) => person.id === red) && blueRoster.some((person) => person.id === blue);
  const options = (side: "red" | "blue", roster: TeamFighter[]) => roster.map(({ id }) => {
    const others = lineup.filter((pair) => pair.fight !== fight && pair[side] === id).map((pair) => pair.fight);
    return (
      <option key={id} value={id}>
        {fighterName(roster, id)}
        {others.length > 0 && ` · ${t("operator.team.otherFights", { numbers: others.join(", ") })}`}
      </option>
    );
  });
  return (
    <form className="op-event-fields op-team-form" onSubmit={(event) => {
      event.preventDefault();
      if (valid && red !== undefined && blue !== undefined) onSubmit({ TeamBoutFighters: { fight, red, blue } });
    }}>
      <label>
        {t("operator.team.redFighter")}
        <select required value={red ?? ""} onChange={(event) => setRed(Number(event.target.value))}>
          <option value="" disabled>{t("operator.events.choose")}</option>
          {options("red", redRoster)}
        </select>
      </label>
      <label>
        {t("operator.team.blueFighter")}
        <select required value={blue ?? ""} onChange={(event) => setBlue(Number(event.target.value))}>
          <option value="" disabled>{t("operator.events.choose")}</option>
          {options("blue", blueRoster)}
        </select>
      </label>
      <button type="submit" className="op-button op-button-main" disabled={!valid}>
        {t("operator.team.saveFighters")}
      </button>
    </form>
  );
}

function ExtraFighters({ match, onSubmit }: { match: TeamMatchView; onSubmit: (cmd: MatCommand) => void }) {
  const { t } = useTranslation();
  const [red, setRed] = useState(match.extraFighters?.[0] ?? "");
  const [blue, setBlue] = useState(match.extraFighters?.[1] ?? "");
  return (
    <form
      className="op-event-fields"
      onSubmit={(event) => {
        event.preventDefault();
        if (red && blue) onSubmit({ ExtraBoutFighters: { red, blue } });
      }}
    >
      <label>
        {t("operator.team.redFighter")}
        <select required value={red} onChange={(event) => setRed(event.target.value)}>
          <option value="">{t("operator.events.choose")}</option>
          {match.redFighters.map((name, index) => <option key={`${index}:${name}`} value={name}>{name}</option>)}
        </select>
      </label>
      <label>
        {t("operator.team.blueFighter")}
        <select required value={blue} onChange={(event) => setBlue(event.target.value)}>
          <option value="">{t("operator.events.choose")}</option>
          {match.blueFighters.map((name, index) => <option key={`${index}:${name}`} value={name}>{name}</option>)}
        </select>
      </label>
      <button type="submit" className="op-button op-button-main" disabled={!red || !blue}>
        {t("operator.team.saveFighters")}
      </button>
    </form>
  );
}

export function TeamMatchPanel({
  match, onBoard, commands,
}: {
  match: TeamMatchView;
  onBoard: boolean;
  commands: Commands;
}) {
  const { t } = useTranslation();
  const [dialog, setDialog] = useState<"setup" | "extra" | number | null>(null);
  const formHostRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!dialog) return;
    const host = formHostRef.current;
    if (!host) return;
    const submitButton = host.querySelector<HTMLButtonElement>('button[type="submit"]:not(:disabled)');
    const firstSelect = host.querySelector<HTMLSelectElement>('select:not(:disabled)');
    (submitButton ?? firstSelect)?.focus();
  }, [dialog]);
  const close = () => {
    setFailed(false);
    setDialog(null);
    commands.dialogClosed();
  };
  const [failed, setFailed] = useState(false);
  const submit = (cmd: MatCommand) => {
    if (commands.busy) return;
    setFailed(false);
    void commands.run(cmd).then((saved) => {
      if (saved === false) setFailed(true);
      else close();
    });
  };
  const fights = Array.from({ length: match.regularFights + Number(match.extraDue) }, (_, index) => index + 1);
  const results = [...match.fights].reverse();
  const { redRoster = [], blueRoster = [], lineup = [] } = match;
  const canChoose = onBoard && redRoster.length > 0 && blueRoster.length > 0;
  const showPairs = canChoose || lineup.length > 0 || !!match.extraFighters;
  return (
    <section className="op-team-panel" aria-label={t("operator.team.title")}>
      <div className="op-team-head">
        <strong>{t("operator.team.title")}</strong>
        <span className="op-team-tally">{t("operator.team.tally", { ...match.tally })}</span>
      </div>
      {(match.redAbsent > 0 || match.blueAbsent > 0) && (
        <p>{t("operator.team.absence", { red: match.redAbsent, blue: match.blueAbsent, points: match.absentPenalty })}</p>
      )}
      {onBoard && !canChoose && match.redRoster && match.blueRoster && <p>{t("operator.team.noRoster")}</p>}
      <table className="op-event-table">
        <thead><tr>
          <th>{t("operator.team.fight")}</th>
          {showPairs && <th>{t("operator.team.pair")}</th>}
          <th>{t("operator.team.votes")}</th>
        </tr></thead>
        <tbody>
          {fights.map((fight) => {
            const result = results.find((line) => line.fight === fight);
            const pair = lineup.find((line) => line.fight === fight);
            const names = fight > match.regularFights ? match.extraFighters?.join(" / ")
              : pair && `${fighterName(redRoster, pair.red)} / ${fighterName(blueRoster, pair.blue)}`;
            return (
              <tr key={fight}>
                <th scope="row">{fight > match.regularFights ? t("operator.team.extra") : fight}</th>
                {showPairs && (
                  <td className="op-team-pair">
                    {canChoose && fight <= match.regularFights ? (
                      <button type="button" className="op-button op-event-button" disabled={commands.busy}
                        aria-label={`${t("operator.team.pairTitle", { fight })} · ${names ?? t("operator.team.selectPair")}`}
                        onClick={() => setDialog(fight)}>
                        {names ?? t("operator.team.selectPair")}
                      </button>
                    ) : names ?? t("operator.events.empty")}
                  </td>
                )}
                <td>{result ? t("operator.team.votesLine", { ...result.votes }) : t("operator.events.empty")}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {!onBoard && !match.started && (
        <button type="button" className="op-button op-event-button" disabled={commands.busy} onClick={() => setDialog("setup")}>
          {t("operator.team.setup")}
        </button>
      )}
      {onBoard && match.extraDue && (
        <button type="button" className="op-button op-event-button" disabled={commands.busy} onClick={() => setDialog("extra")}>
          {match.extraFighters?.join(" · ") || t("operator.team.fighters")}
        </button>
      )}
      {dialog && (typeof dialog !== "number" || canChoose) && (
        <Dialog
          title={typeof dialog === "number" ? t("operator.team.pairTitle", { fight: dialog })
            : t(dialog === "setup" ? "operator.team.setup" : "operator.team.fighters")}
          onClose={close}
          actions={[{ label: t("operator.events.close"), onClick: close, hotkey: "Esc" }]}
        >
          {failed && <p role="alert">{t("operator.failed")}</p>}
          <div ref={formHostRef}>
            <fieldset disabled={commands.busy} style={{ border: 0, padding: 0, minWidth: 0 }}>
              {typeof dialog === "number" && <RegularFighters fight={dialog} match={match} onSubmit={submit} />}
              {dialog === "setup" && <MatchSetup match={match} onSubmit={submit} />}
              {dialog === "extra" && <ExtraFighters match={match} onSubmit={submit} />}
            </fieldset>
          </div>
        </Dialog>
      )}
    </section>
  );
}
