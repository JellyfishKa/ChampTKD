import { useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import {
  decideSecretaryProtest, exportSecretaryProtests, fileSecretaryProtest, loadSecretaryProtests, previewSecretaryProtest,
  type SecretaryProtest, type SecretaryProtestCandidate, type SecretaryProtestDecision, type SecretaryProtestImpact,
  type SecretaryProtestsView,
} from "../api";
import { Dialog } from "../operator/Dialog";

const protestErrors = new Set([
  "secretary.protestUnavailable", "secretary.protestInvalid", "secretary.protestDuplicate",
  "secretary.protestShared", "secretary.protestActive", "secretary.protestChanged",
  "secretary.protestConfirm", "secretary.protestFailed",
  "secretary.protestExportFailed", "secretary.protestExportExists", "secretary.errors.reportOfficialsRequired",
  "secretary.errors.workbookExtension",
]);

function candidateKey(candidate: SecretaryProtestCandidate): string {
  return `${candidate.divisionId}/${JSON.stringify(candidate.bout)}`;
}

export function Protests({ onBracketChanged }: { onBracketChanged?: () => void }) {
  const { t, i18n } = useTranslation();
  const [view, setView] = useState<SecretaryProtestsView | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [candidateId, setCandidateId] = useState("");
  const [coach, setCoach] = useState("");
  const [club, setClub] = useState("");
  const [content, setContent] = useState("");
  const [ruling, setRuling] = useState<SecretaryProtest | null>(null);
  const [decision, setDecision] = useState<SecretaryProtestDecision>("rejected");
  const [decidedBy, setDecidedBy] = useState("");
  const [reason, setReason] = useState("");
  const [confirm, setConfirm] = useState(false);
  const [impact, setImpact] = useState<SecretaryProtestImpact | null>(null);
  const [reload, setReload] = useState(0);
  const time = (value: number) => new Intl.DateTimeFormat(i18n.language, {
    dateStyle: "short", timeStyle: "short",
  }).format(new Date(value));

  useEffect(() => {
    let active = true;
    loadSecretaryProtests().then((next) => {
      if (active) setView(next);
    }, (failure: unknown) => {
      if (active) setError(protestError(failure));
    }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [reload]);

  function protestError(failure: unknown): string {
    return typeof failure === "string" && protestErrors.has(failure) ? failure : "secretary.protestFailed";
  }

  function candidateLabel(candidate: SecretaryProtestCandidate): string {
    return t("secretary.protests.candidate", { ...candidate, number: candidate.number });
  }

  const candidates = (view?.candidates ?? []).filter((candidate) =>
    candidateLabel(candidate).toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()));
  const selected = candidates.find((candidate) => candidateKey(candidate) === candidateId);
  const newWinner = impact?.winner ? ruling?.athletes[impact.winner === "Red" ? 0 : 1] : undefined;

  async function exportLog() {
    if (busy || !view) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      if (await exportSecretaryProtests(view.workspace)) setNotice("secretary.protests.exported");
    } catch (failure) {
      setError(protestError(failure));
    } finally { setBusy(false); }
  }

  async function register(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy || !selected || !view || !coach.trim() || !club.trim() || !content.trim()) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      setView(await fileSecretaryProtest({
        workspace: view.workspace, divisionId: selected.divisionId, bout: selected.bout, coach, club, content,
      }));
      setCandidateId("");
      setQuery("");
      setCoach("");
      setClub("");
      setContent("");
      setNotice("secretary.protests.filed");
    } catch (failure) {
      setError(protestError(failure));
    } finally { setBusy(false); }
  }

  function startRuling(protest: SecretaryProtest) {
    setRuling(protest);
    setConfirm(false);
    setImpact(null);
    setDecision("rejected");
    setDecidedBy("");
    setReason("");
    setError(null);
  }

  async function reviewRuling() {
    if (busy || !view || !ruling) return;
    setError(null);
    if (decision === "rejected") {
      setConfirm(true);
      return;
    }
    setBusy(true);
    try {
      setImpact(await previewSecretaryProtest({ workspace: view.workspace, id: ruling.id, decision }));
      setConfirm(true);
    } catch (failure) {
      setError(protestError(failure));
    } finally { setBusy(false); }
  }

  async function applyRuling() {
    if (busy || !ruling || !view || !confirm || (decision !== "rejected" && !impact)) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      setView(await decideSecretaryProtest({
        workspace: view.workspace, id: ruling.id, decision, decidedBy, reason, confirmed: true,
        ...(impact ? { expectedImpact: impact } : {}),
      }));
      setRuling(null);
      setNotice("secretary.protests.decided");
      if (decision !== "rejected") onBracketChanged?.();
    } catch (failure) {
      setError(protestError(failure));
    } finally {
      setConfirm(false);
      setImpact(null);
      setBusy(false);
    }
  }

  return (
    <section className="secretary-panel" aria-labelledby="secretary-protest-heading" aria-busy={loading || busy}>
      <div className="secretary-panel-header">
        <h2 id="secretary-protest-heading">{t("secretary.protests.title")}</h2>
        {view && <button type="button" className="secretary-button" disabled={busy || loading}
          onClick={() => void exportLog()}>{t("secretary.protests.export")}</button>}
        <button type="button" className="secretary-button" disabled={busy || loading} onClick={() => {
          setError(null); setLoading(true); setReload((value) => value + 1);
        }}>{t("secretary.protests.refresh")}</button>
      </div>
      {loading && <p>{t("home.loading")}</p>}
      {error && !ruling && <p role="alert" className="secretary-error">{t(error)}</p>}
      <div aria-live="polite">{notice && <p className="secretary-notice">{t(notice)}</p>}</div>
      {view && <>
        <form className="secretary-form secretary-protest-form" onSubmit={(event) => void register(event)}>
          <h3>{t("secretary.protests.register")}</h3>
          {view.candidates.length ? <>
            <label>{t("secretary.protests.search")}
              <input type="search" value={query} disabled={busy} onChange={(event) => { setQuery(event.target.value); setCandidateId(""); }} />
            </label>
            <label>{t("secretary.protests.bout")}
              <select required disabled={busy || !candidates.length} value={candidateId} onChange={(event) => setCandidateId(event.target.value)}>
                <option value="">{t(candidates.length ? "secretary.protests.selectBout" : "secretary.protests.noMatches")}</option>
                {candidates.map((candidate) => <option key={candidateKey(candidate)} value={candidateKey(candidate)}>{candidateLabel(candidate)}</option>)}
              </select>
            </label>
            <div className="secretary-form-row">
              <label>{t("secretary.protests.coach")}<input required maxLength={160} disabled={busy} value={coach} onChange={(event) => setCoach(event.target.value)} /></label>
              <label>{t("secretary.protests.club")}<input required maxLength={160} disabled={busy} value={club} onChange={(event) => setClub(event.target.value)} /></label>
            </div>
            <label>{t("secretary.protests.content")}<textarea required maxLength={3000} rows={3} disabled={busy} value={content} onChange={(event) => setContent(event.target.value)} /></label>
            <div><button type="submit" className="secretary-button secretary-primary" disabled={busy || !selected || !coach.trim() || !club.trim() || !content.trim()}>{t("secretary.protests.file")}</button></div>
          </> : <p>{t("secretary.protests.noCandidates")}</p>}
        </form>
        <h3>{t("secretary.protests.log")}</h3>
        {view.protests.length ? <ul className="secretary-protest-list">
          {view.protests.map((protest) => <li key={protest.id}>
            <div className="secretary-panel-header">
              <strong>{protest.category} · {t("secretary.protests.boutNumber", { number: protest.boutNumber ?? "—" })}</strong>
              <span className="secretary-protest-state">{t(`secretary.protests.decision.${protest.ruling?.decision ?? "pending"}`)}</span>
            </div>
            <p>{protest.coach} · {protest.club} · <time>{time(protest.filedAt)}</time></p>
            {protest.athletes.length > 0 && <p>{protest.athletes.join(" / ")}</p>}
            <p className="secretary-protest-text">{protest.content}</p>
            {protest.ruling
              ? <p>{protest.ruling.decidedBy} · <time>{time(protest.ruling.decidedAt)}</time>{protest.ruling.reason && <> · {protest.ruling.reason}</>}
                  {protest.ruling.reverted > 0 && <> · {t("secretary.protests.reverted", { number: protest.ruling.reverted })}</>}</p>
              : <button type="button" className="secretary-button" disabled={busy} onClick={() => startRuling(protest)}>{t("secretary.protests.rule")}</button>}
          </li>)}
        </ul> : <p>{t("secretary.protests.noProtests")}</p>}
      </>}
      {ruling && <Dialog title={t("secretary.protests.rule")} onClose={() => { if (!busy) setRuling(null); }} actions={[
        { label: t("secretary.protests.cancel"), disabled: busy, onClick: () => setRuling(null) },
        { label: t(confirm ? "secretary.protests.apply" : "secretary.protests.next"), tone: confirm && decision !== "rejected" ? "danger" : "main",
          disabled: busy || !decidedBy.trim() || !reason.trim(),
          onClick: () => { if (confirm) void applyRuling(); else void reviewRuling(); } },
      ]}>
        <div className="secretary-form secretary-protest-ruling">
          <strong>{ruling.category} · {t("secretary.protests.boutNumber", { number: ruling.boutNumber ?? "—" })}</strong>
          {error && <p role="alert" className="secretary-error">{t(error)}</p>}
          {confirm ? <>
            <p>{t(`secretary.protests.decision.${decision}`)} · {decidedBy}</p>
            {decision === "rejected" ? <p>{t("secretary.protests.keepResult")}</p> : impact && <>
              <p>{t("secretary.protests.affectedBouts", { numbers: impact.affectedBouts.join(", ") })}</p>
              {newWinner && <p>{t("secretary.protests.newWinner", { name: newWinner })}</p>}
            </>}
            <button type="button" className="secretary-button" disabled={busy} onClick={() => {
              setConfirm(false); setImpact(null);
            }}>{t("secretary.protests.editRuling")}</button>
          </> : <>
            {!ruling.canChangeResult && <p>{t("secretary.protests.rulingLimited")}</p>}
            <label>{t("secretary.protests.ruling")}<select disabled={busy} value={decision} onChange={(event) => setDecision(event.target.value as SecretaryProtestDecision)}>
              <option value="rejected">{t("secretary.protests.decision.rejected")}</option>
              {ruling.canChangeResult && <>
                <option value="repeatBout">{t("secretary.protests.decision.repeatBout")}</option>
                <option value="awardWinToLoser">{t("secretary.protests.decision.awardWinToLoser")}</option>
              </>}
            </select></label>
            <label>{t("secretary.protests.decidedBy")}<input required maxLength={160} disabled={busy} value={decidedBy} onChange={(event) => setDecidedBy(event.target.value)} /></label>
            <label>{t("secretary.protests.reason")}<textarea required rows={3} maxLength={3000} disabled={busy} value={reason} onChange={(event) => setReason(event.target.value)} /></label>
          </>}
        </div>
      </Dialog>}
    </section>
  );
}
