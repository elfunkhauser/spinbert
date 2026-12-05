import { branding } from "../../lib/branding";
import type { useAppUpdate } from "../../hooks/useAppUpdate";

export function UpdateToast({ visible, version, step, message, install, dismiss }: ReturnType<typeof useAppUpdate>) {
  if (!visible) return null;
  return <aside className="grid gap-3 rounded-xl border border-line bg-raised p-4 shadow-lg" role="status">
    {step === "available" ? <>
      <p>{branding.name} {version} is available</p>
      <div className="button-row">
        <button type="button" className="primary" onClick={install}>Update</button>
        <button type="button" className="ghost" onClick={dismiss}>Later</button>
      </div>
    </> : step === "error" ? <>
      <p className="text-danger">{branding.name} {version ? "couldn’t install the update." : "couldn’t check for updates."}</p>
      <button type="button" className="ghost justify-self-start" onClick={dismiss}>Dismiss</button>
    </> : <p>{message}</p>}
  </aside>;
}
