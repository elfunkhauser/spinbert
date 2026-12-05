import { useEffect, useRef } from "react";

const selectable = (option: HTMLOptionElement) => !option.disabled && !option.parentElement?.matches("optgroup:disabled");

export function RemoteSelectDialog({ select, close }: { select: HTMLSelectElement; close: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    element?.querySelector<HTMLButtonElement>('[aria-current="true"]')?.focus();
    return () => { element?.close(); if (select.isConnected) select.focus(); };
  }, [select]);
  return <dialog ref={dialog} onClose={close} onCancel={event => { event.preventDefault(); close(); }}
    className="m-auto max-h-[80vh] w-full max-w-md overflow-auto rounded-2xl border border-line bg-surface p-5 text-fg shadow-xl">
    <h2 className="card-title mb-4">{select.getAttribute("aria-label") ?? "Choose an option"}</h2>
    <div className="grid gap-2">
      {Array.from(select.options).filter(selectable).map((option, index) =>
        <button key={`${option.value}-${index}`} type="button" aria-current={option.selected ? "true" : undefined} className="justify-start"
          onClick={() => {
            if (!select.isConnected || select.disabled || !select.contains(option) || !selectable(option) || select.getClientRects().length === 0) { close(); return; }
            select.value = option.value;
            select.dispatchEvent(new Event("change", { bubbles: true }));
            close();
          }}>{option.label}</button>)}
      <button type="button" onClick={close}>Cancel</button>
    </div>
  </dialog>;
}
