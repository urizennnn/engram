//! The viewer pane's browser: one web view embedded in Engram's window, placed over the pane by the UI.
//! It also shows PDFs and images, served from `engram-file://` under random per-file tokens, so a web
//! page can't guess its way to your files. Web pages can't call Engram's commands: Tauri refuses
//! every command from a remote origin unless a capability names that site, and none does.
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::webview::{NewWindowResponse, PageLoadEvent, WebviewBuilder};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Url, Webview, WebviewUrl};

type R<T> = Result<T, String>;
pub const SCHEME: &str = "engram-file";

#[derive(Default)]
pub struct Browser {
    view: Mutex<Option<Webview>>,
    /// Files the browser may show: token → path.
    files: Mutex<HashMap<String, PathBuf>>,
}

/// A place in the page (`vh` is the page's visible height), in window coordinates for the browser view.
/// On macOS the main view fills the whole window but its page starts below the title bar, an inset that
/// Tauri doesn't report: it is the view's height minus the page's.
fn rect(app: &AppHandle, x: f64, y: f64, w: f64, h: f64, vh: f64) -> tauri::Rect {
    let (dx, dy) = app
        .get_webview("main")
        .and_then(|m| Some((m.bounds().ok()?, m.window().scale_factor().ok()?)))
        .map(|(b, scale)| {
            let (px, py): (f64, f64) = b.position.to_logical::<f64>(scale).into();
            let mh = b.size.to_logical::<f64>(scale).height;
            (px, py + (mh - vh).max(0.0))
        })
        .unwrap_or((0.0, 0.0));
    tauri::Rect { position: LogicalPosition::new(x + dx, y + dy).into(), size: LogicalSize::new(w.max(1.0), h.max(1.0)).into() }
}

/// Only web pages and Engram's own file links load in the browser.
fn allowed(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https" | "about") || url.scheme() == SCHEME
}

impl Browser {
    /// Show `url` in the browser at the given place in the window, creating the browser the first time.
    pub fn open(&self, app: &AppHandle, url: &str, x: f64, y: f64, w: f64, h: f64, vh: f64) -> R<()> {
        let url: Url = url.parse().map_err(|_| format!("Not a web address: {url}"))?;
        if !allowed(&url) {
            return Err("Engram's browser only opens web pages".into());
        }
        let mut view = self.view.lock().unwrap();
        if let Some(v) = view.as_ref() {
            v.navigate(url).map_err(|e| e.to_string())?;
            v.set_bounds(rect(app, x, y, w, h, vh)).map_err(|e| e.to_string())?;
            return v.show().map_err(|e| e.to_string());
        }
        let window = app.get_window("main").ok_or("No main window")?;
        let h1 = app.clone();
        let h2 = app.clone();
        let builder = WebviewBuilder::new("browser", WebviewUrl::External(url))
            .on_navigation(allowed)
            // Links that want a new window open here instead.
            .on_new_window(move |url, _| {
                if allowed(&url) {
                    if let Some(v) = h1.get_webview("browser") {
                        let _ = v.navigate(url);
                    }
                }
                NewWindowResponse::Deny
            })
            .on_page_load(move |_, p| {
                let loading = matches!(p.event(), PageLoadEvent::Started);
                let _ = h2.emit("browser-page", json!({"url": p.url().as_str(), "loading": loading}));
            });
        let r = rect(app, x, y, w, h, vh);
        let v = window.add_child(builder, r.position, r.size).map_err(|e| e.to_string())?;
        *view = Some(v);
        Ok(())
    }

    pub fn place(&self, app: &AppHandle, x: f64, y: f64, w: f64, h: f64, vh: f64) -> R<()> {
        match self.view.lock().unwrap().as_ref() {
            Some(v) => v.set_bounds(rect(app, x, y, w, h, vh)).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    pub fn hide(&self) {
        if let Some(v) = self.view.lock().unwrap().as_ref() {
            let _ = v.hide();
        }
    }

    pub fn show(&self) {
        if let Some(v) = self.view.lock().unwrap().as_ref() {
            let _ = v.show();
        }
    }

    pub fn go(&self, action: &str) -> R<()> {
        let view = self.view.lock().unwrap();
        let Some(v) = view.as_ref() else { return Ok(()) };
        match action {
            "back" => v.eval("history.back()"),
            "forward" => v.eval("history.forward()"),
            "reload" => v.reload(),
            _ => return Err(format!("unknown browser action {action}")),
        }
        .map_err(|e| e.to_string())
    }

    /// An `engram-file://` address for a file, valid while Engram runs.
    pub fn serve(&self, path: &Path) -> R<String> {
        let mut token = [0u8; 16];
        // shortcut: macOS/Linux random source; use getrandom if Engram ships on Windows.
        std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut token)).map_err(|e| e.to_string())?;
        let token: String = token.iter().map(|b| format!("{b:02x}")).collect();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.files.lock().unwrap().insert(token.clone(), path.to_path_buf());
        let mut url = Url::parse(&format!("{SCHEME}://localhost/")).unwrap();
        url.path_segments_mut().unwrap().push(&token).push(&name);
        Ok(url.into())
    }

    /// Answer an `engram-file://localhost/<token>/<name>` request.
    pub fn respond(&self, uri: &str) -> tauri::http::Response<Vec<u8>> {
        let token = uri.split('/').nth(3).unwrap_or("");
        let path = self.files.lock().unwrap().get(token).cloned();
        let not_found = || tauri::http::Response::builder().status(404).body(b"Not found".to_vec()).unwrap();
        let Some(path) = path else { return not_found() };
        match std::fs::read(&path) {
            // Tauri trusts pages from an app's own scheme like Engram itself, so a script in a served file (an SVG can
            // carry one) could call Engram's commands. Served files never run scripts.
            Ok(bytes) => tauri::http::Response::builder().header("Content-Type", mime(&path)).header("Content-Security-Policy", "script-src 'none'").body(bytes).unwrap(),
            Err(_) => not_found(),
        }
    }
}

fn ext(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn mime(path: &Path) -> &'static str {
    match ext(path).as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

/// How the viewer shows a file.
#[derive(Serialize, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum FileView {
    /// PDFs and images: shown by the browser at this address.
    Web { url: String },
    Markdown { text: String },
    /// Word documents: the UI converts the bytes it reads with `read_file`.
    Docx,
    Text { text: String },
    /// Anything else: offer to open it in its own app.
    Other,
}

const MAX_TEXT: u64 = 5_000_000;

pub fn view(browser: &Browser, path: &Path) -> R<FileView> {
    if !path.is_absolute() || !path.is_file() {
        return Err(format!("There is no file at {}", path.display()));
    }
    Ok(match ext(path).as_str() {
        "pdf" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => FileView::Web { url: browser.serve(path)? },
        "docx" => FileView::Docx,
        e => {
            let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
            let text = if size <= MAX_TEXT { std::fs::read(path).ok().and_then(|b| String::from_utf8(b).ok()) } else { None };
            match (text, e) {
                (Some(text), "md" | "markdown" | "mdx") => FileView::Markdown { text },
                (Some(text), _) => FileView::Text { text },
                (None, _) => FileView::Other,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_get_the_right_view_and_private_addresses() {
        let dir = std::env::temp_dir().join(format!("engram-view-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (md, bin, pdf) = (dir.join("a.md"), dir.join("b.bin"), dir.join("c d.pdf"));
        std::fs::write(&md, "# Hi").unwrap();
        std::fs::write(&bin, [0xff, 0xfe, 0x00]).unwrap();
        std::fs::write(&pdf, b"%PDF-1.4").unwrap();
        let b = Browser::default();
        assert_eq!(view(&b, &md).unwrap(), FileView::Markdown { text: "# Hi".into() });
        assert_eq!(view(&b, &bin).unwrap(), FileView::Other);
        assert!(view(&b, Path::new("relative.md")).is_err());
        let FileView::Web { url } = view(&b, &pdf).unwrap() else { panic!() };
        assert!(url.starts_with("engram-file://localhost/") && url.ends_with("/c%20d.pdf"), "{url}");
        let ok = b.respond(&url);
        assert_eq!((ok.status().as_u16(), ok.body().as_slice()), (200, &b"%PDF-1.4"[..]));
        assert_eq!(ok.headers()["Content-Type"], "application/pdf");
        assert_eq!(b.respond("engram-file://localhost/guess/c%20d.pdf").status().as_u16(), 404);
        assert!(!allowed(&"file:///etc/passwd".parse().unwrap()) && allowed(&"https://example.com".parse().unwrap()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
