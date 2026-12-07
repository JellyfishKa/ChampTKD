import type { BoardView, JudgeId, LinkLine } from "../lib/view";
import type { DeviceChoice, WinnerDisplay } from "../api";

export interface MonitorInfo {
  name: string;
  primary: boolean;
  width: number;
  height: number;
}

export interface EquipmentStatus {
  link: LinkLine;
  driverMissing: boolean;
  sound: boolean;
  monitors: MonitorInfo[];
  boardOn: string | null;
  boardMonitor: string | null;
  previewOn: boolean;
  portOverride: string | null;
  ports: string[];
  activeJudges: JudgeId[];
  testPicture: boolean;
  simulationAllowed: boolean;
  winnerDisplay?: WinnerDisplay;
  device?: DeviceChoice;
  animations?: boolean;
}

export interface EquipmentPicture {
  screen: "equipment";
  judge: JudgeId | null;
  live?: {
    mode: "sparring" | "tul";
    minutes: number;
    seconds: number;
    round: number;
    red: number[];
    blue: number[];
    activeJudges: JudgeId[];
  };
}

/** A diagnostic picture is only sent to the hall window, outside the mat's view model. */
export type BoardPresentation = BoardView | EquipmentPicture;

export const EQUIPMENT_JUDGES: readonly JudgeId[] = [1, 2, 3, 4, 5];
