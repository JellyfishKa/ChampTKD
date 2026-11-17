import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryAthlete, SecretaryTeam } from "../api";

export function Teams({ athletes, teams, busy, worldCup, regionalQuota, onRulesChange, onChange }: {
  athletes: SecretaryAthlete[];
  teams: SecretaryTeam[];
  busy: boolean;
  worldCup: boolean;
  regionalQuota: boolean;
  onRulesChange: (worldCup: boolean, regionalQuota: boolean) => void;
  onChange: (teams: SecretaryTeam[]) => void;
}) {
  const { t } = useTranslation();
  const [name, setName] = useState("");
  const [discipline, setDiscipline] = useState<SecretaryTeam["discipline"]>("sparring");
  const [memberIds, setMemberIds] = useState<number[]>([]);
  const maximum = discipline === "traditional" ? 2 : 6;
  const minimum = discipline === "traditional" ? 2 : discipline === "sparring" && worldCup ? 3 : 5;

  return (
    <section className="secretary-day" aria-labelledby="secretary-teams">
      <h3 id="secretary-teams">{t("secretary.teams.title")}</h3>
      <label><input type="checkbox" checked={worldCup} disabled={busy} onChange={(e) => onRulesChange(e.target.checked, regionalQuota)} /> {t("secretary.teams.worldCup")}</label>
      <label><input type="checkbox" checked={regionalQuota} disabled={busy} onChange={(e) => onRulesChange(worldCup, e.target.checked)} /> {t("secretary.teams.regionalQuota")}</label>
      {teams.length > 0 && <ul className="secretary-team-list">{teams.map((team, index) => (
        <li key={`${team.name}-${index}`}>
          <span>{team.name} · {t(`secretary.discipline.${team.discipline}`)}</span>
          <button type="button" className="secretary-button" disabled={busy} onClick={() => onChange(teams.filter((_, position) => position !== index))}>
            {t("secretary.teams.remove")}
          </button>
        </li>
      ))}</ul>}
      <div className="secretary-form-row">
        <label>{t("secretary.teams.name")}<input disabled={busy} value={name} onChange={(e) => setName(e.target.value)} /></label>
        <label>{t("secretary.discipline.title")}<select disabled={busy} value={discipline} onChange={(e) => {
          setDiscipline(e.target.value as SecretaryTeam["discipline"]);
          setMemberIds([]);
        }}>
          <option value="sparring">{t("secretary.discipline.sparring")}</option>
          <option value="tul">{t("secretary.discipline.tul")}</option>
          <option value="traditional">{t("secretary.discipline.traditional")}</option>
        </select></label>
      </div>
      <p className="secretary-muted">{t(discipline === "traditional" ? "secretary.teams.traditionalHint" : discipline === "sparring" && worldCup ? "secretary.teams.worldCupHint" : "secretary.teams.hint")}</p>
      <div className="secretary-team-members">
        {athletes.filter((athlete) => athlete.admitted).map((athlete) => {
          const index = memberIds.indexOf(athlete.id);
          return <label key={athlete.id}>
            <input type="checkbox" disabled={busy || (index < 0 && memberIds.length >= maximum)} checked={index >= 0}
              onChange={(e) => setMemberIds(e.target.checked ? [...memberIds, athlete.id] : memberIds.filter((id) => id !== athlete.id))} />
            {athlete.name} · {athlete.club}
            {index === 0 && ` · ${t("secretary.teams.captain")}`}
            {index === 5 && ` · ${t("secretary.teams.reserve")}`}
          </label>;
        })}
      </div>
      <button type="button" className="secretary-button" disabled={busy || !name.trim() || memberIds.length < minimum} onClick={() => {
        onChange([...teams, { name: name.trim(), discipline, memberIds }]);
        setName("");
        setMemberIds([]);
      }}>{t("secretary.teams.add")}</button>
    </section>
  );
}
