import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { trainingClient } from "../bindings";
import { TrainingScreen } from "./TrainingScreen";
import { LaptopRemoteScreen } from "./LaptopRemoteScreen";
import { errorMessage } from "../hooks/useTrainingSession";
import type { LaptopState } from "../generated/bindings";

declare global { interface Window { spinbertMobile?: boolean } }

// Mounting the ride screen starts remembered equipment, Click and foreground recovery.
// Wait for the installation's saved mode before mounting any of those hooks.
export function MobileApp() {
  const [laptop, setLaptop] = useState<{ state: LaptopState; receivedAt: number } | null>(null);
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let active = true;
    let received = false;
    const subscription = listen<LaptopState>("laptop-state", ({ payload }) => {
      if (active) { received = true; setLaptop({ state: payload, receivedAt: performance.now() }); setError(""); }
    }, { target: "main" });
    void subscription.then(() => trainingClient.laptopState()).then(initial => {
      if (active && !received) setLaptop({ state: initial, receivedAt: performance.now() });
    }).catch(cause => { if (active) setError(errorMessage(cause)); });
    return () => { active = false; void subscription.then(remove => remove()).catch(() => {}); };
  }, [retry]);
  if (!laptop) return <main className="grid h-full place-content-center gap-3 p-4">
    <p role="status">{error || "Opening Spinbert…"}</p>
    {error && <><button onClick={() => { setError(""); setRetry(value => value + 1); }}>Retry</button>
      <button onClick={() => void trainingClient.laptopMode("leave").then(() => setLaptop({ state: { kind: "local" }, receivedAt: performance.now() }))
        .catch(cause => setError(errorMessage(cause)))}>Use local ride for this launch</button></>}
  </main>;
  return laptop.state.kind === "local" ? <TrainingScreen /> : <LaptopRemoteScreen state={laptop.state} receivedAt={laptop.receivedAt} />;
}
