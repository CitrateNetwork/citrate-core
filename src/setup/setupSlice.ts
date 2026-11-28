// L3-WP04a red commit: the setup slice interface only (bodies land in the green commit).
import { createSlice } from "../shell/slices/createSlice";
import type { CardStatus } from "./types";

export interface SetupOffer {
  id: string;
  reason: string;
  at: number;
}
export interface SetupSliceState {
  dismissed: string[];
  snoozed: Record<string, number>;
  celebrated: string[];
  offers: SetupOffer[];
}
export const setupSlice = createSlice<SetupSliceState>({ dismissed: [], snoozed: {}, celebrated: [], offers: [] });
export const setupActions = {
  dismiss: (_id: string): void => undefined,
  restore: (_id: string): void => undefined,
  isDismissed: (_id: string): boolean => false,
  snooze: (_id: string, _until: number): void => undefined,
  isSnoozed: (_id: string, _now: number): boolean => false,
  takeCelebration: (_id: string, _status: CardStatus): boolean => false,
};
