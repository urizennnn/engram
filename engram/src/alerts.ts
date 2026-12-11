// Tell the user when a session stops needing Claude and starts needing them.
import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";
import { isPermissionGranted, onAction, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { invoke } from "@tauri-apps/api/core";
import { Session, Status } from "./api";

/** What an alert is about: a session, or a to-do whose due time came. */
export interface Target { kind: "session" | "todo"; id: number }
export interface Alert { target: Target; status: Status; title: string; body: string }

/** The alert for a status change, or null when the change is not worth one. */
export function alertFor(prev: Status | undefined, s: Session): Alert | null {
  const wasWorking = prev === "running" || prev === "needs_you";
  if (s.status === "needs_you" && prev !== "needs_you") {
    return { target: { kind: "session", id: s.id }, status: s.status, title: s.title, body: s.activity || "Claude needs your answer" };
  }
  if (!wasWorking) return null;
  const target: Target = { kind: "session", id: s.id };
  if (s.status === "review") return { target, status: s.status, title: s.title, body: s.activity || "Finished: changes ready for review" };
  if (s.status === "done") return { target, status: s.status, title: s.title, body: "Finished" };
  return null;
}

/** macOS notification plus a Dock bounce, for when Engram is not the app in front. */
export async function notifyOS(a: Alert) {
  lastNotified = a.target;
  // Installed app on macOS: a native banner. Dev builds and other systems: the notification plugin.
  const native = await invoke<boolean>("notify", { key: `${a.target.kind}-${a.target.id}`, title: a.title, body: a.body });
  if (!native) {
    let ok = await isPermissionGranted();
    if (!ok) ok = (await requestPermission()) === "granted";
    if (ok) sendNotification({ title: a.title, body: a.body, extra: { kind: a.target.kind, id: a.target.id } });
  }
  await getCurrentWindow().requestUserAttention(UserAttentionType.Informational);
}

let lastNotified: Target | null = null;

/** When you come back to Engram after a notification (by clicking it, or any other way), `open` gets what it was about. */
export function onReturnFromNotification(open: (t: Target) => void) {
  return getCurrentWindow().onFocusChanged(({ payload: focused }) => {
    if (focused && lastNotified !== null) {
      open(lastNotified);
      lastNotified = null;
    }
  });
}

/** Calls `open` with what a clicked notification was about, after bringing Engram to the front. */
export function onNotificationClick(open: (t: Target) => void) {
  return onAction(async (e) => {
    const id = Number(e.notification?.extra?.id);
    const kind = e.notification?.extra?.kind === "todo" ? "todo" : "session";
    const w = getCurrentWindow();
    await w.unminimize();
    await w.show();
    await w.setFocus();
    if (id) open({ kind, id });
  });
}

/** Minutes after a session starts waiting on you that Engram reminds you again. Then it stops. */
export const REMIND_AFTER_MIN = [10, 30, 120];

/** How many reminders are due for a session that has waited since `since` (ms), given `sent` so far. */
export function remindersDue(since: number, sent: number, now: number) {
  const waited = (now - since) / 60000;
  return REMIND_AFTER_MIN.filter((m) => waited >= m).length - sent;
}
