//! Code Designer Studio as a Windows app: the workbench in a WebView2 window.
//!
//! It finds the Studio checkout (`CODE_DESIGNER_STUDIO_ROOT`, else the folder above this program that holds
//! `server/src/main.ts`), starts the Studio server (`node server/src/main.ts --port 5181`) unless one already
//! answers there, and shows the built workbench. Closing the window stops the server it started; a server that
//! was already running is left alone.
//!
//!   CodeDesignerStudio.exe [--port 5181] [file]
//!
//! A file (a double-clicked console workspace) opens in the workbench, as `server/src/open.ts` does in a browser.
//!
//! While it is open, Discord shows what you are debugging (`presence.rs`).

#![windows_subsystem = "windows"]

mod presence;

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Icon, WindowBuilder};
use wry::{NewWindowResponse, WebContext, WebViewBuilder, WebViewBuilderExtWindows};

const DEFAULT_PORT: u16 = 5181;
const TITLE: &str = "Code Designer Studio";
const BACKGROUND: (u8, u8, u8, u8) = (31, 31, 31, 255);

/// What the starter thread tells the window.
enum Ready {
    /// The workbench is served here.
    Url(String),
    /// It could not be: why.
    Failed(String),
}

fn main() {
    let options = Options::from_args(std::env::args().skip(1));
    let event_loop = EventLoopBuilder::<Ready>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(1400.0, 900.0))
        .with_window_icon(icon())
        .build(&event_loop)
        .expect("the window opens");

    let profile = std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("CodeDesignerStudio").join("WebView2"));
    let mut context = WebContext::new(profile);
    // Only the workbench this program serves may set the Discord presence.
    let origin = format!("http://127.0.0.1:{}/", options.port);
    let (presence, _presence_thread) = presence::start();
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(message_page("Opening Code Designer Studio…", false))
        .with_background_color(BACKGROUND)
        // The workbench's own keys (F5, Ctrl+P, Ctrl+Shift+I...) instead of the browser's.
        .with_browser_accelerator_keys(false)
        // Links that open a window go to the default browser.
        .with_new_window_req_handler(|url, _| {
            open_in_browser(&url);
            NewWindowResponse::Deny
        })
        .with_ipc_handler(move |request| {
            if !request.uri().to_string().starts_with(&origin) {
                return;
            }
            if let Some(p) = presence::parse(request.body()) {
                let _ = presence.send(p);
            }
        })
        .build(&window)
        .expect("WebView2 starts (install the Microsoft Edge WebView2 Runtime if it does not)");

    // Start (or find) the server off the window's thread, so the window paints meanwhile.
    let proxy = event_loop.create_proxy();
    let starter = std::thread::spawn(move || {
        let result = start(&options);
        let (ready, server) = match result {
            Ok((url, server)) => (Ready::Url(url), server),
            Err(why) => (Ready::Failed(why), None),
        };
        let _ = proxy.send_event(ready);
        server
    });
    let mut starter = Some(starter);
    let mut server: Option<Child> = None;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Ready::Url(url)) => {
                if let Some(handle) = starter.take() {
                    server = handle.join().ok().flatten();
                }
                let _ = webview.load_url(&url);
            }
            Event::UserEvent(Ready::Failed(why)) => {
                let _ = webview.load_html(&message_page(&why, true));
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                // Closed while still starting: wait for the starter, so a server it starts is stopped too.
                if let Some(handle) = starter.take() {
                    server = handle.join().ok().flatten();
                }
                stop(server.take());
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

/// The command line.
struct Options {
    port: u16,
    file: Option<PathBuf>,
}

impl Options {
    fn from_args(args: impl Iterator<Item = String>) -> Self {
        let mut options = Self {
            port: DEFAULT_PORT,
            file: None,
        };
        let mut args = args.peekable();
        while let Some(arg) = args.next() {
            if arg == "--port" {
                if let Some(port) = args.next().and_then(|p| p.parse().ok()) {
                    options.port = port;
                }
            } else if options.file.is_none() {
                let path = PathBuf::from(&arg);
                options.file = Some(if path.is_absolute() {
                    path
                } else {
                    std::env::current_dir()
                        .map(|d| d.join(&path))
                        .unwrap_or(path)
                });
            }
        }
        options
    }
}

/// Finds or starts the server; the workbench's URL, and the server when it was started here.
fn start(options: &Options) -> Result<(String, Option<Child>), String> {
    let port = options.port;
    let mut server = None;
    if !healthy(port) {
        let root = studio_root().ok_or_else(|| {
            "Code Designer Studio's folder was not found: put CodeDesignerStudio.exe inside the Studio checkout, or \
             set CODE_DESIGNER_STUDIO_ROOT to it."
                .to_string()
        })?;
        server = Some(start_server(&root, port)?);
    }
    match http_get(port, "/") {
        Some((200, _)) => {}
        Some((404, _)) => {
            stop(server);
            return Err("The workbench is not built: run npm ci and npm run build in web, then open Studio again.".into());
        }
        other => {
            stop(server);
            return Err(format!(
                "The Studio server did not serve the workbench ({other:?})."
            ));
        }
    }
    let mut url = format!("http://127.0.0.1:{port}/");
    if let Some(file) = &options.file {
        url.push_str("?open=");
        url.push_str(&percent_encode(&file.to_string_lossy()));
    }
    Ok((url, server))
}

fn stop(server: Option<Child>) {
    if let Some(mut child) = server {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The checkout this program was built from (the folder above `desktop/`), wherever the program is now: a build
/// put elsewhere (`CARGO_TARGET_DIR`, a shortcut's copy) still finds it.
const BUILT_FROM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

/// The Studio checkout: `CODE_DESIGNER_STUDIO_ROOT`, else the nearest folder above this program (or the current
/// folder) holding `server/src/main.ts`, else the checkout it was built from.
fn studio_root() -> Option<PathBuf> {
    let is_root = |dir: &Path| dir.join("server").join("src").join("main.ts").is_file();
    if let Some(root) = std::env::var_os("CODE_DESIGNER_STUDIO_ROOT").map(PathBuf::from) {
        return is_root(&root).then_some(root);
    }
    let starts = [std::env::current_exe().ok(), std::env::current_dir().ok()];
    starts
        .into_iter()
        .flatten()
        .find_map(|start| {
            start
                .ancestors()
                .find(|d| is_root(d))
                .map(Path::to_path_buf)
        })
        .or_else(|| {
            let built = PathBuf::from(BUILT_FROM);
            is_root(&built).then(|| built.canonicalize().map(strip_verbatim).unwrap_or(built))
        })
}

/// `canonicalize` gives `\\?\C:\...` on Windows; Node takes the plain form.
fn strip_verbatim(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(plain) => PathBuf::from(plain),
        None => path,
    }
}

/// Starts `node server/src/main.ts --port <port>` without a console window, and waits for it to answer.
fn start_server(root: &Path, port: u16) -> Result<Child, String> {
    let mut command = Command::new("node");
    command
        .arg(root.join("server").join("src").join("main.ts"))
        .args(["--port", &port.to_string()])
        .current_dir(root.join("server"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|e| {
        format!("Node.js could not be started ({e}). Install Node.js 23.6 or newer and make sure node is on PATH.")
    })?;
    let started = Instant::now();
    while !healthy(port) {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "The Studio server stopped ({status}). Check that port {port} is free, that Node.js is 23.6 or newer, \
                 and that npm ci has run in server."
            ));
        }
        if started.elapsed() > Duration::from_secs(30) {
            stop(Some(child));
            return Err(format!(
                "The Studio server did not answer on port {port} within 30 seconds."
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(child)
}

/// Whether a Studio server answers on the port.
fn healthy(port: u16) -> bool {
    matches!(http_get(port, "/api/health"), Some((200, body)) if body.contains("\"ok\":true"))
}

/// A plain HTTP GET on loopback: the status and the body. The server only answers requests addressed to its own
/// host and port, so the Host header names them.
fn http_get(port: u16, path: &str) -> Option<(u16, String)> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(500)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).ok()?;
    let text = String::from_utf8_lossy(&response);
    let status = text.split_whitespace().nth(1)?.parse().ok()?;
    let body = text
        .split_once("\r\n\r\n")
        .map_or("", |(_, b)| b)
        .to_string();
    Some((status, body))
}

/// Opens a link in the default browser, as `server/src/open.ts` does.
fn open_in_browser(url: &str) {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return;
    }
    let _ = Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
}

/// A URL query value.
fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The page shown while starting, or when Studio cannot open.
fn message_page(text: &str, error: bool) -> String {
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let color = if error { "#f48771" } else { "#cccccc" };
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{TITLE}</title></head>\
         <body style=\"margin:0;height:100vh;display:flex;align-items:center;justify-content:center;\
         background:#1f1f1f;color:{color};font:13px 'Segoe UI',sans-serif;text-align:center;padding:0 48px\">\
         <div>{}{escaped}</div></body></html>",
        if error {
            "<div style=\"font-size:15px;margin-bottom:8px;color:#cccccc\">Code Designer Studio could not open</div>"
        } else {
            ""
        },
    )
}

/// The window's icon, from the workbench's own.
fn icon() -> Option<Icon> {
    const PNG: &[u8] = include_bytes!("../../web/public/codedesigner-icon.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(PNG));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    buffer.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    Icon::from_rgba(buffer, info.width, info.height).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_absolute_and_ports_parse() {
        let o = Options::from_args(
            ["--port", "5200", "C:\\games\\workspace.cdsx"]
                .map(String::from)
                .into_iter(),
        );
        assert_eq!(o.port, 5200);
        assert_eq!(
            o.file.as_deref(),
            Some(Path::new("C:\\games\\workspace.cdsx"))
        );
        let o = Options::from_args(std::iter::empty());
        assert_eq!((o.port, o.file), (DEFAULT_PORT, None));
    }

    #[test]
    fn query_values_are_encoded() {
        assert_eq!(
            percent_encode("C:\\My Games\\a&b.cdsx"),
            "C%3A%5CMy%20Games%5Ca%26b.cdsx"
        );
    }

    #[test]
    fn messages_are_escaped() {
        assert!(message_page("<b>&", true).contains("&lt;b&gt;&amp;"));
    }

    #[test]
    fn the_checkout_it_was_built_from_is_found() {
        let root = studio_root().expect("found from the build");
        assert!(root.join("server").join("src").join("main.ts").is_file());
        assert!(!root.to_string_lossy().starts_with(r"\\?\"));
    }

    #[test]
    fn the_icon_decodes() {
        assert!(icon().is_some());
    }
}
