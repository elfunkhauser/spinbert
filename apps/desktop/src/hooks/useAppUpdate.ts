import { useEffect, useRef, useState } from "react";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { trainingClient } from "../bindings";

type Step = "dismissed" | "available" | "download" | "install" | "restart" | "error";
const target = import.meta.env.TAURI_ENV_TARGET_TRIPLE;
const windows = target?.includes("-windows-");

export function useAppUpdate(blocked: boolean) {
  const [update, setUpdate] = useState<Update | null>(null);
  const [step, setStep] = useState<Step>("available");
  const dismissed = step === "dismissed";
  const [message, setMessage] = useState("Downloading…");
  const operation = useRef<{ step: Step; done: Promise<void> } | null>(null);

  useEffect(() => {
    if (dismissed || import.meta.env.TAURI_ENV_DEBUG === "true" || !(windows || target?.endsWith("-apple-darwin"))) return;
    let active = true;
    // StrictMode cleans up its first mount before this startup check runs.
    const checked = Promise.resolve().then(() => active ? check() : null).catch(() => {
      if (active) setStep("error");
      return null;
    });
    void checked.then(found => { if (active) setUpdate(found); });
    return () => {
      active = false;
      void checked.then(async found => { await operation.current?.done; await found?.close(); }).catch(() => {});
    };
  }, [dismissed]);

  useEffect(() => {
    if (!update || dismissed || blocked || step === "available" || step === "error" || operation.current?.step === step) return;
    async function advance(candidate: Update) {
      if (step === "download") {
        let total = 0, received = 0, percent = -1;
        await candidate.download(event => {
          if (event.event === "Started") total = event.data.contentLength ?? 0;
          if (event.event === "Progress" && total) {
            received += event.data.chunkLength;
            const nextPercent = Math.min(100, Math.floor(received / total * 100));
            if (nextPercent !== percent) {
              percent = nextPercent;
              setMessage(`Downloading… ${percent}%`);
            }
          }
        });
        setStep("install");
      } else if (step === "install") {
        setMessage("Installing…");
        if (windows) await trainingClient.setUpdateInstalling(true);
        try {
          await candidate.install();
        } catch (error) {
          if (windows) await trainingClient.setUpdateInstalling(false);
          throw error;
        }
        if (!windows) setStep("restart");
      } else {
        await trainingClient.restartAfterUpdate();
      }
    }
    operation.current = { step, done: advance(update).catch(() => setStep("error")) };
  }, [blocked, dismissed, step, update]);

  return { visible: !blocked && !dismissed && (update !== null || step === "error"), version: update?.version, step, message,
    installing: !blocked && (step === "download" || step === "install" || step === "restart"),
    install: () => setStep("download"),
    dismiss: () => setStep("dismissed"),
  };
}
