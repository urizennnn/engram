import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, errText } from "./api";

/** Settings → Dictation: the one-time model download. */
export function DictationSettings() {
  const [model, setModel] = useState<{ installed: boolean; bytes: number } | null>(null);
  const [progress, setProgress] = useState<number | null>(null);
  const [err, setErr] = useState("");
  useEffect(() => { api.speechModel().then(setModel); }, []);
  const download = async () => {
    setErr("");
    setProgress(0);
    const un = await listen<{ bytes: number; total: number }>("model-progress", ({ payload }) => setProgress(payload.bytes / payload.total));
    try {
      await api.downloadModel();
      setModel(await api.speechModel());
    } catch (e) {
      setErr(errText(e));
    } finally {
      un();
      setProgress(null);
    }
  };
  const mb = model ? Math.round(model.bytes / 1e6) : 0;
  return (
    <section>
      <h3>Dictation</h3>
      <p className="faint">Press the microphone in any message box, speak, then press it again. Speech is turned into text on this Mac by Whisper and never leaves it. English only.</p>
      {model?.installed ? (
        <p className="set-ok">Speech model installed</p>
      ) : progress !== null ? (
        <div className="progress" role="progressbar" aria-label="Downloading the speech model" aria-valuenow={Math.round(progress * 100)} aria-valuemin={0} aria-valuemax={100}>
          <span style={{ width: `${progress * 100}%` }} />
          <b>{Math.round(progress * 100)}% of {mb} MB</b>
        </div>
      ) : (
        model && <button className="btn" style={{ alignSelf: "flex-start" }} onClick={download}>Download speech model ({mb} MB)</button>
      )}
      {err && <div className="error">{err}</div>}
    </section>
  );
}

/** The microphone button: press to record, press again to get the text. Escape while recording cancels. */
export function MicButton({ onText, onError }: { onText: (text: string) => void; onError: (msg: string) => void }) {
  const [state, setState] = useState<"idle" | "recording" | "working">("idle");
  const [secs, setSecs] = useState(0);
  const started = useRef(0);
  useEffect(() => {
    if (state !== "recording") return;
    const t = setInterval(() => setSecs(Math.floor((Date.now() - started.current) / 1000)), 250);
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") { void api.dictationCancel(); setState("idle"); } };
    window.addEventListener("keydown", esc);
    return () => { clearInterval(t); window.removeEventListener("keydown", esc); };
  }, [state]);
  // Leaving the screen mid-recording stops the microphone.
  const stateRef = useRef(state);
  stateRef.current = state;
  useEffect(() => () => { if (stateRef.current === "recording") void api.dictationCancel(); }, []);

  const press = async () => {
    if (state === "idle") {
      try {
        await api.dictationStart();
        started.current = Date.now();
        setSecs(0);
        setState("recording");
        onError("");
      } catch (e) { onError(errText(e)); }
    } else if (state === "recording") {
      setState("working");
      try {
        const text = await api.dictationStop();
        if (text) onText(text);
        else onError("Didn’t catch anything. Try again a little closer to the microphone.");
      } catch (e) { onError(errText(e)); }
      setState("idle");
    }
  };
  const label = state === "recording" ? "Stop and insert text" : state === "working" ? "Turning speech into text" : "Dictate";
  return (
    <button className={`mic ${state}`} aria-label={label} title={state === "idle" ? "Dictate" : label} disabled={state === "working"} onClick={press}>
      {state === "recording" && <span className="mic-time">{Math.floor(secs / 60)}:{String(secs % 60).padStart(2, "0")}</span>}
      {state === "working" ? (
        <span className="spinner" aria-hidden="true" />
      ) : (
        <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round">
          <rect x="5.5" y="1.5" width="5" height="8.5" rx="2.5" />
          <path d="M3 7.5a5 5 0 0 0 10 0M8 12.5V15" />
        </svg>
      )}
    </button>
  );
}
