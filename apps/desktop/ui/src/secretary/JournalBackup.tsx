import { useTranslation } from "react-i18next";
import type { SecretaryJournalReport } from "../api";

export function JournalBackup({ busy, report, backupMissing, onImport, onBackup }: {
  busy: boolean;
  report: SecretaryJournalReport | null;
  backupMissing: number | null;
  onImport: () => void;
  onBackup: () => void;
}) {
  const { t } = useTranslation();
  return (
    <details className="secretary-panel secretary-lan">
      <summary>{t("secretary.journals.title")}</summary>
      <section className="secretary-journal-transfer">
        <div className="secretary-journal-content">
          <p>{t("secretary.journals.instructions")}</p>
          <div className="secretary-actions">
            <button type="button" className="secretary-button secretary-primary" disabled={busy} onClick={onImport}>
              {t("secretary.journals.import")}
            </button>
            <button type="button" className="secretary-button" disabled={busy} onClick={onBackup}>
              {t("secretary.backup")}
            </button>
          </div>
          <div className="secretary-journal-backup-status" aria-live="polite" aria-atomic="true">
            {backupMissing !== null && <p className={backupMissing === 0 ? "backup-complete" : "backup-incomplete"}>
              {backupMissing === 0 ? t("secretary.backupSaved")
                : t("secretary.backupMissingJournals", { missing: backupMissing })}
            </p>}
          </div>
          <div aria-live="polite" aria-atomic="true">
            {report && <>
              <dl className="secretary-journal-report">
                <div><dt>{t("secretary.journals.imported")}</dt><dd>{report.imported}</dd></div>
                <div><dt>{t("secretary.journals.alreadyPresent")}</dt><dd>{report.alreadyPresent}</dd></div>
                <div><dt>{t("secretary.journals.missing")}</dt><dd>{report.missing}</dd></div>
                <div><dt>{t("secretary.journals.conflicts")}</dt><dd>{report.conflicts}</dd></div>
                <div><dt>{t("secretary.journals.invalid")}</dt><dd>{report.invalid}</dd></div>
              </dl>
              {(report.conflicts > 0 || report.invalid > 0) &&
                <p className="secretary-journal-warning">{t("secretary.journals.review")}</p>}
            </>}
          </div>
          {report && report.issues.length > 0 && <details className="secretary-journal-issues">
            <summary>{t("secretary.journals.issueFiles")}</summary>
            <ul>
              {report.issues.map(({ division, file, kind }) => <li key={`${division}/${file}`}>
                {t(`secretary.journals.issue.${kind}`)} <code>{division}/{file}</code>
              </li>)}
            </ul>
            {report.issues.length < report.conflicts + report.invalid &&
              <p>{t("secretary.journals.moreIssues")}</p>}
          </details>}
        </div>
        <img className="secretary-journal-art" src="/journal-transfer.webp" width={480} height={320}
          alt="" loading="lazy" decoding="async" />
      </section>
    </details>
  );
}
