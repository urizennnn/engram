import { useState } from "react";
import { api, errText, Todo } from "./api";
import { Modal } from "./App";

export const blankTodo = (workspaceId: number | null, productId: number | null): Todo => ({
  id: 0, workspace_id: workspaceId, product_id: productId, title: "", note: "", due_at: null, done: false, reminded: false, updated_at: 0,
});

/** "Due Today 15:00", "Overdue · Yesterday 09:00", "Due Mon 15 Dec 10:30"; null without a due date. */
export function dueLabel(due: number | null, now = Date.now()) {
  if (due === null) return null;
  const d = new Date(due * 1000);
  const n = new Date(now);
  const midnight = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((midnight(d) - midnight(n)) / 86400000);
  const day = days === 0 ? "Today" : days === 1 ? "Tomorrow" : days === -1 ? "Yesterday"
    : d.toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" });
  const late = due * 1000 <= now;
  return { text: `${late ? "Overdue ·" : "Due"} ${day} ${d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}`, late };
}

// datetime-local inputs work in local time, without seconds.
const toInput = (sec: number | null) => {
  if (sec === null) return "";
  const d = new Date(sec * 1000);
  const p = (x: number) => String(x).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`;
};
const fromInput = (v: string) => (v ? Math.floor(new Date(v).getTime() / 1000) : null);

export function TodoCard({ todo, place, onToggle, onOpen }: { todo: Todo; place: string; onToggle: () => void; onOpen: () => void }) {
  const due = dueLabel(todo.due_at);
  return (
    <div className={`card todo-card${todo.done ? " done" : ""}`}>
      <button className="todo-check" role="checkbox" aria-checked={todo.done}
        aria-label={todo.done ? `Mark “${todo.title}” not done` : `Mark “${todo.title}” done`} onClick={onToggle}>
        {todo.done && <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 6.2l2.3 2.3 4.7-5" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" /></svg>}
      </button>
      <button className="todo-open" onClick={onOpen}>
        <span className="card-top"><span>{place}</span><span>To-do</span></span>
        <span className="title">{todo.title}</span>
        {due && !todo.done && <span className={`due${due.late ? " late" : ""}`}>{due.text}</span>}
      </button>
    </div>
  );
}

/** Add or edit a to-do. An open to-do can also become a session, which starts at once with its text. */
export function TodoDialog({ todo, where, onSaved, onDelete, onStart, onClose }: {
  todo: Todo; where: string; onSaved: (t: Todo) => void; onDelete: () => void; onStart: (t: Todo) => Promise<void>; onClose: () => void;
}) {
  const [title, setTitle] = useState(todo.title);
  const [note, setNote] = useState(todo.note);
  const [due, setDue] = useState(toInput(todo.due_at));
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const current = (): Todo => ({ ...todo, title, note, due_at: fromInput(due) });
  const act = (p: Promise<unknown>) => { setBusy(true); p.catch((e) => { setErr(errText(e)); setBusy(false); }); };
  const save = () => act(api.saveTodo(current()).then((t) => { onSaved(t); onClose(); }));
  return (
    <Modal title={todo.id ? "To-do" : "New to-do"} onClose={onClose}>
      <p className="faint" style={{ margin: "-8px 0 0", fontSize: 13 }}>{where}</p>
      <label className="stack">What
        <input className="field" autoFocus value={title} placeholder="e.g. Send Dana the invoice" onChange={(e) => setTitle(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && title.trim() && save()} />
      </label>
      <label className="stack">Notes
        <textarea className="field" rows={3} value={note} onChange={(e) => setNote(e.target.value)} />
      </label>
      <label className="stack">Remind me
        <div style={{ display: "flex", gap: 8 }}>
          <input className="field" type="datetime-local" value={due} onChange={(e) => setDue(e.target.value)} />
          {due && <button className="btn" onClick={() => setDue("")}>No date</button>}
        </div>
      </label>
      {err && <div className="error">{err}</div>}
      <div className="actions">
        {todo.id > 0 && <button className="btn danger" style={{ marginRight: "auto" }} disabled={busy} onClick={onDelete}>Delete</button>}
        <button className="btn" onClick={onClose}>Cancel</button>
        {todo.id > 0 && !todo.done && (
          <button className="btn" disabled={busy || !title.trim()} title="Start a session with this to-do as its first message" onClick={() => act(onStart(current()))}>Start as session</button>
        )}
        <button className="btn primary" disabled={busy || !title.trim()} onClick={save}>{todo.id ? "Save" : "Add to-do"}</button>
      </div>
    </Modal>
  );
}
