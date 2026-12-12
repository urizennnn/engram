// Bring Claude Code and Codex sessions into Engram, grouped by the folder they worked in.
import { useEffect, useMemo, useState } from "react";
import { api, errText, Found, Product, Workspace } from "./api";
import { ago, Modal } from "./App";

const tilde = (p: string) => p.replace(/^\/Users\/[^/]+/, "~");

export function ImportDialog({ workspaces, products, onClose, onDone }: {
  workspaces: Workspace[]; products: Product[]; onClose: () => void; onDone: () => void;
}) {
  const [found, setFound] = useState<Found[] | null>(null);
  const [err, setErr] = useState("");
  const [q, setQ] = useState("");
  const [source, setSource] = useState<"" | Found["source"]>("");
  const [chosen, setChosen] = useState<Set<string>>(new Set());
  // Where each folder's sessions go: "free", "w:<id>" or "p:<id>".
  const [dest, setDest] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);

  useEffect(() => { api.importList().then(setFound).catch((e) => setErr(errText(e))); }, []);

  const key = (f: Found) => `${f.source}:${f.id}`;
  const destOf = (cwd: string) => dest[cwd] ?? (products.find((p) => p.repo_path === cwd) ? `p:${products.find((p) => p.repo_path === cwd)!.id}` : "free");
  const groups = useMemo(() => {
    const words = q.trim().toLowerCase();
    const shown = (found ?? []).filter((f) => (!source || f.source === source) && (!words || `${f.title} ${f.cwd}`.toLowerCase().includes(words)));
    const by = new Map<string, Found[]>();
    for (const f of shown) by.set(f.cwd, [...(by.get(f.cwd) ?? []), f]);
    return [...by.entries()];
  }, [found, q, source]);

  const toggle = (fs: Found[], on: boolean) => setChosen((c) => {
    const n = new Set(c);
    fs.filter((f) => !f.imported).forEach((f) => (on ? n.add(key(f)) : n.delete(key(f))));
    return n;
  });
  const count = (s: Found["source"]) => (found ?? []).filter((f) => f.source === s).length;

  const run = async () => {
    setBusy(true);
    setErr("");
    const items = (found ?? []).filter((f) => chosen.has(key(f))).map((f) => {
      const [kind, id] = destOf(f.cwd).split(":");
      const ws = kind === "w" ? Number(id) : kind === "p" ? products.find((p) => p.id === Number(id))?.workspace_id ?? null : null;
      return { key: key(f), workspace_id: ws, product_id: kind === "p" ? Number(id) : null };
    });
    try {
      await api.importSessions(items);
      onDone();
      onClose();
    } catch (e) {
      setErr(errText(e));
      setBusy(false);
    }
  };

  return (
    <Modal title="Import sessions" onClose={onClose} wide>
      <p className="muted" style={{ margin: "-8px 0 0", fontSize: 13 }}>
        Claude Code and Codex sessions on this Mac, with their whole history. A Claude Code session imported into the product for its own folder carries on in Claude Code; any other gets the conversation handed to Claude.
      </p>
      <div className="import-bar">
        <input className="field" autoFocus placeholder="Search by title or folder" value={q} onChange={(e) => setQ(e.target.value)} />
        <div className="import-sources" role="group" aria-label="Show">
          {([["", `All`], ["claude", `Claude Code · ${count("claude")}`], ["codex", `Codex · ${count("codex")}`]] as const).map(([v, label]) => (
            <button key={v} className={`tab${source === v ? " active" : ""}`} aria-pressed={source === v} onClick={() => setSource(v)}>{label}</button>
          ))}
        </div>
      </div>
      <div className="import-list">
        {!found && !err && <p className="faint import-none">Looking for sessions…</p>}
        {found && groups.length === 0 && <p className="faint import-none">{found.length ? "No session matches." : "No Claude Code or Codex sessions found."}</p>}
        {groups.map(([cwd, fs]) => {
          const open = fs.filter((f) => !f.imported);
          const all = open.length > 0 && open.every((f) => chosen.has(key(f)));
          return (
            <div key={cwd} className="import-group">
              <div className="import-folder">
                <input type="checkbox" aria-label={`Choose every session in ${tilde(cwd)}`} checked={all} disabled={!open.length} onChange={(e) => toggle(fs, e.target.checked)} />
                <span className="mono import-path" title={cwd}>{tilde(cwd)}</span>
                <label className="import-dest">Into
                  <select className="field" value={destOf(cwd)} onChange={(e) => setDest({ ...dest, [cwd]: e.target.value })}>
                    <option value="free">Free sessions</option>
                    {workspaces.map((w) => (
                      <optgroup key={w.id} label={w.name}>
                        <option value={`w:${w.id}`}>{w.name}, no folder</option>
                        {products.filter((p) => p.workspace_id === w.id).map((p) => <option key={p.id} value={`p:${p.id}`}>{w.name} / {p.name}</option>)}
                      </optgroup>
                    ))}
                  </select>
                </label>
              </div>
              {fs.map((f) => (
                <label key={key(f)} className={`import-row${f.imported ? " faint" : ""}`}>
                  <input type="checkbox" disabled={f.imported} checked={f.imported || chosen.has(key(f))} onChange={(e) => toggle([f], e.target.checked)} />
                  <span className="import-title">{f.title}</span>
                  <span className={`import-tag ${f.source}`}>{f.source === "claude" ? "Claude Code" : "Codex"}</span>
                  <span className="faint import-when">{f.imported ? "Imported" : ago(f.updated)}</span>
                </label>
              ))}
            </div>
          );
        })}
      </div>
      {err && <div className="error">{err}</div>}
      <div className="actions">
        <span className="faint" style={{ marginRight: "auto", fontSize: 13, alignSelf: "center" }}>{chosen.size} selected</span>
        <button className="btn" onClick={onClose}>Cancel</button>
        <button className="btn primary" disabled={!chosen.size || busy} onClick={run}>{busy ? "Importing…" : `Import ${chosen.size || ""}`.trim()}</button>
      </div>
    </Modal>
  );
}
