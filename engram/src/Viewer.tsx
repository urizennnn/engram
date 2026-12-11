import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { api, errText, FileView } from "./api";
import Markdown from "./Markdown";

/** What the viewer pane shows: a web page (url "" for a new search), or a file on this computer. */
export type ViewerItem = { kind: "web"; url: string } | { kind: "file"; path: string };

/** Open something in the viewer pane from anywhere in the app. */
export function openInViewer(item: ViewerItem) {
  window.dispatchEvent(new CustomEvent<ViewerItem>("engram-view", { detail: item }));
}

/** An address from what was typed: a web address as it is, anything else searched with DuckDuckGo. */
export function toUrl(input: string) {
  const t = input.trim();
  if (/^https?:\/\//i.test(t)) return t;
  if (/^(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/.*)?$/i.test(t)) return `http://${t}`; // dev servers
  if (!/\s/.test(t) && /^[^/]+\.[a-z]{2,}(:\d+)?(\/.*)?$/i.test(t)) return `https://${t}`;
  return `https://duckduckgo.com/?q=${encodeURIComponent(t)}`;
}

// Things drawn over the whole window. The browser is a native view on top of the page, so it hides under them.
const COVERS = ".scrim, .drawer-scrim";

export default function Viewer({ item, onItem, onClose }: { item: ViewerItem; onItem: (i: ViewerItem) => void; onClose: () => void }) {
  const slot = useRef<HTMLDivElement>(null);
  const [file, setFile] = useState<FileView | null>(null);
  const [docx, setDocx] = useState("");
  const [err, setErr] = useState("");
  const [address, setAddress] = useState(item.kind === "web" ? item.url : "");
  const [loading, setLoading] = useState(false);
  const editing = useRef(false);
  // The browser shows web pages, PDFs and images.
  const webUrl = item.kind === "web" ? item.url : file?.kind === "web" ? file.url : "";

  const box = () => {
    const r = slot.current!.getBoundingClientRect();
    return { x: r.left, y: r.top, w: r.width, h: r.height };
  };

  // Work out how to show a file.
  useEffect(() => {
    setFile(null); setDocx(""); setErr("");
    if (item.kind !== "file") { setAddress(item.url); return; }
    api.viewFile(item.path).then(async (f) => {
      setFile(f);
      if (f.kind === "docx") {
        const { default: mammoth } = await import("mammoth");
        const { value } = await mammoth.convertToHtml({ arrayBuffer: await api.readDocx(item.path) });
        setDocx(value);
      }
    }).catch((e) => setErr(errText(e)));
  }, [item]);

  // Show the browser over the slot, keep it there, and hide it under dialogs and when it isn't needed.
  useEffect(() => {
    if (!webUrl) { void api.browserVisible(false); return; }
    const b = box();
    api.browserOpen(webUrl, b.x, b.y, b.w, b.h).catch((e) => setErr(errText(e)));
    // The browser is a native view, so follow the slot whenever it moves or resizes (a ResizeObserver misses moves).
    let last = `${b.x},${b.y},${b.w},${b.h}`;
    const place = () => { if (slot.current) { const p = box(); last = `${p.x},${p.y},${p.w},${p.h}`; void api.browserPlace(p.x, p.y, p.w, p.h); } };
    let frame = 0;
    const watch = () => {
      if (slot.current) { const p = box(); if (`${p.x},${p.y},${p.w},${p.h}` !== last) place(); }
      frame = requestAnimationFrame(watch);
    };
    frame = requestAnimationFrame(watch);
    let covered = false;
    const mo = new MutationObserver(() => {
      const now = !!document.querySelector(COVERS);
      if (now !== covered) { covered = now; void api.browserVisible(!now); if (!now) place(); }
    });
    mo.observe(document.body, { childList: true, subtree: true });
    return () => { cancelAnimationFrame(frame); mo.disconnect(); };
  }, [webUrl]);
  useEffect(() => () => void api.browserVisible(false), []);

  useEffect(() => {
    const a = listen<{ url: string; loading: boolean }>("browser-page", ({ payload }) => {
      setLoading(payload.loading);
      if (!editing.current && !payload.url.startsWith("engram-file:")) setAddress(payload.url);
    });
    return () => void a.then((f) => f());
  }, []);

  const pickFile = async () => {
    const path = await open({ title: "Open a file in Engram" });
    if (typeof path === "string") onItem({ kind: "file", path });
  };
  const name = item.kind === "file" ? item.path.split("/").pop() : "";
  const close = (
    <button className="icon-btn small" aria-label="Close viewer" onClick={onClose}>
      <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" /></svg>
    </button>
  );

  return (
    <aside className="viewer" aria-label="Viewer">
      {item.kind === "web" ? (
        <header className="viewer-head">
          <button className="icon-btn small" aria-label="Back" onClick={() => api.browserGo("back")}>
            <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><path d="M9 2.5L4.5 7 9 11.5" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" /></svg>
          </button>
          <button className="icon-btn small" aria-label="Forward" onClick={() => api.browserGo("forward")}>
            <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><path d="M5 2.5L9.5 7 5 11.5" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" /></svg>
          </button>
          <button className="icon-btn small" aria-label="Reload" onClick={() => api.browserGo("reload")}>
            <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round"><path d="M11.5 7A4.5 4.5 0 1 1 10 3.6" /><path d="M10.5 1.5v2.5H8" strokeLinejoin="round" /></svg>
          </button>
          <form className="address" onSubmit={(e) => { e.preventDefault(); if (address.trim()) { editing.current = false; onItem({ kind: "web", url: toUrl(address) }); } }}>
            <input className={`field${loading ? " loading" : ""}`} aria-label="Address or search" placeholder="Search the web or type an address"
              value={address} autoFocus={!item.url} onFocus={(e) => { editing.current = true; e.target.select(); }} onBlur={() => { editing.current = false; }}
              onChange={(e) => setAddress(e.target.value)} />
          </form>
          {item.url && (
            <button className="icon-btn small" aria-label="Open in your browser" title="Open in your browser" onClick={() => openUrl(address || item.url)}>
              <svg width="13" height="13" viewBox="0 0 14 14" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round"><path d="M8 2h4v4M12 2L6.5 7.5M11 8.5V12H2V3h3.5" /></svg>
            </button>
          )}
          {close}
        </header>
      ) : (
        <header className="viewer-head">
          <div className="viewer-file">
            <b>{name}</b>
            <span className="mono faint" title={item.path}>{item.path}</span>
          </div>
          <button className="btn small" onClick={() => api.openWithDefaultApp(item.path).catch((e) => setErr(errText(e)))}>Open in app</button>
          {close}
        </header>
      )}
      {err && <div className="error viewer-error">{err}</div>}
      <div className="viewer-body">
        {webUrl ? (
          <div className="browser-slot" ref={slot} />
        ) : item.kind === "web" ? (
          <div className="viewer-empty" ref={slot}>
            <p className="muted">Search the web or type an address above. Links in Claude’s replies open here too.</p>
            <button className="btn" onClick={pickFile}>Open a file…</button>
          </div>
        ) : (
          <div className="viewer-doc" ref={slot}>
            {file?.kind === "markdown" && <Markdown text={file.text} />}
            {file?.kind === "text" && <pre className="viewer-text">{file.text}</pre>}
            {file?.kind === "docx" && (docx ? <Docx html={docx} /> : <p className="muted">Opening the document…</p>)}
            {file?.kind === "other" && <p className="muted">Engram can’t show this kind of file. Use “Open in app” to see it.</p>}
          </div>
        )}
      </div>
    </aside>
  );
}

/** A Word document as HTML, in a frame that runs no scripts, styled like the app. */
function Docx({ html }: { html: string }) {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  const doc = `<!doctype html><meta charset="utf-8"><style>
    body { margin: 0; padding: 8px 4px; font: 15px/1.7 "Geist Sans", system-ui, sans-serif; color: ${v("--text")}; background: ${v("--bg")}; }
    img { max-width: 100%; } table { border-collapse: collapse; } td, th { border: 1px solid ${v("--line-strong")}; padding: 4px 8px; }
    a { color: inherit; pointer-events: none; }
  </style>${html}`;
  return <iframe className="docx-frame" title="Document" sandbox="" srcDoc={doc} />;
}
