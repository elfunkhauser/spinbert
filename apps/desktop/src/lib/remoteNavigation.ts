type Direction = "left" | "right" | "up" | "down";
const controlSelector = 'button, input:not([type="hidden"]), select, textarea, a[href], summary, [role="button"], [role="tab"], [role="radio"]';
const visible = (element: HTMLElement) => element.getClientRects().length > 0 && !element.closest('[inert], [hidden], [aria-hidden="true"]');

export const modalSelector = 'dialog[open], [role="dialog"], [role="alertdialog"]';

export function createRemoteNavigation(announce: (message: string) => void, choose: (select: HTMLSelectElement) => void) {
  let card: HTMLElement | null = null;
  let control: HTMLElement | null = null;
  let inside = false;
  let restoreTabIndex: (() => void) | undefined;
  function clear() {
    if (card) delete card.dataset.remoteCard;
    if (control) delete control.dataset.remoteFocus;
    restoreTabIndex?.(); restoreTabIndex = undefined;
    card = null; control = null; inside = false;
  }
  function scope() {
    return document.activeElement?.closest<HTMLDialogElement>("dialog:modal")
      ?? Array.from(document.querySelectorAll<HTMLElement>(modalSelector)).filter(visible).at(-1)
      ?? Array.from(document.querySelectorAll<HTMLElement>('[role="tabpanel"][data-state="active"]')).find(visible);
  }
  function cards(root: HTMLElement) {
    if (root.matches(modalSelector)) return [root];
    const candidates = Array.from(root.querySelectorAll<HTMLElement>(".card"));
    const recording = root.closest('[data-view="ride"]')?.querySelector<HTMLElement>(".ride-landscape-header .recording-panel");
    if (recording) candidates.push(recording);
    return candidates.filter(element => visible(element) && !element.parentElement?.closest(".card"));
  }
  function controls(root: HTMLElement) {
    return Array.from(root.querySelectorAll<HTMLElement>(controlSelector)).filter(element => visible(element) && !element.matches(':disabled, [aria-disabled="true"]'));
  }
  function focus(element: HTMLElement, entering: boolean) {
    if (entering) {
      if (control) delete control.dataset.remoteFocus;
      control = element; element.dataset.remoteFocus = "true";
    } else {
      clear(); card = element;
      if (!element.hasAttribute("tabindex")) {
        element.tabIndex = -1; restoreTabIndex = () => element.removeAttribute("tabindex");
      }
      element.dataset.remoteCard = "selected";
      announce(element.querySelector("h2, h3")?.textContent ?? element.getAttribute("aria-label") ?? "Card selected");
    }
    element.focus({ preventScroll: true });
    element.scrollIntoView({ block: "nearest", inline: "nearest" });
  }
  function move(direction: Direction) {
    const root = scope(); if (!root) return;
    const modal = root.matches(modalSelector);
    const available = cards(root);
    if (card && (modal ? !visible(card) : !available.includes(card))) clear();
    const candidates = inside || modal ? controls(modal ? root : card ?? root) : available;
    const current = inside || modal ? document.activeElement : card;
    if (!(current instanceof HTMLElement) || !candidates.includes(current)) {
      if (candidates[0]) focus(candidates[0], inside || modal);
      return;
    }
    const rect = current.getBoundingClientRect();
    const horizontal = direction === "left" || direction === "right";
    const sign = direction === "left" || direction === "up" ? -1 : 1;
    const centerX = rect.left + rect.width / 2, centerY = rect.top + rect.height / 2;
    const next = candidates.filter(element => element !== current).map(element => {
      const other = element.getBoundingClientRect();
      const dx = other.left + other.width / 2 - centerX, dy = other.top + other.height / 2 - centerY;
      const axis = horizontal ? dx : dy, cross = horizontal ? dy : dx;
      return { element, axis: axis * sign, score: Math.abs(axis) + 2 * Math.abs(cross) };
    }).filter(candidate => candidate.axis > 1).sort((a, b) => a.score - b.score)[0];
    if (next) focus(next.element, inside || modal);
  }
  function confirm() {
    const root = scope(); if (!root) return;
    const modal = root.matches(modalSelector);
    if (!modal && (!card || !card.isConnected || !visible(card))) {
      const first = cards(root)[0]; if (first) focus(first, false);
    }
    const container = modal ? root : card;
    if (!container) return;
    const candidates = controls(container);
    if (!inside && !modal) {
      inside = true; container.dataset.remoteCard = "inside";
      if (candidates[0]) focus(candidates[0], true); else announce("This card has no available controls.");
      return;
    }
    const target = document.activeElement;
    if (!(target instanceof HTMLElement) || !candidates.includes(target)) {
      if (candidates[0]) focus(candidates[0], true); return;
    }
    if (target instanceof HTMLSelectElement) choose(target);
    else if (target instanceof HTMLInputElement && !["checkbox", "radio", "button", "submit"].includes(target.type)) target.blur();
    else if (target instanceof HTMLTextAreaElement) target.blur();
    else target.click();
  }
  function back() {
    const root = scope();
    if (root instanceof HTMLDialogElement) { root.close(); return; }
    if (root?.matches('[role="dialog"], [role="alertdialog"]')) {
      document.activeElement?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); return;
    }
    if (inside && card?.isConnected && visible(card)) {
      inside = false;
      if (control) delete control.dataset.remoteFocus;
      control = null; card.dataset.remoteCard = "selected"; card.focus({ preventScroll: true });
      announce("Card navigation");
    } else clear();
  }
  return { move, confirm, back, clear };
}
