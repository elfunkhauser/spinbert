import { useId, type ComponentProps, type ComponentType, type ReactElement, type ReactNode, type RefObject } from "react";
import { AlertDialog, Popover as RadixPopover } from "radix-ui";
import { ChevronLeft, Info } from "lucide-react";

export const tabClass = "h-8 min-h-0 flex-1 rounded-lg border-0 bg-transparent px-3 text-xs text-muted hover:text-fg data-[state=active]:bg-surface data-[state=active]:text-fg data-[state=active]:shadow";

type Icon = ComponentType<{ className?: string; strokeWidth?: number }>;

export function DetailBackButton({ label, onBack, returnFocus }: {
  label: string; onBack: () => void; returnFocus: RefObject<HTMLButtonElement | null>;
}) {
  return <button type="button" autoFocus className="ghost justify-self-start" onClick={() => {
    onBack();
    requestAnimationFrame(() => returnFocus.current?.focus());
  }}><ChevronLeft size={16} />{label}</button>;
}

export const PopoverClose = RadixPopover.Close;

export function Popover({ trigger, modal, onOpenChange, className = "", ...content }: ComponentProps<typeof RadixPopover.Content>
  & Pick<ComponentProps<typeof RadixPopover.Root>, "modal" | "onOpenChange"> & { trigger: ReactElement }) {
  return <RadixPopover.Root modal={modal} onOpenChange={onOpenChange}>
    <RadixPopover.Trigger asChild>{trigger}</RadixPopover.Trigger>
    <RadixPopover.Portal>
      <RadixPopover.Content sideOffset={8} collisionPadding={12} className={`info-pop ${className}`} {...content} />
    </RadixPopover.Portal>
  </RadixPopover.Root>;
}

// Secondary explanations live behind a small "i"; screen readers get the text without opening it.
// Children must be phrasing content (e.g. <span className="block">) because the tip sits inside text and headings.
export function InfoTip({ children, label = "More information" }: { children: ReactNode; label?: string }) {
  const id = `info${useId().replace(/[^a-zA-Z0-9]/g, "")}`;
  return <>
    <Popover side="top" trigger={<button type="button" className="info-tip" aria-label={label} aria-describedby={id}><Info className="size-3.5" strokeWidth={2.25} /></button>}>{children}</Popover>
    <span id={id} className="sr-only">{children}</span>
  </>;
}

export function Card({ title, icon: IconComponent, actions, children, className = "", id, label, hideTitle }: {
  title: string; icon?: Icon; actions?: ReactNode; children: ReactNode; className?: string; id: string; label?: string; hideTitle?: boolean;
}) {
  return <section className={`card flex flex-col gap-4 ${className}`} aria-labelledby={label ? undefined : id} aria-label={label}>
    <header className={hideTitle && !actions ? "sr-only" : "flex items-center justify-between gap-3"}>
      <h2 id={id} className={hideTitle ? "sr-only" : "card-title flex items-center gap-2"}>
        {IconComponent && <IconComponent className="size-4 text-accent-fg" strokeWidth={2.25} />}{title}
      </h2>
      {actions && <div className="button-row ml-auto">{actions}</div>}
    </header>
    {children}
  </section>;
}

export function ConfirmDialog({ open, onOpenChange, trigger, title, description, cancelLabel = "Cancel", action }: {
  open: boolean; onOpenChange: (open: boolean) => void; trigger?: ReactElement;
  title: ReactNode; description: string; cancelLabel?: string; action: ReactElement;
}) {
  return <AlertDialog.Root open={open} onOpenChange={onOpenChange}>
    {trigger && <AlertDialog.Trigger asChild>{trigger}</AlertDialog.Trigger>}
    <AlertDialog.Portal>
      <AlertDialog.Overlay className="fixed inset-0 z-50 bg-black/60 backdrop-blur-sm" />
      <AlertDialog.Content className="fixed left-1/2 top-1/2 z-50 grid w-[min(92vw,440px)] -translate-x-1/2 -translate-y-1/2 gap-4 rounded-3xl border border-line bg-raised p-6 shadow-2xl">
        <AlertDialog.Title className="numeric text-2xl font-bold">{title}</AlertDialog.Title>
        <AlertDialog.Description className="text-sm text-muted">{description}</AlertDialog.Description>
        <div className="button-row justify-end">
          <AlertDialog.Cancel asChild><button className="ghost">{cancelLabel}</button></AlertDialog.Cancel>
          <AlertDialog.Action asChild>{action}</AlertDialog.Action>
        </div>
      </AlertDialog.Content>
    </AlertDialog.Portal>
  </AlertDialog.Root>;
}

export function EmptyState({ title, children }: { title: string; children?: ReactNode }) {
  return <div className="grid justify-items-start gap-2 text-left text-muted">
    <p className="text-sm font-semibold">{title}</p>
    {children && <div className="note max-w-sm">{children}</div>}
  </div>;
}
