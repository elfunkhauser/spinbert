import { useSyncExternalStore } from "react";

// Include short landscape phone viewports when their long edge exceeds 640px.
const landscapeQuery = "(orientation: landscape) and (max-height: 480px) and (max-width: 960px)";
const query = `(max-width: 640px), ${landscapeQuery}`;
function mediaStore(query: string) {
  const media = typeof window !== "undefined" ? window.matchMedia?.(query) : undefined;
  return {
    subscribe(listener: () => void) {
      media?.addEventListener("change", listener);
      return () => media?.removeEventListener("change", listener);
    },
    matches: () => media?.matches ?? false,
  };
}
const landscape = mediaStore(landscapeQuery);
const phone = mediaStore(query);
const compactRide = mediaStore("(width < 80rem) and (((orientation: portrait) and (width < 900px)) or (height <= 480px) or (width <= 640px))");
export function usePhoneLayout(ride = false) {
  const media = ride ? compactRide : phone;
  return useSyncExternalStore(media.subscribe, media.matches, () => false);
}

export function usePhoneLandscape() {
  return useSyncExternalStore(landscape.subscribe, landscape.matches, () => false);
}
