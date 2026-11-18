import { useTranslation } from "react-i18next";
import { EQUIPMENT_JUDGES, type EquipmentPicture as Picture } from "./equipment";
import "./equipment.css";

export default function EquipmentPicture({ judge, live }: Picture) {
  const { t, i18n } = useTranslation();
  const tulScore = new Intl.NumberFormat(i18n.language, { minimumFractionDigits: 1 });
  const score = (value: number) => live?.mode === "tul" ? tulScore.format(value / 10) : value;
  if (live) {
    return <div className="equipment-picture equipment-live" data-testid="equipment-picture">
      <h1>{t(`secretary.discipline.${live.mode}`)}</h1>
      <p className="equipment-live-clock">{live.minutes}:{String(live.seconds).padStart(2, "0")}</p>
      <p>{t("board.round", { index: live.round })}</p>
      <table aria-label={t("equipment.handsets")}>
        <thead><tr><td />{EQUIPMENT_JUDGES.map((number) => (
          <th key={number} scope="col" data-active={judge === number || live.activeJudges.includes(number)}>{number}</th>
        ))}</tr></thead>
        <tbody>{(["red", "blue"] as const).map((side) => (
          <tr key={side} data-side={side}>
            <th scope="row">{t(`equipment.live.${side}`)}</th>
            {live[side].map((value, index) => <td key={index}>{score(value)}</td>)}
          </tr>
        ))}</tbody>
      </table>
    </div>;
  }
  return (
    <div className="equipment-picture" data-testid="equipment-picture">
      <h1>{t("equipment.pictureTitle")}</h1>
      <ul aria-label={t("equipment.handsets")}>
        {EQUIPMENT_JUDGES.map((number) => (
          <li key={number} data-active={judge === number}>{t("equipment.judge", { judge: number })}</li>
        ))}
      </ul>
      <p>{judge === null ? t("equipment.pictureIdle") : t("equipment.picturePress", { judge })}</p>
    </div>
  );
}
