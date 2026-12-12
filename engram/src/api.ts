// Typed wrappers around the Rust commands in src-tauri/src/lib.rs.
import { invoke } from "@tauri-apps/api/core";

export type Status = "todo" | "running" | "needs_you" | "review" | "done";
export type Mode = "default" | "acceptEdits" | "plan" | "auto";

export interface Workspace { id: number; name: string; dir: string }
export interface Product { id: number; workspace_id: number; name: string; repo_path: string; dir: string }
export interface Session {
  id: number; workspace_id: number | null; product_id: number | null; parent_id: number | null; title: string; status: Status; mode: Mode;
  acp_session_id: string | null; draft: string; activity: string; updated_at: number;
  /** "chief" for Chief itself, "dispatched" for sessions Chief started. */
  role: "" | "chief" | "dispatched";
}
/** A to-do on the board. due_at is unix seconds. id 0 means not saved yet. */
export interface Todo {
  id: number; workspace_id: number | null; product_id: number | null; title: string; note: string;
  due_at: number | null; done: boolean; reminded: boolean; updated_at: number;
}
/** How the viewer shows a file: PDFs and images in the browser at `url`, the rest drawn by Engram. */
export type FileView = { kind: "web"; url: string } | { kind: "markdown"; text: string } | { kind: "docx" } | { kind: "text"; text: string } | { kind: "other" };
/** Where a new session goes. All ids null: a free session. `label` says where, in words. */
export interface SessionDest { workspaceId: number | null; productId: number | null; parentId: number | null; label: string }
/** One file change from a tool call. oldText is null when the file was created. */
export interface FileDiff { path: string; oldText: string | null; newText: string }
export type Theme = "system" | "dark" | "light";
/** An MCP server every session gets: by web address ("url") or a command Engram runs ("command"). */
export interface Connector { id: string; name: string; kind: "url" | "command"; target: string; enabled: boolean; has_secret: boolean }
export interface Settings { name: string; call_me: string; theme: Theme; connectors: Connector[] }
export type NoteScope = "workspace" | "product";
export interface Note { scope: NoteScope; name: string; content: string }
export interface PermOption { optionId: string; name: string; kind: string }
export type Event =
  | { id: number; session_id: number; kind: "user" | "agent" | "error"; payload: { text: string; auto?: boolean } }
  | { id: number; session_id: number; kind: "tool"; payload: { toolCallId: string; title: string; kind?: string; status?: string; diffs?: FileDiff[] } }
  | { id: number; session_id: number; kind: "permission"; payload: { title: string; options: PermOption[]; answer: string | null } }
  | { id: number; session_id: number; kind: "plan"; payload: { entries: { content: string; status: string }[] } }
  | { id: number; session_id: number; kind: "moved"; payload: { product: string; path: string } }
  | { id: number; session_id: number; kind: "imported"; payload: { from: string; cwd: string; handover: boolean } };
/** A Claude Code or Codex session on this Mac that Engram can import. updated is unix seconds. */
export interface Found { source: "claude" | "codex"; id: string; path: string; title: string; cwd: string; updated: number; imported: boolean }

export const STATUS_LABEL: Record<Status, string> = {
  todo: "To do", running: "Running", needs_you: "Needs you", review: "Review", done: "Done",
};
export const MODE_LABEL: Record<Mode, string> = {
  default: "Ask before changes", acceptEdits: "Auto-edit", plan: "Plan only", auto: "Trusted",
};

export const api = {
  listAll: () => invoke<{ workspaces: Workspace[]; products: Product[]; sessions: Session[]; todos: Todo[] }>("list_all"),
  saveTodo: (todo: Todo) => invoke<Todo>("save_todo", { todo }),
  deleteTodo: (id: number) => invoke<void>("delete_todo", { id }),
  createWorkspace: (name: string) => invoke<Workspace>("create_workspace", { name }),
  createProduct: (workspaceId: number, name: string, repoPath: string) =>
    invoke<Product>("create_product", { workspaceId, name, repoPath }),
  createSession: (workspaceId: number | null, productId: number | null, parentId: number | null, title: string, prompt: string, start: boolean) =>
    invoke<Session>("create_session", { workspaceId, productId, parentId, title, prompt, start }),
  moveSession: (sessionId: number, productId: number) => invoke<void>("move_session", { sessionId, productId }),
  importList: () => invoke<Found[]>("import_list"),
  importSessions: (items: { key: string; workspace_id: number | null; product_id: number | null }[]) => invoke<number>("import_sessions", { items }),
  getEvents: (sessionId: number) => invoke<Event[]>("get_events", { sessionId }),
  sendPrompt: (sessionId: number, text: string) => invoke<void>("send_prompt", { sessionId, text }),
  respondPermission: (eventId: number, optionId: string) => invoke<void>("respond_permission", { eventId, optionId }),
  setMode: (sessionId: number, mode: Mode) => invoke<void>("set_mode", { sessionId, mode }),
  setStatus: (sessionId: number, status: Status) => invoke<void>("set_status", { sessionId, status }),
  cancel: (sessionId: number) => invoke<void>("cancel", { sessionId }),
  dictationStart: () => invoke<void>("dictation_start"),
  /** Stops recording and returns the text. */
  dictationStop: () => invoke<string>("dictation_stop"),
  dictationCancel: () => invoke<void>("dictation_cancel"),
  speechModel: () => invoke<{ installed: boolean; bytes: number }>("speech_model"),
  downloadModel: () => invoke<void>("download_model"),
  browserOpen: (url: string, x: number, y: number, w: number, h: number) => invoke<void>("browser_open", { url, x, y, w, h, vh: window.innerHeight }),
  browserPlace: (x: number, y: number, w: number, h: number) => invoke<void>("browser_place", { x, y, w, h, vh: window.innerHeight }),
  browserVisible: (visible: boolean) => invoke<void>("browser_visible", { visible }),
  browserGo: (action: "back" | "forward" | "reload") => invoke<void>("browser_go", { action }),
  viewFile: (path: string) => invoke<FileView>("view_file", { path }),
  readDocx: (path: string) => invoke<ArrayBuffer>("read_docx", { path }),
  openWithDefaultApp: (path: string) => invoke<void>("open_with_default_app", { path }),
  /** Chief's session, created the first time. */
  chiefSession: () => invoke<Session>("chief_session"),
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  /** Saves a connector's token (or environment lines) in the keychain; null removes it. */
  setConnectorSecret: (id: string, secret: string | null) => invoke<void>("set_connector_secret", { id, secret }),
  rename: (kind: "workspace" | "product" | "session", id: number, name: string) => invoke<void>("rename", { kind, id, name }),
  delete: (kind: "workspace" | "product" | "session", id: number) => invoke<void>("delete", { kind, id }),
  memoryNotes: (workspaceId: number, productId: number | null) => invoke<Note[]>("memory_notes", { workspaceId, productId }),
  /** Saves the note, or deletes it when content is null. */
  memoryChange: (workspaceId: number, productId: number | null, scope: NoteScope, name: string, content: string | null) =>
    invoke<string>("memory_change", { workspaceId, productId, scope, name, content }),
};

export const errText = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));
