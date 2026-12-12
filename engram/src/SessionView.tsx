import { useEffect, useId, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, errText, Event, FileDiff, Mode, MODE_LABEL, Product, Session, SessionDest, Status, Workspace } from "./api";
import Markdown from "./Markdown";
import { MenuItem, MoreMenu } from "./Menu";
import { DiffView, shortPath } from "./Diff";
import { MicButton } from "./Dictate";

interface Props {
  session: Session; product?: Product; workspace?: Workspace; parent?: Session; subs: Session[];
  onBack: () => void; onOpen: (id: number) => void; onMove: () => void; menu: MenuItem[];
}

export default function SessionView({ session, product, workspace, parent, subs, onBack, onOpen, onMove, menu }: Props) {
  const [events, setEvents] = useState<Event[]>([]);
  const [text, setText] = useState(session.draft);
  const [err, setErr] = useState("");
  const bottom = useRef<HTMLDivElement>(null);
  const [showChanges, setShowChanges] = useState(false);
  // Every file change in this session, oldest first: what "Review changes" shows.
  const changes: FileDiff[] = events.flatMap((e) => (e.kind === "tool" ? e.payload.diffs ?? [] : []));
  const busy = session.status === "running" || session.status === "needs_you";

  useEffect(() => {
    api.getEvents(session.id).then(setEvents);
    const un = listen<Event>("event", ({ payload }) => {
      if (payload.session_id !== session.id) return;
      setEvents((all) => {
        const i = all.findIndex((e) => e.id === payload.id);
        return i < 0 ? [...all, payload] : all.map((e) => (e.id === payload.id ? payload : e));
      });
    });
    return () => void un.then((f) => f());
  }, [session.id]);

  useEffect(() => { bottom.current?.scrollIntoView({ block: "end" }); }, [events.length, events[events.length - 1]]);

  const run = (p: Promise<unknown>) => p.then(() => setErr("")).catch((e) => setErr(errText(e)));
  const send = () => {
    if (!text.trim() || busy) return;
    const t = text;
    setText("");
    api.sendPrompt(session.id, t).catch((e) => { setErr(errText(e)); setText(t); });
  };

  return (
    <div className="session">
      <header className="session-head">
        <BackButton onClick={onBack} />
        <div className="session-title">
          <div className="crumbs">
            {workspace ? `${workspace.name} / ${product?.name ?? "No folder"}` : "Free session"}
            {parent && <> / <button className="crumb-link" onClick={() => onOpen(parent.id)}>{parent.title}</button></>}
            {session.role === "dispatched" && <> · started by Chief</>}
          </div>
          <h1>{session.title}</h1>
        </div>
        {changes.length > 0 && (
          <button className="btn" onClick={() => setShowChanges(true)}>
            Changes <span className="badge">{new Set(changes.map((d) => d.path)).size}</span>
          </button>
        )}
        {!product && !busy && <button className="btn" onClick={onMove}>Move to product</button>}
        <MoreMenu label="Session options" items={menu} />
      </header>

      {subs.length > 0 && (
        <div className="subs">
          <span>Sub-sessions</span>
          {subs.map((s) => (
            <button key={s.id} className="sub-chip" onClick={() => onOpen(s.id)}>
              <span className={`dot ${s.status}`} />{s.title}
            </button>
          ))}
        </div>
      )}

      <div className="convo">
        <div className="convo-inner">
          {events.length === 0 && (
            <p className="muted">
              {product ? <>Claude works in <span className="mono">{product.repo_path}</span></> : "No folder yet: Claude works in a scratch folder until you move this session"}{workspace ? ` with ${workspace.name}’s memory` : ""}.
            </p>
          )}
          {groupTools(events).map((g) =>
            Array.isArray(g) ? (
              <div className="tools" key={g[0].id}>
                {g.map((t) => <ToolRow key={t.id} tool={t} root={product?.repo_path} />)}
              </div>
            ) : (
              <EventView key={g.id} ev={g} onOpenSession={onOpen} onAnswer={(optionId) => run(api.respondPermission(g.id, optionId))} />
            ),
          )}
          <div ref={bottom} />
        </div>
      </div>

      <div className="composer-wrap">
        <StatusLine session={session} onDone={() => run(api.setStatus(session.id, "done"))}
          onReview={changes.length > 0 ? () => setShowChanges(true) : undefined} />
        {err && <div className="error">{err}</div>}
        <Composer text={text} setText={setText} placeholder="Reply to Claude…" busy={busy} onError={setErr}
          onSend={send} onStop={() => run(api.cancel(session.id))}>
          <select className="mode" aria-label="Permission mode" value={session.mode} onChange={(e) => run(api.setMode(session.id, e.target.value as Mode))}>
            {(Object.keys(MODE_LABEL) as Mode[]).map((m) => <option key={m} value={m}>{MODE_LABEL[m]}</option>)}
          </select>
        </Composer>
      </div>
      {showChanges && (
        <div className="drawer-scrim" onMouseDown={(e) => e.target === e.currentTarget && setShowChanges(false)}
          onKeyDown={(e) => e.key === "Escape" && setShowChanges(false)}>
          <aside className="drawer" role="dialog" aria-label="Changes in this session">
            <header className="drawer-head">
              <h2>Changes</h2>
              <span className="muted">{new Set(changes.map((d) => d.path)).size} files · {changes.length} edits</span>
              <button className="icon-btn" autoFocus aria-label="Close" onClick={() => setShowChanges(false)}>
                <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><path d="M3 3l8 8M11 3l-8 8" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" /></svg>
              </button>
            </header>
            <div className="drawer-body">
              {changes.map((d, i) => <DiffView key={i} diff={d} root={product?.repo_path} />)}
            </div>
          </aside>
        </div>
      )}
    </div>
  );
}

/** Where the session stands, right above the message box: the one place to look for "is Claude still going?". */
export function StatusLine({ session, onDone, onReview }: { session: Session; onDone: () => void; onReview?: () => void }) {
  const label: Record<Status, string> = {
    todo: "Not started: send a message to start",
    running: "Claude is working",
    needs_you: "Waiting for your answer above",
    review: "Ready for review",
    done: "Done",
  };
  // While running, activity is what Claude is doing now; otherwise it explains how the last turn ended.
  const detail = session.activity && session.activity !== label[session.status] ? session.activity : "";
  return (
    <div className={`status-line ${session.status}`} role="status">
      <span className={`dot ${session.status}`} />
      <span className="status-label">{label[session.status]}</span>
      {detail && <span className="status-detail">{detail}</span>}
      {session.status === "review" && (
        <span className="status-actions">
          {onReview && <button className="btn small" onClick={onReview}>Review changes</button>}
          <button className="btn small" onClick={onDone}>Mark done</button>
        </span>
      )}
    </div>
  );
}

function BackButton({ onClick }: { onClick: () => void }) {
  return (
    <button className="icon-btn" aria-label="Back to board" onClick={onClick}>
      <svg width="18" height="18" viewBox="0 0 20 20" aria-hidden="true"><path d="M12 4l-6 6 6 6" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" /></svg>
    </button>
  );
}

/** The message box. Its main button is Send, or Stop while Claude is working. */
export function Composer({ text, setText, placeholder, busy, onSend, onStop, onError, autoFocus, children }: {
  text: string; setText: (t: string) => void; placeholder: string; busy: boolean;
  onSend: () => void; onStop?: () => void; onError: (msg: string) => void; autoFocus?: boolean; children?: React.ReactNode;
}) {
  const id = useId(); // Chief's panel and a session can both show a message box.
  return (
    <div className="composer">
      <label htmlFor={id} className="sr-only">Message</label>
      <textarea id={id} rows={2} autoFocus={autoFocus} value={text} placeholder={placeholder}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); if (!busy) onSend(); } }} />
      <div className="row">
        {children}
        <MicButton onError={onError} onText={(t) => setText(text.trim() ? `${text.trimEnd()} ${t}` : t)} />
        {busy && onStop ? (
          <button className="send stop" aria-label="Stop Claude" title="Stop" onClick={onStop}>
            <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><rect x="2" y="2" width="10" height="10" rx="2" fill="currentColor" /></svg>
          </button>
        ) : (
          <button className="send" aria-label="Send" title="Send" disabled={!text.trim() || busy} onClick={onSend}>
            <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 13V3M3.5 7.5L8 3l4.5 4.5" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" /></svg>
          </button>
        )}
      </div>
    </div>
  );
}

type ToolEvent = Extract<Event, { kind: "tool" }>;

/** One tool call. Edits with file changes open to show them. */
export function ToolRow({ tool, root }: { tool: ToolEvent; root?: string }) {
  const [open, setOpen] = useState(false);
  const p = tool.payload;
  const diffs = p.diffs ?? [];
  const status = (
    <span className="st" style={{ color: p.status === "failed" ? "var(--removed)" : p.status === "completed" ? "var(--done)" : "var(--running)" }}>
      {TOOL_STATUS[p.status ?? ""] ?? "working"}
    </span>
  );
  const label = <><span className="kind">{p.kind && p.kind !== "other" ? p.kind : "tool"}</span><span className="t">{diffs.length ? shortPath(diffs[0].path, root) : p.title}</span></>;
  if (!diffs.length) return <div className="tool">{label}{status}</div>;
  return (
    <div className="tool-wrap">
      <button className="tool tool-open" aria-expanded={open} onClick={() => setOpen(!open)}>
        <svg className="chev" width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M3 2l4 3-4 3" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" /></svg>
        {label}{status}
      </button>
      {open && <div className="tool-diffs">{diffs.map((d, i) => <DiffView key={i} diff={d} root={root} />)}</div>}
    </div>
  );
}
const TOOL_STATUS: Record<string, string> = { completed: "done", failed: "failed", in_progress: "working", pending: "waiting" };

/** Consecutive tool calls render as one compact box. */
export function groupTools(events: Event[]): (Event | ToolEvent[])[] {
  const out: (Event | ToolEvent[])[] = [];
  for (const e of events) {
    const last = out[out.length - 1];
    if (e.kind === "tool") Array.isArray(last) ? last.push(e) : out.push([e]);
    else out.push(e);
  }
  return out;
}

export function EventView({ ev, onAnswer, onOpenSession }: { ev: Event; onAnswer: (optionId: string) => void; onOpenSession?: (id: number) => void }) {
  switch (ev.kind) {
    case "user":
      // Engram's own update to Chief about a session it started.
      if (ev.payload.auto) return <details className="msg-update"><summary>Update from Engram</summary><div>{ev.payload.text}</div></details>;
      return <div className="msg-user">{ev.payload.text}</div>;
    case "agent": return <Markdown text={ev.payload.text} onOpenSession={onOpenSession} />;
    case "error": return <div className="msg-error">{ev.payload.text}</div>;
    case "moved": return <div className="faint" style={{ fontSize: 12, textAlign: "center" }}>Moved to {ev.payload.product}{ev.payload.path && <> · <span className="mono">{ev.payload.path}</span></>}</div>;
    case "imported": return <div className="faint" style={{ fontSize: 12, textAlign: "center" }}>Imported from {ev.payload.from} · <span className="mono">{ev.payload.cwd}</span>{ev.payload.handover ? ". Your next message hands this conversation to Claude." : ""}</div>;
    case "plan":
      return (
        <div className="plan">
          <b>Plan</b>
          {ev.payload.entries.map((p, i) => (
            <span key={i} className={p.status === "completed" ? "faint" : undefined}>{p.status === "completed" ? "✓" : "○"} {p.content}</span>
          ))}
        </div>
      );
    case "permission":
      return (
        <div className="perm">
          <div>Claude wants to: <b>{ev.payload.title}</b></div>
          {ev.payload.answer ? (
            <div className="muted">You chose: {ev.payload.answer}</div>
          ) : (
            <div className="opts">
              {ev.payload.options.map((o) => (
                <button key={o.optionId} className={`btn small ${o.kind === "allow_once" ? "allow" : ""}`} onClick={() => onAnswer(o.optionId)}>{o.name}</button>
              ))}
            </div>
          )}
        </div>
      );
    default: return null;
  }
}

/** A session that does not exist yet: the first message creates it, and its title comes from that message. */
export function DraftSession({ dest, onBack, onCreated }: { dest: SessionDest; onBack: () => void; onCreated: (s: Session) => void }) {
  const [text, setText] = useState("");
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const create = (start: boolean) => {
    if (!text.trim() || busy) return;
    setBusy(true);
    api.createSession(dest.workspaceId, dest.productId, dest.parentId, "", text, start)
      .then(onCreated)
      .catch((e) => { setErr(errText(e)); setBusy(false); });
  };
  return (
    <div className="session">
      <header className="session-head">
        <BackButton onClick={onBack} />
        <div className="session-title">
          <div className="crumbs">{dest.label}</div>
          <h1>New session</h1>
        </div>
      </header>
      <div className="convo">
        <div className="convo-inner draft-hint">
          <p className="muted">Say what you want to work on. Claude starts as soon as you send, and the session is named from your message.</p>
        </div>
      </div>
      <div className="composer-wrap">
        {err && <div className="error">{err}</div>}
        <Composer text={text} setText={setText} placeholder="What do you want to work on?" busy={busy} autoFocus onError={setErr} onSend={() => create(true)}>
          <button className="btn small ghost" disabled={busy || !text.trim()} onClick={() => create(false)}>Save to To do</button>
        </Composer>
      </div>
    </div>
  );
}
