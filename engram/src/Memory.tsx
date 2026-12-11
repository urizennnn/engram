import { useEffect, useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { api, errText, Note, NoteScope, Product, Workspace } from "./api";

/** The workspace's memory notes, and the selected product's: what Claude reads before it starts. */
export default function MemoryPanel({ workspace, product, onClose }: { workspace: Workspace; product: Product | null; onClose: () => void }) {
  const [notes, setNotes] = useState<Note[]>([]);
  const [sel, setSel] = useState<{ scope: NoteScope; name: string; isNew?: boolean } | null>(null);
  const [text, setText] = useState("");
  const [err, setErr] = useState("");
  const [saved, setSaved] = useState(false);

  const load = () => api.memoryNotes(workspace.id, product?.id ?? null).then(setNotes).catch((e) => setErr(errText(e)));
  useEffect(() => { load(); }, [workspace.id, product?.id]);

  const pick = (n: Note) => { setSel({ scope: n.scope, name: n.name }); setText(n.content); setErr(""); setSaved(false); };
  const current = sel && notes.find((n) => n.scope === sel.scope && n.name === sel.name);
  const dirty = sel !== null && (sel.isNew || current?.content !== text);

  const save = async () => {
    if (!sel) return;
    try {
      await api.memoryChange(workspace.id, product?.id ?? null, sel.scope, sel.name, text);
      const name = sel.name.endsWith(".md") ? sel.name : `${sel.name}.md`;
      setSel({ scope: sel.scope, name });
      setErr(""); setSaved(true);
      load();
    } catch (e) { setErr(errText(e)); }
  };
  const remove = async () => {
    if (!sel || !(await ask(`Delete the note “${sel.name}”? Claude will no longer see it.`, { title: "Delete note", kind: "warning", okLabel: "Delete" }))) return;
    try {
      await api.memoryChange(workspace.id, product?.id ?? null, sel.scope, sel.name, null);
      setSel(null); setText(""); load();
    } catch (e) { setErr(errText(e)); }
  };
  const newNote = (scope: NoteScope) => { setSel({ scope, name: "", isNew: true }); setText(""); setErr(""); setSaved(false); };

  const group = (scope: NoteScope, title: string) => (
    <section className="mem-group">
      <h3>{title}</h3>
      {notes.filter((n) => n.scope === scope).map((n) => (
        <button key={n.name} className="mem-item" aria-current={sel?.scope === scope && sel.name === n.name}
          onClick={() => pick(n)}>
          <span>{n.name.replace(/\.md$/, "")}</span>
          <span className="faint">{n.content.split("\n").find((l) => l.trim()) ?? "Empty"}</span>
        </button>
      ))}
      {!notes.some((n) => n.scope === scope) && <p className="faint mem-none">No notes yet</p>}
      <button className="btn small ghost" onClick={() => newNote(scope)}>+ New note</button>
    </section>
  );

  return (
    <div className="drawer-scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}
      onKeyDown={(e) => e.key === "Escape" && onClose()}>
      <aside className="drawer wide" role="dialog" aria-label="Memory">
        <header className="drawer-head">
          <h2>Memory</h2>
          <span className="muted">Claude reads these notes before it starts, and adds to them as it learns.</span>
          <button className="icon-btn" aria-label="Close" onClick={onClose}>
            <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><path d="M3 3l8 8M11 3l-8 8" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" /></svg>
          </button>
        </header>
        <div className="mem">
          <nav className="mem-list" aria-label="Notes">
            {group("workspace", `${workspace.name} (whole workspace)`)}
            {product ? group("product", product.name) : <p className="faint mem-hint">Pick a product on the board to see its notes too.</p>}
          </nav>
          <div className="mem-edit">
            {sel ? (
              <>
                {sel.isNew ? (
                  <input className="field" autoFocus placeholder="Note name, e.g. conventions" value={sel.name}
                    onChange={(e) => setSel({ ...sel, name: e.target.value })} />
                ) : (
                  <h3 className="mono">{sel.scope === "workspace" ? workspace.name : product?.name} / {sel.name}</h3>
                )}
                <textarea className="field mem-text" value={text} placeholder="Write the note in Markdown…"
                  onChange={(e) => { setText(e.target.value); setSaved(false); }} />
                {err && <div className="error">{err}</div>}
                <div className="mem-actions">
                  {!sel.isNew && <button className="btn ghost danger" onClick={remove}>Delete</button>}
                  <span className="faint">{saved && !dirty ? "Saved" : ""}</span>
                  <button className="btn primary" disabled={!dirty || !sel.name.trim()} onClick={save}>Save</button>
                </div>
              </>
            ) : (
              <p className="muted mem-empty">Pick a note to read or edit it, or add a new one.</p>
            )}
          </div>
        </div>
      </aside>
    </div>
  );
}
