export const startingPowerKey = "trainer-starting-power";
export const minimumStartingWatts = 1;
export const maximumStartingWatts = 2000;

const defaults = { enabled: true, watts: 100 };

export function readStartingPower(): typeof defaults {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(startingPowerKey) ?? "null");
    if (saved && typeof saved === "object" && "enabled" in saved && "watts" in saved &&
      typeof saved.enabled === "boolean" && typeof saved.watts === "number" &&
      Number.isInteger(saved.watts) && saved.watts >= minimumStartingWatts && saved.watts <= maximumStartingWatts) {
      return { enabled: saved.enabled, watts: saved.watts };
    }
  } catch {
    // Pairing remains available when local preferences cannot be read.
  }
  return defaults;
}

export function startingPowerWatts(): number | null {
  const { enabled, watts } = readStartingPower();
  return enabled ? watts : null;
}
