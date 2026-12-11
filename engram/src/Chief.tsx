import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, errText, Event, Session } from "./api";
import { Composer, EventView, groupTools, StatusLine, ToolRow } from "./SessionView";

/** Chief's conversation, in a panel on the right of every screen. */
export default function ChiefPanel({ chief, onOpen, onClose }: { chief: Session; onOpen: (id: number) => void; onClose: () => void }) {
  const [events, setEvents] = useState<Event[]>([]);
  const [text, setText] = useState("");
  const [err, setErr] = useState("");
  const bottom = useRef<HTMLDivElement>(null);
  const busy = chief.status === "running" || chief.status === "needs_you";

  useEffect(() => {
    api.getEvents(chief.id).then(setEvents);
    const un = listen<Event>("event", ({ payload }) => {
      if (payload.session_id !== chief.id) return;
      setEvents((all) => {
        const i = all.findIndex((e) => e.id === payload.id);
        return i < 0 ? [...all, payload] : all.map((e) => (e.id === payload.id ? payload : e));
      });
    });
    return () => void un.then((f) => f());
  }, [chief.id]);
  useEffect(() => { bottom.current?.scrollIntoView({ block: "end" }); }, [events.length, events[events.length - 1]]);

  const run = (p: Promise<unknown>) => p.then(() => setErr("")).catch((e) => setErr(errText(e)));
  const send = () => {
    if (!text.trim() || busy) return;
    const t = text;
    setText("");
    api.sendPrompt(chief.id, t).catch((e) => { setErr(errText(e)); setText(t); });
  };

  return (
    <aside className="chief" aria-label="Chief">
      <header className="chief-head">
        <div>
          <h2>Chief</h2>
          <span className="faint">Plans work and runs it in sessions</span>
        </div>
        <button className="icon-btn" aria-label="Close Chief" title="Close (⌘J)" onClick={onClose}>
          <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><path d="M3 3l8 8M11 3l-8 8" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" /></svg>
        </button>
      </header>
      <div className="chief-convo">
        {events.length === 0 && (
          <p className="muted">Tell Chief what you want done. It starts sessions on your board, keeps an eye on them and tells you when they finish or need you.</p>
        )}
        {groupTools(events).map((g) =>
          Array.isArray(g) ? (
            <div className="tools" key={g[0].id}>{g.map((t) => <ToolRow key={t.id} tool={t} />)}</div>
          ) : (
            <EventView key={g.id} ev={g} onOpenSession={onOpen} onAnswer={(optionId) => run(api.respondPermission(g.id, optionId))} />
          ),
        )}
        <div ref={bottom} />
      </div>
      <div className="chief-foot">
        {chief.status !== "todo" && <StatusLine session={chief} onDone={() => run(api.setStatus(chief.id, "done"))} />}
        {err && <div className="error">{err}</div>}
        <Composer text={text} setText={setText} placeholder="Ask Chief…" busy={busy} autoFocus onError={setErr}
          onSend={send} onStop={() => run(api.cancel(chief.id))} />
      </div>
    </aside>
  );
}
