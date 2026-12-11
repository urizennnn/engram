import { RefObject, useEffect, useRef, useState } from "react";

export interface MenuItem { label: string; sub?: string; danger?: boolean; run: () => void }

/** Close a popup on a click outside `ref` or on Escape. */
export function useDismiss(ref: RefObject<HTMLElement | null>, open: boolean, close: () => void) {
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) close(); };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") close(); };
    document.addEventListener("mousedown", away);
    document.addEventListener("keydown", esc);
    return () => { document.removeEventListener("mousedown", away); document.removeEventListener("keydown", esc); };
  }, [open]);
}

export function MenuList({ items, onPick, className }: { items: MenuItem[]; onPick: () => void; className: string }) {
  return (
    <div className={className} role="menu">
      {items.map((it) => (
        <button key={it.label} role="menuitem" className={`plus-item${it.danger ? " danger" : ""}`} onClick={() => { onPick(); it.run(); }}>
          <span>{it.label}</span>{it.sub && <span className="faint">{it.sub}</span>}
        </button>
      ))}
    </div>
  );
}

/** A "⋯" button with a menu under it. */
export function MoreMenu({ items, label }: { items: MenuItem[]; label: string }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useDismiss(ref, open, () => setOpen(false));
  return (
    <div className="more" ref={ref}>
      <button className="icon-btn" aria-label={label} aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(!open)}>
        <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true"><circle cx="3.5" cy="8" r="1.4" fill="currentColor" /><circle cx="8" cy="8" r="1.4" fill="currentColor" /><circle cx="12.5" cy="8" r="1.4" fill="currentColor" /></svg>
      </button>
      {open && <MenuList items={items} className="menu-pop" onPick={() => setOpen(false)} />}
    </div>
  );
}
