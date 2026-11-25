import { useTranslation } from "react-i18next";

export function PrintSignatures() {
  const { t } = useTranslation();
  return (
    <footer className="pr-signatures">
      {(["chiefJudge", "chiefSecretary"] as const).map((role) => (
        <div key={role} className="pr-signature">
          <strong>{t(`print.signatures.${role}`)}</strong>
          <span className="pr-signature-line">{t("print.signatures.caption")}</span>
        </div>
      ))}
    </footer>
  );
}
