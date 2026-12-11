import ReactMarkdown, { defaultUrlTransform } from "react-markdown";
import remarkGfm from "remark-gfm";
import { openInViewer } from "./Viewer";

/** Claude's reply as Markdown. Raw HTML is not rendered. Web links and file paths open in the viewer pane;
 *  engram://session/ID links (Chief's) open that session. */
export default function Markdown({ text, onOpenSession }: { text: string; onOpenSession?: (id: number) => void }) {
  return (
    <div className="md">
      <ReactMarkdown remarkPlugins={[remarkGfm]} urlTransform={(url) => (url.startsWith("engram://") || url.startsWith("file://") ? url : defaultUrlTransform(url))} components={{
        a: ({ href, children }) => (
          <a href={href} onClick={(e) => {
            e.preventDefault();
            const session = href?.match(/^engram:\/\/session\/(\d+)$/);
            if (session) onOpenSession?.(Number(session[1]));
            else if (href && /^https?:/.test(href)) openInViewer({ kind: "web", url: href });
            else if (href && /^(file:\/\/)?\//.test(href)) openInViewer({ kind: "file", path: decodeURI(href.replace(/^file:\/\//, "")) });
          }}>{children}</a>
        ),
      }}>{text}</ReactMarkdown>
    </div>
  );
}
