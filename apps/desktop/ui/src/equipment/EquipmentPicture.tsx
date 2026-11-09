import { useTranslation } from "react-i18next";
import { EQUIPMENT_JUDGES, type EquipmentPicture as Picture } from "./equipment";
import "./equipment.css";

export default function EquipmentPicture({ judge }: Picture) {
  const { t } = useTranslation();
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
