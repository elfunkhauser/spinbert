import { useState, type ReactNode } from "react";
import { TriangleAlert, X } from "lucide-react";

export function RideWarning({ children, trainer = false, role = "alert" }: {
  children: ReactNode; trainer?: boolean; role?: "alert" | "status";
}) {
  const [dismissed, setDismissed] = useState(false);
  if (dismissed) return null;
  return <div className={trainer
    ? "mx-3 mt-2 flex items-center gap-2 rounded-xl border border-line bg-surface py-0.5 pl-3 pr-0.5 text-sm text-fg"
    : "flex w-full items-start gap-2 text-sm text-warn"}>
    {trainer && <TriangleAlert aria-hidden="true" className="size-4 shrink-0 text-warn" />}
    <p role={role} className="min-w-0 flex-1 wrap-anywhere">{children}</p>
    <button type="button" className="ghost size-12 shrink-0 p-0" aria-label={trainer ? "Dismiss trainer warning" : "Dismiss recording warning"}
      onClick={() => setDismissed(true)}><X className="size-4" aria-hidden="true" /></button>
  </div>;
}
