import { useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, Connector, errText, Settings, Theme } from "./api";
import { DictationSettings } from "./Dictate";

/** Shows a theme now: Graphite, Paper, or whatever macOS uses ("system"). */
export function applyTheme(theme: Theme) {
  if (theme === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = theme;
  getCurrentWindow().setTheme(theme === "system" ? null : theme).catch(() => {});
}

const THEMES: { id: Theme; label: string }[] = [
  { id: "system", label: "System" },
  { id: "dark", label: "Graphite" },
  { id: "light", label: "Paper" },
];

const GITHUB: Connector = { id: "", name: "GitHub", kind: "url", target: "https://api.githubcopilot.com/mcp/", enabled: true, has_secret: false };
const CUSTOM: Connector = { id: "", name: "", kind: "url", target: "", enabled: true, has_secret: false };
const CLICKUP_ADD = "claude mcp add --scope user --transport http clickup https://mcp.clickup.com/mcp";

type Row = Connector & { secret?: string; removed?: boolean };

export default function SettingsPanel({ initial, onSaved, onClose }: { initial: Settings; onSaved: (s: Settings) => void; onClose: () => void }) {
  const [s, setS] = useState(initial);
  const [rows, setRows] = useState<Row[]>(initial.connectors);
  const [err, setErr] = useState("");
  const [saved, setSaved] = useState(false);
  const [copied, setCopied] = useState("");

  const close = () => { applyTheme(initial.theme); onClose(); };
  const edit = (patch: Partial<Settings>) => { setS({ ...s, ...patch }); setSaved(false); };
  const editRow = (i: number, patch: Partial<Row>) => { setRows(rows.map((r, n) => (n === i ? { ...r, ...patch } : r))); setSaved(false); };

  const save = async () => {
    try {
      const keep = rows.filter((r) => !r.removed);
      const out = await api.saveSettings({ ...s, connectors: keep.map(({ secret: _, removed: __, ...c }) => c) });
      // The keychain changes after the file is saved, when every connector has its id.
      await Promise.all(keep.map((r, i) => (r.secret !== undefined ? api.setConnectorSecret(out.connectors[i].id, r.secret || null) : null)));
      await Promise.all(rows.filter((r) => r.removed && r.id).map((r) => api.setConnectorSecret(r.id, null)));
      const fresh = await api.getSettings();
      setS(fresh); setRows(fresh.connectors); setErr(""); setSaved(true);
      onSaved(fresh);
    } catch (e) { setErr(errText(e)); }
  };
  const copy = (text: string) => navigator.clipboard.writeText(text).then(() => { setCopied(text); setTimeout(() => setCopied(""), 1500); });

  return (
    <div className="drawer-scrim" onMouseDown={(e) => e.target === e.currentTarget && close()} onKeyDown={(e) => e.key === "Escape" && close()}>
      <aside className="drawer" role="dialog" aria-label="Settings">
        <header className="drawer-head">
          <h2>Settings</h2>
          <span className="muted" />
          <button className="icon-btn" aria-label="Close" onClick={close}>
            <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><path d="M3 3l8 8M11 3l-8 8" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" /></svg>
          </button>
        </header>
        <div className="drawer-body settings">
          <section>
            <h3>You</h3>
            <label className="set-field">Your name
              <input className="field" value={s.name} placeholder="Ada Lovelace" onChange={(e) => edit({ name: e.target.value })} />
            </label>
            <label className="set-field">What Claude calls you
              <input className="field" value={s.call_me} placeholder="Ada" onChange={(e) => edit({ call_me: e.target.value })} />
            </label>
            <p className="faint">Claude gets this at the start of every new session.</p>
          </section>

          <section>
            <h3>Theme</h3>
            <div className="segmented" role="radiogroup" aria-label="Theme">
              {THEMES.map((t) => (
                <button key={t.id} role="radio" aria-checked={s.theme === t.id} onClick={() => { edit({ theme: t.id }); applyTheme(t.id); }}>{t.label}</button>
              ))}
            </div>
          </section>

          <DictationSettings />

          <section>
            <h3>Connectors</h3>
            <p className="faint">MCP servers every session can use. They apply to sessions that start from now on. Connectors you set up in Claude Code work here too.</p>
            {rows.map((r, i) => !r.removed && (
              <div className="conn" key={i}>
                <div className="conn-top">
                  {r.id ? <strong>{r.name}</strong> : (
                    <input className="field" aria-label="Connector name" placeholder="Name" value={r.name} onChange={(e) => editRow(i, { name: e.target.value })} />
                  )}
                  <label className="switch">
                    <input type="checkbox" checked={r.enabled} onChange={(e) => editRow(i, { enabled: e.target.checked })} />
                    <span>{r.enabled ? "On" : "Off"}</span>
                  </label>
                  <button className="btn small ghost danger" onClick={() => editRow(i, { removed: true })}>Remove</button>
                </div>
                {!r.id && (
                  <div className="segmented small" role="radiogroup" aria-label="Connector type">
                    {(["url", "command"] as const).map((k) => (
                      <button key={k} role="radio" aria-checked={r.kind === k} onClick={() => editRow(i, { kind: k })}>{k === "url" ? "Web address" : "Command"}</button>
                    ))}
                  </div>
                )}
                <input className="field mono" aria-label={r.kind === "url" ? "Server address" : "Command"} value={r.target}
                  placeholder={r.kind === "url" ? "https://example.com/mcp" : "npx -y @some/mcp-server"} onChange={(e) => editRow(i, { target: e.target.value })} />
                {r.kind === "url" ? (
                  <input className="field" type="password" autoComplete="off" aria-label="Token"
                    placeholder={r.has_secret ? "Token saved in Keychain. Type to replace it." : "Token (sent as Authorization: Bearer …), optional"}
                    value={r.secret ?? ""} onChange={(e) => editRow(i, { secret: e.target.value })} />
                ) : (
                  <textarea className="field mono" rows={2} aria-label="Environment"
                    placeholder={r.has_secret ? "Environment saved in Keychain. Type to replace it." : "API_KEY=… (one per line, optional)"}
                    value={r.secret ?? ""} onChange={(e) => editRow(i, { secret: e.target.value })} />
                )}
                {r.name === "GitHub" && !r.has_secret && !r.secret && (
                  <p className="faint">Paste a GitHub personal access token. Claude can do what the token allows.</p>
                )}
              </div>
            ))}
            <div className="conn-add">
              {!rows.some((r) => !r.removed && r.target === GITHUB.target) && (
                <button className="btn small" onClick={() => setRows([...rows, { ...GITHUB }])}>+ GitHub</button>
              )}
              <button className="btn small" onClick={() => setRows([...rows, { ...CUSTOM }])}>+ MCP server</button>
            </div>
            <div className="conn-note">
              <strong>ClickUp</strong>
              <p className="faint">ClickUp only allows signing in through your browser, which Engram can’t do yet. Add it to Claude Code once and every Engram session gets it:</p>
              <ol className="faint">
                <li>In Terminal, run <code className="mono">{CLICKUP_ADD}</code>{" "}
                  <button className="btn small ghost" onClick={() => copy(CLICKUP_ADD)}>{copied === CLICKUP_ADD ? "Copied" : "Copy"}</button></li>
                <li>Then run <code className="mono">claude</code>, type <code className="mono">/mcp</code>, choose clickup and sign in.</li>
              </ol>
            </div>
          </section>
        </div>
        <footer className="drawer-foot">
          {err && <div className="error">{err}</div>}
          <span className="faint">{saved ? "Saved" : ""}</span>
          <button className="btn" onClick={close}>Close</button>
          <button className="btn primary" onClick={save}>Save</button>
        </footer>
      </aside>
    </div>
  );
}
