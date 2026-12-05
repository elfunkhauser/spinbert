import { isRememberableId } from "./deviceIdentity";
import type { InputButton, InputEvent } from "../generated/bindings";

export const remoteShortcuts = [
  { id: "power_up", label: "Target power +5 W" },
  { id: "power_down", label: "Target power −5 W" },
  { id: "pause_resume", label: "Pause / resume ride" },
  { id: "next_interval", label: "Next workout interval" },
  { id: "show_ride", label: "Open Ride" },
  { id: "show_workouts", label: "Open Workouts" },
  { id: "none", label: "No action" },
] as const;
export type RemoteShortcut = (typeof remoteShortcuts)[number]["id"];
export type RemoteBindings = Record<"plus" | "minus" | "y" | "z", RemoteShortcut>;
export const defaultRemoteBindings: RemoteBindings = { plus: "power_up", minus: "power_down", y: "pause_resume", z: "next_interval" };
export function remoteBinding(button: InputButton, bindings: RemoteBindings, leftUsable: boolean): RemoteShortcut | undefined {
  if (leftUsable) {
    const paired: Partial<Record<InputButton, RemoteShortcut>> = bindings;
    return paired[button];
  }
  switch (button) {
    case "plus":
    case "y":
    case "z": return defaultRemoteBindings[button];
    case "b": return defaultRemoteBindings.minus;
    default: return "none";
  }
}
export const remoteStorageKey = "remote-controls-v1";
export const rememberedRemoteKey = "remembered-remote";

export function readRememberedRemote(): Extract<InputEvent, { kind: "ready" }>["deviceIds"] | undefined {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(rememberedRemoteKey) ?? "null");
    if (Array.isArray(value) && value.length === 2) {
      const [left, right] = value;
      if ((left === null || isRememberableId(left)) && isRememberableId(right) && left !== right) return [left, right];
    }
  } catch {
    // Invalid saved devices must not block manual pairing.
  }
}

export const isShortcut = (value: unknown): value is RemoteShortcut => remoteShortcuts.some(action => action.id === value);

export function readRemoteSettings(): { bindings: RemoteBindings; persistenceError: boolean } {
  try {
    const raw = localStorage.getItem(remoteStorageKey);
    if (raw === null) return { bindings: { ...defaultRemoteBindings }, persistenceError: false };
    const value: unknown = JSON.parse(raw);
    if (typeof value !== "object" || value === null || !("version" in value) || value.version !== 1) throw new Error("Invalid remote preferences");
    const stored = value as Record<string, unknown>;
    const bindings = Object.fromEntries(Object.keys(defaultRemoteBindings).map(button => [button, stored[button]]));
    if (!Object.values(bindings).every(isShortcut)) throw new Error("Invalid remote bindings");
    return { bindings: bindings as RemoteBindings, persistenceError: false };
  } catch { return { bindings: { ...defaultRemoteBindings }, persistenceError: true }; }
}
