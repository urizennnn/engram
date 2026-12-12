import { useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { api, errText, Product, Session, SessionDest, Settings, Status, STATUS_LABEL, Todo, Workspace } from "./api";
import SettingsPanel, { applyTheme } from "./SettingsPanel";
import SessionView, { DraftSession } from "./SessionView";
import { Alert, alertFor, notifyOS, Target, onNotificationClick, onReturnFromNotification, REMIND_AFTER_MIN, remindersDue } from "./alerts";
import { MenuItem, MenuList, MoreMenu, useDismiss } from "./Menu";
import { ImportDialog } from "./Import";
import MemoryPanel from "./Memory";
import ChiefPanel from "./Chief";
import Viewer, { ViewerItem } from "./Viewer";
import { blankTodo, TodoCard, TodoDialog } from "./Todo";
import { ask } from "@tauri-apps/plugin-dialog";

const COLUMNS: Status[] = ["todo", "running", "needs_you", "review", "done"];
const EMPTY: Record<Status, string> = {
  todo: "Press + to add a session or to-do", running: "Nothing running", needs_you: "Nothing waiting on you",
  review: "Nothing to review", done: "Nothing done yet",
};

/** "just now", "5m ago", "3h ago", "2d ago" from a unix time in seconds. */
export function ago(t: number) {
  const m = Math.floor((Date.now() / 1000 - t) / 60);
  if (m < 1) return "just now";
  if (m < 60) return `${m}m ago`;
  if (m < 60 * 24) return `${Math.floor(m / 60)}h ago`;
  return `${Math.floor(m / 1440)}d ago`;
}

export function Logo() {
  return (
    <svg width="18" height="18" viewBox="0 0 48 48" aria-hidden="true">
      <circle cx="24" cy="24" r="13" fill="none" stroke="var(--text)" strokeWidth="5" />
      <circle cx="33.2" cy="14.8" r="6" fill="var(--running)" stroke="var(--bg)" strokeWidth="3.5" />
    </svg>
  );
}

type Kind = "workspace" | "product" | "session";
type Dialog = null | "workspace" | "memory" | "settings" | "import" | { kind: "product"; workspace: Workspace } | { kind: "move"; sessionId: number } | { kind: "rename"; what: Kind; id: number; name: string } | { kind: "todo"; todo: Todo };

export default function App() {
  const [workspaces, setWorkspaces] = useState<Workspace[]>([]);
  const [products, setProducts] = useState<Product[]>([]);
  const [sessions, setSessions] = useState<Session[]>([]);
  const [todos, setTodos] = useState<Todo[]>([]);
  const todosRef = useRef(todos);
  todosRef.current = todos;
  const putTodo = (t: Todo) => setTodos((all) => [t, ...all.filter((x) => x.id !== t.id)]);
  const [loaded, setLoaded] = useState(false);
  // null: the Free view, sessions that belong to no workspace.
  const [wsId, setWsId] = useState<number | null>(null);
  const [productId, setProductId] = useState<number | null>(null);
  const [openId, setOpenId] = useState<number | null>(null);
  const [dialog, setDialog] = useState<Dialog>(null);
  const reloadRef = useRef<() => unknown>(() => {});
  // A new session that has no row yet; the first message creates it.
  const [draft, setDraft] = useState<SessionDest | null>(null);
  const [toast, setToast] = useState<Alert | null>(null);
  const [switcher, setSwitcher] = useState(false);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [chiefOpen, setChiefOpen] = useState(false);
  const [viewer, setViewer] = useState<ViewerItem | null>(null);
  useEffect(() => {
    const on = (e: Event) => setViewer((e as CustomEvent<ViewerItem>).detail);
    window.addEventListener("engram-view", on);
    return () => window.removeEventListener("engram-view", on);
  }, []);
  // The listeners outlive renders, so they read Chief's id and panel through refs.
  const chiefRef = useRef<number | null>(null);
  const chiefOpenRef = useRef(false);
  const toggleChief = async () => {
    if (chiefRef.current === null) {
      const c = await api.chiefSession();
      chiefRef.current = c.id;
      setSessions((all) => (all.some((s) => s.id === c.id) ? all : [c, ...all]));
    }
    setChiefOpen((v) => !v);
  };
  const toggleRef = useRef(toggleChief);
  toggleRef.current = toggleChief;
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (e.key === "k" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); setSwitcher((v) => !v); }
      if (e.key === "j" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); void toggleRef.current(); }
      if (e.key === "l" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); setViewer({ kind: "web", url: "" }); }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, []);
  // The listener outlives renders, so it reads these through refs.
  const statusOf = useRef(new Map<number, Status>());
  const openRef = useRef<number | null>(null);
  // Sessions waiting on you (needs you, or review) that you have not opened since: when they started waiting, and reminders sent.
  const waiting = useRef(new Map<number, { alert: Alert; since: number; sent: number }>());
  const looking = (id: number) => openRef.current === id || (chiefOpenRef.current && chiefRef.current === id);
  const tell = (a: Alert) => {
    // In front: a toast, unless you are already looking at that session. Behind: a system notification.
    if (!document.hasFocus()) notifyOS(a).catch(() => setToast(a));
    else if (a.target.kind === "todo" || !looking(a.target.id)) setToast(a);
  };
  // Chief lives in the panel, every other session on the main screen.
  const show = (id: number) => {
    if (id === chiefRef.current) { setChiefOpen(true); return; }
    setDraft(null);
    setOpenId(id);
  };
  // A to-do opens in its board, with its dialog.
  const showTarget = (t: Target) => {
    if (t.kind === "session") return show(t.id);
    const todo = todosRef.current.find((x) => x.id === t.id);
    if (!todo) return;
    setDraft(null); setOpenId(null); setWsId(todo.workspace_id); setProductId(null);
    setDialog({ kind: "todo", todo });
  };
  // Due to-dos: one reminder at the due time (or when Engram next opens), then never again for that date.
  const fired = useRef(new Set<number>());
  const remindDue = () => {
    for (const t of todosRef.current) {
      if (t.done || t.reminded || t.due_at === null || t.due_at * 1000 > Date.now() || fired.current.has(t.id)) continue;
      fired.current.add(t.id);
      tell({ target: { kind: "todo", id: t.id }, status: "todo", title: t.title, body: t.note.split("\n")[0] || "Due now" });
      api.saveTodo({ ...t, reminded: true }).then(putTodo).finally(() => fired.current.delete(t.id));
    }
  };

  useEffect(() => {
    api.getSettings().then((s) => { setSettings(s); applyTheme(s.theme); });
    api.listAll().then((d) => {
      setWorkspaces(d.workspaces);
      setProducts(d.products);
      setSessions(d.sessions);
      setTodos(d.todos);
      todosRef.current = d.todos;
      remindDue();
      d.sessions.forEach((s) => statusOf.current.set(s.id, s.status));
      chiefRef.current = d.sessions.find((s) => s.role === "chief")?.id ?? null;
      setWsId(d.workspaces[0]?.id ?? null);
      setLoaded(true);
    });
    const un = listen<Session>("session", ({ payload }) => {
      const a = alertFor(statusOf.current.get(payload.id), payload);
      statusOf.current.set(payload.id, payload.status);
      if (a) tell(a);
      if (a && a.status !== "done" && !looking(payload.id)) waiting.current.set(payload.id, { alert: a, since: Date.now(), sent: 0 });
      if (payload.status !== "needs_you" && payload.status !== "review") waiting.current.delete(payload.id);
      setSessions((all) => [payload, ...all.filter((s) => s.id !== payload.id)]);
    });
    // Chief changed workspaces or sessions: load everything again.
    const unChanged = listen("changed", () => reloadRef.current());
    const unClick = onNotificationClick(showTarget);
    // Native macOS banners report no click: clicking one brings Engram forward, which opens what it was about.
    const unReturn = onReturnFromNotification(showTarget);
    // shortcut: reminders live in memory, so they reset when Engram restarts; persist them if that matters.
    const tick = setInterval(() => {
      remindDue();
      for (const [id, w] of waiting.current) {
        if (looking(id) && document.hasFocus()) { waiting.current.delete(id); continue; }
        if (remindersDue(w.since, w.sent, Date.now()) <= 0) continue;
        w.sent += 1;
        const mins = REMIND_AFTER_MIN[w.sent - 1];
        const ago = mins >= 60 ? `${mins / 60} hour${mins >= 120 ? "s" : ""}` : `${mins} minutes`;
        tell({ ...w.alert, body: `Still waiting for you (${ago}): ${w.alert.body}` });
      }
    }, 30000);
    return () => { void un.then((f) => f()); void unChanged.then((f) => f()); void unClick.then((l) => l.unregister()); void unReturn.then((f) => f()); clearInterval(tick); };
  }, []);
  useEffect(() => {
    openRef.current = openId;
    if (openId !== null) waiting.current.delete(openId); // Opening a session counts as coming back to it.
  }, [openId]);
  useEffect(() => {
    chiefOpenRef.current = chiefOpen;
    if (chiefOpen && chiefRef.current !== null) waiting.current.delete(chiefRef.current);
  }, [chiefOpen]);
  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), 8000);
    return () => clearTimeout(t);
  }, [toast]);

  const ws = workspaces.find((w) => w.id === wsId) ?? null;
  const wsProducts = products.filter((p) => p.workspace_id === wsId);
  const product = products.find((p) => p.id === productId) ?? null;
  const board = sessions.filter((s) => s.role !== "chief");
  const chief = sessions.find((s) => s.role === "chief");
  const visible = board.filter((s) => s.workspace_id === wsId && (productId === null || s.product_id === productId));
  const visibleTodos = todos.filter((t) => t.workspace_id === wsId && (productId === null || t.product_id === productId));
  // Open to-dos with a date come first, soonest first; the rest by last change.
  const openTodos = visibleTodos.filter((t) => !t.done).sort((a, b) => (a.due_at ?? Infinity) - (b.due_at ?? Infinity) || b.updated_at - a.updated_at);
  const doneTodos = visibleTodos.filter((t) => t.done);
  const overdue = openTodos.filter((t) => t.due_at !== null && t.due_at * 1000 <= Date.now()).length;
  const placeOf = (t: Todo) => products.find((p) => p.id === t.product_id)?.name ?? (t.workspace_id ? workspaces.find((w) => w.id === t.workspace_id)?.name ?? "" : "Free");
  const byId = useMemo(() => new Map(sessions.map((s) => [s.id, s])), [sessions]);
  const open_ = openId !== null ? byId.get(openId) : undefined;
  const openWs = open_ ? workspaces.find((w) => w.id === open_.workspace_id) : undefined;
  const go = (id: number | null) => { setWsId(id); setProductId(null); setOpenId(null); setDraft(null); };
  const openSession = show;
  const reload = () => api.listAll().then((d) => { setWorkspaces(d.workspaces); setProducts(d.products); setSessions(d.sessions); setTodos(d.todos); });
  reloadRef.current = reload;

  // Deleting asks first and says what goes; folders and memory notes on disk always stay.
  const remove = async (what: Kind, id: number, name: string) => {
    const n = what === "workspace" ? sessions.filter((s) => s.workspace_id === id).length
      : what === "session" ? 1 + sessions.filter((s) => s.parent_id === id).length : 0;
    const detail = what === "workspace" ? `Its products and ${n} ${n === 1 ? "session" : "sessions"} will be deleted from Engram.`
      : what === "product" ? "Its sessions stay in the workspace without a folder."
      : n > 1 ? "Its conversation and sub-sessions will be deleted." : "Its conversation will be deleted.";
    const ok = await ask(`${detail} Files and memory notes on disk are kept.`, { title: `Delete “${name}”?`, kind: "warning", okLabel: "Delete" });
    if (!ok) return;
    await api.delete(what, id);
    if (what === "workspace") go(null);
    if (what === "product") setProductId(null);
    if (what === "session") { setOpenId(null); setSessions((all) => all.filter((s) => s.id !== id && s.parent_id !== id)); }
    reload();
  };
  const renameTo = (what: Kind, id: number) => async (name: string) => {
    await api.rename(what, id, name);
    if (what !== "session") reload();
  };

  // The + menu offers what fits where you are: free, in a workspace (and product), or in a session.
  const newWorkspace: MenuItem = { label: "New workspace", sub: "Group products for one organisation", run: () => setDialog("workspace") };
  const newProduct = (w: Workspace): MenuItem => ({ label: "New product", sub: `in ${w.name}`, run: () => setDialog({ kind: "product", workspace: w }) });
  const importItem: MenuItem = { label: "Import sessions", sub: "From Claude Code and Codex", run: () => setDialog("import") };
  let plus: MenuItem[];
  if (open_) {
    const sub: MenuItem = { label: "New session", sub: `inside “${open_.title}”`,
      run: () => setDraft({ workspaceId: null, productId: null, parentId: open_.id, label: `Inside “${open_.title}”` }) };
    plus = openWs ? [newProduct(openWs), sub] : [newWorkspace, sub];
  } else if (ws) {
    const where = product ? `in ${product.name}` : `in ${ws.name}, no folder yet`;
    plus = [newProduct(ws), { label: "New to-do", sub: product ? `in ${product.name}` : `in ${ws.name}`, run: () => setDialog({ kind: "todo", todo: blankTodo(ws.id, product?.id ?? null) }) },
      { label: "New session", sub: where,
      run: () => { setOpenId(null); setDraft({ workspaceId: ws.id, productId: product?.id ?? null, parentId: null, label: product ? `${ws.name} / ${product.name}` : `${ws.name} / No folder yet` }); } }];
  } else {
    plus = [newWorkspace, { label: "New to-do", sub: "Not in any workspace", run: () => setDialog({ kind: "todo", todo: blankTodo(null, null) }) },
      { label: "New free session", sub: "Not in any workspace",
      run: () => { setOpenId(null); setDraft({ workspaceId: null, productId: null, parentId: null, label: "Free session" }); } }];
  }
  plus = [...plus, importItem];

  const counts = (st: Status) => visible.filter((s) => s.status === st).length;
  const summary = ws && wsProducts.length === 0 && visible.length === 0
    ? "Press + to add this workspace’s first product, or start a session"
    : [
        ws ? null : "Sessions that don’t belong to any workspace",
        ws ? `${wsProducts.length} ${wsProducts.length === 1 ? "product" : "products"}` : null,
        counts("running") ? `${counts("running")} running` : null,
        counts("needs_you") ? `${counts("needs_you")} ${counts("needs_you") === 1 ? "needs" : "need"} you` : null,
        counts("review") ? `${counts("review")} to review` : null,
        overdue ? `${overdue} overdue` : null,
      ].filter(Boolean).join(" · ");
  const current = open_ ? (open_.workspace_id ?? null) : wsId;
  // Up to MAX_TABS workspaces get a tab; the one you are in always does. The rest are in the switcher.
  const MAX_TABS = 4;
  let tabbed = workspaces.slice(0, MAX_TABS);
  const cur = workspaces.find((w) => w.id === current);
  if (cur && !tabbed.includes(cur)) tabbed = [...tabbed.slice(0, MAX_TABS - 1), cur];
  const topbar = (
    <header className="topbar">
      <div className="brand"><Logo />Engram</div>
      <nav className="tabs" aria-label="Workspaces">
        <button className="tab" aria-current={current === null ? "page" : undefined} onClick={() => go(null)}>Free</button>
        {tabbed.map((w) => (
          <button key={w.id} className="tab" aria-current={current === w.id ? "page" : undefined} onClick={() => go(w.id)}>{w.name}</button>
        ))}
        {workspaces.length > tabbed.length && (
          <button className="tab" aria-haspopup="dialog" onClick={() => setSwitcher(true)}>More ▾</button>
        )}
      </nav>
      <button className="kbd-hint" onClick={() => setSwitcher(true)} aria-label="Switch workspace">
        Switch <kbd>⌘K</kbd>
      </button>
      <button className="btn chief-btn" aria-pressed={viewer !== null} onClick={() => setViewer(viewer ? null : { kind: "web", url: "" })}>
        Web <kbd>⌘L</kbd>
      </button>
      <button className="btn chief-btn" aria-pressed={chiefOpen} onClick={() => void toggleChief()}>
        {chief && (chief.status === "running" || chief.status === "needs_you") && <span className={`dot ${chief.status}`} />}
        Chief <kbd>⌘J</kbd>
      </button>
      <button className="icon-btn" aria-label="Settings" onClick={() => setDialog("settings")}>
        <svg width="17" height="17" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
          <circle cx="12" cy="12" r="3" />
          <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" />
        </svg>
      </button>
    </header>
  );

  let body;
  if (!loaded) body = null;
  else if (draft) {
    body = <DraftSession key={JSON.stringify(draft)} dest={draft} onBack={() => setDraft(null)} onCreated={(s) => {
      // The "session" event may arrive after this reply, so add it now unless the event got here first.
      setSessions((all) => (all.some((x) => x.id === s.id) ? all : [s, ...all]));
      openSession(s.id);
    }} />;
  } else if (open_) {
    body = (
      <SessionView key={open_.id} session={open_} product={products.find((p) => p.id === open_.product_id)}
        workspace={openWs}
        onMove={() => setDialog({ kind: "move", sessionId: open_.id })}
        parent={open_.parent_id ? byId.get(open_.parent_id) : undefined}
        subs={sessions.filter((s) => s.parent_id === open_.id)}
        onBack={() => setOpenId(null)} onOpen={openSession}
        menu={[
          { label: "Rename session", run: () => setDialog({ kind: "rename", what: "session", id: open_.id, name: open_.title }) },
          { label: "Delete session", danger: true, run: () => remove("session", open_.id, open_.title) },
        ]} />
    );
  } else {
    body = (
      <main className="board-wrap">
        <header className="board-head">
          <div className="head-text">
            <h1>{ws ? ws.name : "Free sessions"}</h1>
            <p className="sub">{summary}</p>
          </div>
          {ws && (
            <div className="head-actions">
              <button className="btn" onClick={() => setDialog("memory")}>Memory</button>
              <MoreMenu label={`${ws.name} options`} items={[
                { label: "Rename workspace", run: () => setDialog({ kind: "rename", what: "workspace", id: ws.id, name: ws.name }) },
                ...(product ? [
                  { label: `Rename ${product.name}`, sub: "Product", run: () => setDialog({ kind: "rename", what: "product", id: product.id, name: product.name }) },
                  { label: `Delete ${product.name}`, sub: "Product", danger: true, run: () => remove("product", product.id, product.name) },
                ] : []),
                { label: "Delete workspace", danger: true, run: () => remove("workspace", ws.id, ws.name) },
              ]} />
            </div>
          )}
        </header>
        {ws && wsProducts.length > 0 && (
          <div className="filters" role="group" aria-label="Products">
            <button className="chip" aria-pressed={productId === null} onClick={() => setProductId(null)}>All products</button>
            {wsProducts.map((p) => (
              <button key={p.id} className="chip" aria-pressed={productId === p.id} onClick={() => setProductId(p.id)}>{p.name}</button>
            ))}
          </div>
        )}
        <div className="board">
          {COLUMNS.map((status) => {
            const cards = visible.filter((s) => s.status === status);
            const todoCards = status === "todo" ? openTodos : status === "done" ? doneTodos : [];
            return (
              <section className={`col ${status}`} key={status} aria-label={STATUS_LABEL[status]}>
                <h2><span className={`dot ${status}`} />{STATUS_LABEL[status]}<span className="count">{cards.length + todoCards.length}</span></h2>
                <div className="cards">
                  {cards.length + todoCards.length === 0 && <div className="col-empty">{EMPTY[status]}</div>}
                  {todoCards.map((t) => (
                    <TodoCard key={`t${t.id}`} todo={t} place={placeOf(t)} onOpen={() => setDialog({ kind: "todo", todo: t })}
                      onToggle={() => api.saveTodo({ ...t, done: !t.done }).then(putTodo)} />
                  ))}
                  {cards.map((s) => (
                    <button key={s.id} className={`card ${s.status}`} onClick={() => openSession(s.id)}>
                      <span className="card-top">
                        <span>{products.find((p) => p.id === s.product_id)?.name ?? (s.workspace_id ? "No folder" : "Free")}</span>
                        <span>{ago(s.updated_at)}</span>
                      </span>
                      <span className="title">{s.title}</span>
                      {s.parent_id && <span className="card-parent">↳ {byId.get(s.parent_id)?.title ?? "sub-session"}</span>}
                      {s.role === "dispatched" && <span className="card-parent">↳ Chief</span>}
                      {s.activity && <span className="activity">{s.activity}</span>}
                    </button>
                  ))}
                </div>
              </section>
            );
          })}
        </div>
      </main>
    );
  }

  return (
    <div className={`app${chiefOpen ? " chief-open" : ""}${viewer ? " viewer-open" : ""}`}>
      {topbar}
      <div className="main-row">
        {body}
        {viewer && <Viewer item={viewer} onItem={setViewer} onClose={() => setViewer(null)} />}
        {chiefOpen && chief && <ChiefPanel chief={chief} onOpen={show} onClose={() => setChiefOpen(false)} />}
      </div>
      {loaded && <Plus items={plus} />}
      {toast && (
        <div className="toast" role="status">
          <span className={`dot ${toast.status}`} />
          <div className="toast-text"><b>{toast.title}</b><span>{toast.body}</span></div>
          <button className="btn small" onClick={() => { showTarget(toast.target); setToast(null); }}>Open</button>
          <button className="icon-btn small" aria-label="Dismiss" onClick={() => setToast(null)}>
            <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" /></svg>
          </button>
        </div>
      )}
      {switcher && (
        <Switcher workspaces={workspaces} current={current} sessions={board} onClose={() => setSwitcher(false)}
          onPick={(id) => { go(id); setSwitcher(false); }} onNew={() => { setSwitcher(false); setDialog("workspace"); }} />
      )}
      {dialog === "import" && (
        <ImportDialog workspaces={workspaces} products={products} onClose={() => setDialog(null)} onDone={reload} />
      )}
      {dialog === "settings" && settings && (
        <SettingsPanel initial={settings} onSaved={setSettings} onClose={() => setDialog(null)} />
      )}
      {dialog && typeof dialog === "object" && dialog.kind === "todo" && (
        <TodoDialog key={dialog.todo.id} todo={dialog.todo} where={placeOf(dialog.todo) === "Free" ? "Not in any workspace" : `In ${placeOf(dialog.todo)}`}
          onSaved={putTodo} onClose={() => setDialog(null)}
          onDelete={async () => {
            const t = dialog.todo;
            if (!(await ask("This can’t be undone.", { title: `Delete “${t.title}”?`, kind: "warning", okLabel: "Delete" }))) return;
            await api.deleteTodo(t.id);
            setTodos((all) => all.filter((x) => x.id !== t.id));
            setDialog(null);
          }}
          onStart={async (t) => {
            // The to-do becomes the session: its text is the first message.
            const s = await api.createSession(t.workspace_id, t.product_id, null, t.title, [t.title, t.note.trim()].filter(Boolean).join("\n\n"), true);
            await api.deleteTodo(t.id);
            setTodos((all) => all.filter((x) => x.id !== t.id));
            setSessions((all) => (all.some((x) => x.id === s.id) ? all : [s, ...all]));
            setDialog(null);
            show(s.id);
          }} />
      )}
      {dialog === "memory" && ws && <MemoryPanel workspace={ws} product={product} onClose={() => setDialog(null)} />}
      {dialog && typeof dialog === "object" && dialog.kind === "rename" && (
        <RenameDialog what={dialog.what} name={dialog.name} onClose={() => setDialog(null)} onSave={renameTo(dialog.what, dialog.id)} />
      )}
      {dialog === "workspace" && (
        <NewWorkspace onClose={() => setDialog(null)} onCreated={(w) => { setWorkspaces((all) => [...all, w]); go(w.id); }} />
      )}
      {dialog && typeof dialog === "object" && dialog.kind === "product" && (
        <NewProduct workspace={dialog.workspace} onClose={() => setDialog(null)}
          onCreated={(p) => { setProducts((all) => [...all, p]); if (!open_) setProductId(p.id); }} />
      )}
      {dialog && typeof dialog === "object" && dialog.kind === "move" && byId.get(dialog.sessionId) && (() => {
        const s = byId.get(dialog.sessionId)!;
        return <MoveSession session={s} workspace={workspaces.find((w) => w.id === s.workspace_id)} workspaces={workspaces}
          products={s.workspace_id ? products.filter((p) => p.workspace_id === s.workspace_id) : products}
          onProduct={(p) => setProducts((all) => [...all, p])} onClose={() => setDialog(null)} />;
      })()}
    </div>
  );
}

function Plus({ items }: { items: MenuItem[] }) {
  const [isOpen, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useDismiss(ref, isOpen, () => setOpen(false));
  return (
    <div className="plus" ref={ref}>
      {isOpen && <MenuList items={items} className="plus-menu" onPick={() => setOpen(false)} />}
      <button className="plus-btn" aria-label="New" aria-haspopup="menu" aria-expanded={isOpen} onClick={() => setOpen(!isOpen)}>
        <svg width="20" height="20" viewBox="0 0 20 20" aria-hidden="true"><path d="M10 4v12M4 10h12" stroke="currentColor" strokeWidth="2" strokeLinecap="round" /></svg>
      </button>
    </div>
  );
}

/** Centered search over every workspace. Arrow keys move, Enter opens. */
function Switcher({ workspaces, current, sessions, onPick, onNew, onClose }: {
  workspaces: Workspace[]; current: number | null; sessions: Session[];
  onPick: (id: number | null) => void; onNew: () => void; onClose: () => void;
}) {
  const [q, setQ] = useState("");
  const [i, setI] = useState(0);
  const rows: { id: number | null; name: string }[] = [{ id: null, name: "Free" }, ...workspaces]
    .filter((w) => w.name.toLowerCase().includes(q.trim().toLowerCase()));
  const pick = (r?: { id: number | null }) => (r ? onPick(r.id) : q.trim() ? onNew() : undefined);
  const busy = (id: number | null) => sessions.filter((s) => s.workspace_id === id && (s.status === "running" || s.status === "needs_you")).length;
  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="switcher" role="dialog" aria-label="Switch workspace">
        <input className="switcher-input" autoFocus placeholder="Find a workspace…" value={q}
          onChange={(e) => { setQ(e.target.value); setI(0); }}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown") { e.preventDefault(); setI((v) => Math.min(v + 1, rows.length - 1)); }
            else if (e.key === "ArrowUp") { e.preventDefault(); setI((v) => Math.max(v - 1, 0)); }
            else if (e.key === "Enter") pick(rows[i]);
            else if (e.key === "Escape") onClose();
          }} />
        <div className="switcher-list" role="listbox" aria-label="Workspaces">
          {rows.map((r, n) => (
            <button key={r.id ?? "free"} role="option" aria-selected={n === i} className="switcher-row"
              onMouseEnter={() => setI(n)} onClick={() => pick(r)}>
              <span>{r.name}</span>
              {busy(r.id) > 0 && <span className="faint">{busy(r.id)} active</span>}
              {r.id === current && <span className="faint">Current</span>}
            </button>
          ))}
          {rows.length === 0 && <p className="faint switcher-none">No workspace called “{q}”.</p>}
        </div>
        <button className="switcher-new" onClick={onNew}>+ New workspace</button>
      </div>
    </div>
  );
}

function RenameDialog({ what, name, onClose, onSave }: { what: string; name: string; onClose: () => void; onSave: (name: string) => Promise<unknown> }) {
  const [value, setValue] = useState(name);
  const [err, setErr] = useState("");
  const submit = () => onSave(value).then(onClose).catch((e) => setErr(errText(e)));
  return (
    <Modal title={`Rename ${what}`} onClose={onClose}>
      <input className="field" autoFocus value={value} onFocus={(e) => e.target.select()}
        onChange={(e) => setValue(e.target.value)} onKeyDown={(e) => e.key === "Enter" && submit()} />
      {err && <div className="error">{err}</div>}
      <div className="actions"><button className="btn" onClick={onClose}>Cancel</button><button className="btn primary" disabled={!value.trim()} onClick={submit}>Rename</button></div>
    </Modal>
  );
}

export function Modal({ title, onClose, children, wide }: { title: string; onClose: () => void; children: React.ReactNode; wide?: boolean }) {
  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}
      onKeyDown={(e) => e.key === "Escape" && onClose()}>
      <div className={`dialog${wide ? " wide" : ""}`} role="dialog" aria-label={title}>
        <h2>{title}</h2>
        {children}
      </div>
    </div>
  );
}

function NewWorkspace({ onClose, onCreated }: { onClose: () => void; onCreated: (w: Workspace) => void }) {
  const [name, setName] = useState("");
  const [err, setErr] = useState("");
  const submit = () => api.createWorkspace(name).then((w) => { onCreated(w); onClose(); }).catch((e) => setErr(errText(e)));
  return (
    <Modal title="New workspace" onClose={onClose}>
      <label className="stack">Name<input className="field" autoFocus value={name} placeholder="e.g. Acme Corp"
        onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === "Enter" && submit()} /></label>
      {err && <div className="error">{err}</div>}
      <div className="actions"><button className="btn" onClick={onClose}>Cancel</button><button className="btn primary" onClick={submit}>Create</button></div>
    </Modal>
  );
}

function NewProduct({ workspace, onClose, onCreated }: { workspace: Workspace; onClose: () => void; onCreated: (p: Product) => void }) {
  const [name, setName] = useState("");
  const [path, setPath] = useState("");
  const [err, setErr] = useState("");
  const pick = async () => {
    const dir = await open({ directory: true, title: "Pick the product's folder" });
    if (typeof dir === "string") {
      setPath(dir);
      if (!name) setName(dir.split(/[\\/]/).filter(Boolean).pop() ?? "");
    }
  };
  const submit = () => api.createProduct(workspace.id, name, path).then((p) => { onCreated(p); onClose(); }).catch((e) => setErr(errText(e)));
  return (
    <Modal title={`New product in ${workspace.name}`} onClose={onClose}>
      <label className="stack">Folder
        <div style={{ display: "flex", gap: 8 }}>
          <input className="field mono" value={path} placeholder="/path/to/repo" onChange={(e) => setPath(e.target.value)} />
          <button className="btn" onClick={pick}>Choose…</button>
        </div>
      </label>
      <label className="stack">Name<input className="field" value={name} placeholder="e.g. Billing API" onChange={(e) => setName(e.target.value)} /></label>
      {err && <div className="error">{err}</div>}
      <div className="actions"><button className="btn" onClick={onClose}>Cancel</button><button className="btn primary" onClick={submit}>Add product</button></div>
    </Modal>
  );
}

function MoveSession({ session, workspace, workspaces, products, onProduct, onClose }: {
  session: Session; workspace?: Workspace; workspaces: Workspace[]; products: Product[];
  onProduct: (p: Product) => void; onClose: () => void;
}) {
  const [productId, setProductId] = useState<number | null>(products[0]?.id ?? null);
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const move = async (pid: number) => {
    setBusy(true);
    try {
      await api.moveSession(session.id, pid);
      onClose();
    } catch (e) {
      setErr(errText(e));
      setBusy(false);
    }
  };
  // A new folder becomes a product, so it needs a workspace: free sessions pick an existing product.
  const newFolder = async (w: Workspace) => {
    const dir = await open({ directory: true, title: "Pick the folder to move this session into" });
    if (typeof dir !== "string") return;
    try {
      const p = await api.createProduct(w.id, dir.split(/[\\/]/).filter(Boolean).pop() ?? "", dir);
      onProduct(p);
      await move(p.id);
    } catch (e) {
      setErr(errText(e));
    }
  };
  const wsName = (id: number) => workspaces.find((w) => w.id === id)?.name ?? "";
  return (
    <Modal title={`Move “${session.title}” to a product`} onClose={onClose}>
      <p className="muted" style={{ margin: 0 }}>Claude restarts in the product’s folder with this conversation. Files in the session’s scratch folder stay where they are.</p>
      {products.length > 0 ? (
        <label className="stack">Product
          <select className="field" value={productId ?? ""} onChange={(e) => setProductId(Number(e.target.value))}>
            {products.map((p) => <option key={p.id} value={p.id}>{workspace ? "" : `${wsName(p.workspace_id)} / `}{p.name} — {p.repo_path}</option>)}
          </select>
        </label>
      ) : !workspace && <p style={{ margin: 0 }}>There are no products yet. Create a workspace and a product with +, then move this session into it.</p>}
      {err && <div className="error">{err}</div>}
      <div className="actions">
        {workspace && <button className="btn" disabled={busy} onClick={() => newFolder(workspace)}>New product from folder…</button>}
        {productId !== null && <button className="btn primary" disabled={busy} onClick={() => move(productId)}>Move</button>}
      </div>
    </Modal>
  );
}
