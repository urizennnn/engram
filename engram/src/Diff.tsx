import { openInViewer } from "./Viewer";
import { diffLines } from "diff";
import { FileDiff } from "./api";

type Line = { kind: "add" | "del" | "same" | "gap"; text: string };

const CONTEXT = 3;
const MAX_LINES = 400;

/** Line-by-line changes, with long unchanged stretches folded to a few lines of context. */
export function diffRows(d: FileDiff): Line[] {
  const rows: Line[] = [];
  const parts = diffLines(d.oldText ?? "", d.newText);
  parts.forEach((part, i) => {
    const lines = part.value.replace(/\n$/, "").split("\n");
    const kind: Line["kind"] = part.added ? "add" : part.removed ? "del" : "same";
    const first = i === 0, last = i === parts.length - 1;
    // Keep context next to changes only: none before the first change, none after the last.
    const head = first ? 0 : CONTEXT, tail = last ? 0 : CONTEXT;
    if (kind === "same" && lines.length > head + tail + 1) {
      rows.push(...lines.slice(0, head).map((text) => ({ kind, text })));
      rows.push({ kind: "gap", text: `${lines.length - head - tail} unchanged lines` });
      rows.push(...lines.slice(lines.length - tail).map((text) => ({ kind, text })));
    } else {
      rows.push(...lines.map((text) => ({ kind, text })));
    }
  });
  return rows;
}

/** A path shown relative to the product folder when it is inside it. */
export function shortPath(path: string, root?: string) {
  return root && path.startsWith(root + "/") ? path.slice(root.length + 1) : path;
}

export function DiffView({ diff, root }: { diff: FileDiff; root?: string }) {
  const rows = diffRows(diff);
  const added = rows.filter((r) => r.kind === "add").length;
  const removed = rows.filter((r) => r.kind === "del").length;
  return (
    <div className="diff">
      <div className="diff-head">
        <span className="mono">{shortPath(diff.path, root)}</span>
        {diff.oldText === null && <span className="diff-new">new file</span>}
        <span className="diff-count"><span className="add">+{added}</span> <span className="del">−{removed}</span></span>
        <button className="btn small ghost" onClick={() => openInViewer({ kind: "file", path: diff.path })}>Open</button>
      </div>
      <pre className="diff-body">
        {rows.slice(0, MAX_LINES).map((r, i) => (
          <div key={i} className={`dl ${r.kind}`}>
            <span className="sign" aria-hidden="true">{r.kind === "add" ? "+" : r.kind === "del" ? "−" : r.kind === "gap" ? "⋯" : " "}</span>
            {r.text || " "}
          </div>
        ))}
        {rows.length > MAX_LINES && <div className="dl gap"><span className="sign">⋯</span>{rows.length - MAX_LINES} more lines</div>}
      </pre>
    </div>
  );
}
