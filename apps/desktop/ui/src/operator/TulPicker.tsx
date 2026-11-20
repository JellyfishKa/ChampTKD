import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { TulPick } from "../lib/view";
import type { Commands } from "./BoutPanel";
import { Dialog } from "./Dialog";

function TulChoice({ pick, commands }: { pick: TulPick; commands: Commands }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [manual, setManual] = useState("");
  const title = pick.tieBreak ? t("operator.tul.extra") : t("operator.tul.choose", { pass: pick.passNo });
  const current = pick.preview ?? pick.chosen ?? pick.available[0];
  const remaining = pick.available.filter((name) => name !== current);
  const status = pick.preview ? "preview" : pick.chosen ? "picked" : current ? "pending" : "exhausted";
  const close = () => {
    setOpen(false);
    commands.dialogClosed();
  };

  return (
    <>
      <button
        type="button"
        className="op-button op-event-button"
        disabled={commands.busy}
        onClick={() => {
          if (commands.ready()) {
            setManual("");
            setOpen(true);
          }
        }}
      >
        {pick.chosen ? t("operator.tul.chosen", { title, name: pick.chosen }) : title}
      </button>
      {open && (
        <Dialog title={title} onClose={close} actions={[{ label: t("operator.events.close"), onClick: close }]}>
          <div className="op-tul-reel" aria-live="polite">
            <small>{t(`operator.tul.${status}`)}</small>
            {remaining.slice(0, 2).map((name) => <span key={name}>{name}</span>)}
            <strong key={current} className={pick.preview || pick.chosen ? "op-tul-land" : undefined}>{current}</strong>
            {remaining.slice(2, 4).map((name) => <span key={name}>{name}</span>)}
          </div>
          <p>{t("operator.tul.redFirst")}</p>
          <button
            type="button"
            className="op-button op-button-main"
            disabled={commands.busy || pick.available.length === 0}
            onClick={() => {
              if (!commands.ready()) return;
              const [seed] = crypto.getRandomValues(new Uint32Array(1));
              void commands.run({ PreviewTulDraw: { pass_no: pick.passNo, seed } });
            }}
          >
            {t("operator.tul.draw")}
          </button>
          {pick.preview && (
            <button type="button" className="op-button" disabled={commands.busy} onClick={async () => {
              if (commands.ready() && await commands.run({ ConfirmTulDraw: { pass_no: pick.passNo } })) close();
            }}>
              {t("operator.tul.announce", { name: pick.preview })}
            </button>
          )}
          <div className="op-event-fields">
            <label>
              {t("operator.tul.manual")}
              <select
                value={manual}
                disabled={pick.available.length === 0}
                onChange={(event) => setManual(event.target.value)}
              >
                <option value="">{t("operator.events.choose")}</option>
                {pick.available.map((name) => <option key={name}>{name}</option>)}
              </select>
            </label>
            <button
              type="button"
              className="op-button"
              disabled={commands.busy || !pick.available.includes(manual)}
              onClick={() => {
                if (!commands.ready()) return;
                close();
                void commands.run({ ChooseTul: { pass_no: pick.passNo, tul: manual, selection: "Manual" } });
              }}
            >
              {t("operator.tul.use")}
            </button>
          </div>
        </Dialog>
      )}
    </>
  );
}

export function TulPicker({ picks, commands }: { picks: TulPick[]; commands: Commands }) {
  return (
    <div className="op-event-actions">
      {picks.map((pick) => <TulChoice key={pick.passNo} pick={pick} commands={commands} />)}
    </div>
  );
}
