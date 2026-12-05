import { useLayoutEffect, useState } from "react";

export const themes = [
  { id: "performance", name: "Bert Night · Navy / Coral" },
  { id: "race", name: "Carbon · Carbon / Sun" },
  { id: "studio", name: "Bert Day · Cream / Navy" },
  { id: "sunny", name: "Sunny · Sun / Coral" },
  { id: "sunrise", name: "Sunrise · Navy / Sun" },
  { id: "ember", name: "Ember · Carbon / Coral" },
  { id: "gumwall", name: "Gumwall · Tan / Carbon" },
  { id: "coral", name: "Coral · Blush / Coral" },
] as const;
type Theme = (typeof themes)[number]["id"];
const storageKey = "appearance-theme";

declare global {
  interface Window {
    spinbertSystemBars?: {
      postMessage(scheme: string): void;
      onmessage: ((event: MessageEvent<string>) => void) | null;
    };
  }
}

export function readAppearance(): { theme: Theme; persistenceError: boolean } {
  try {
    const stored = localStorage.getItem(storageKey);
    return { theme: themes.find(theme => theme.id === stored)?.id ?? "performance", persistenceError: false };
  } catch { return { theme: "performance", persistenceError: true }; }
}

export function useAppearance() {
  const [appearance, setAppearance] = useState(readAppearance);
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.dataset.theme = appearance.theme;
    const bars = window.spinbertSystemBars;
    if (!bars) return;
    bars.onmessage = ({ data }) => {
      const [top, right, bottom, left] = data.split(" ");
      root.style.setProperty("--safe-top", top);
      root.style.setProperty("--safe-right", right);
      root.style.setProperty("--safe-bottom", bottom);
      root.style.setProperty("--safe-left", left);
      root.style.setProperty("--tab-safe-bottom", bottom);
    };
    bars.postMessage(getComputedStyle(root).colorScheme);
    return () => { bars.onmessage = null; };
  }, [appearance.theme]);
  function select(value: string) {
    const theme = themes.find(theme => theme.id === value)?.id;
    if (!theme) return;
    let persistenceError = false;
    try { localStorage.setItem(storageKey, theme); }
    catch { persistenceError = true; }
    setAppearance({ theme, persistenceError });
  }
  return { ...appearance, select };
}
