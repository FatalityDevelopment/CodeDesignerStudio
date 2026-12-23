//! The studio MCP server (`server/src/mcp/studio.ts`), built into the app: Claude Code starts this same executable
//! as `--mcp-studio --port N` for every chat (the token in its environment), and it serves MCP over stdio (newline-delimited JSON-RPC),
//! passing each tool call to the running app over loopback (ui_control.rs), which carries it out in the window
//! the user is looking at and answers what happened. Nothing here touches the window itself. With `--server <name>`
//! it is one of the servers features add (`platform::ai_tools`), with that one's tools alone.

use std::{
    cell::OnceCell,
    io::{BufRead, BufReader, Write},
    net::TcpStream,
    time::Duration,
};

use serde_json::{Value, json};

use crate::platform::ai_tools::STUDIO;

const INSTRUCTIONS: &str = "Code Designer Studio, the workbench the user is looking at, for whichever console it runs \
(PS2, DS, Xbox and the rest). Its own data comes first: start with studio_status (the game, the emulator, the label \
sets, the cheat lists, the progress kept from earlier chats). label_* reads and names addresses in the game's label \
sets, cheat_* works with its cheat lists (search, add, convert, apply), code_* reads code with Studio's labels (listings, \
callers and callees, strings), progress_* keeps notes for the next chat, and the tool_* ones run Studio's tools (test a \
code, build a mod menu, check conflicts, port cheats, match function signatures). Search before reading whole lists. \
The ui_* tools operate the window as the user would: ui_state, ui_screenshot, then ui_click, ui_type, ui_key and \
ui_scroll at the screenshot's pixel positions; prefer ui_open and ui_run_command when they reach the goal directly. For \
save media and accessories use device_list, device_storage and device_expansion.";

fn str_prop(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}
fn num_prop(description: &str) -> Value {
    json!({ "type": "number", "description": description })
}
fn bool_prop(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}
fn schema(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

/// The tools, as `tools/list` answers them.
pub fn tools() -> Value {
    let tool = |name: &str, description: &str, input: Value| json!({ "name": name, "description": description, "inputSchema": input });
    json!([
        tool(
            "ui_state",
            "What Code Designer Studio shows now: the editor groups and their tabs (the active one marked), the side bars and panel, any open quick pick, the window's size, and the emulator's state (connected, paused and where, the game). Start here.",
            schema(json!({}), &[])
        ),
        tool(
            "ui_screenshot",
            "A picture of the Studio window as the user sees it. ui_click, ui_scroll and the other pointer tools take positions in this picture's pixels.",
            schema(json!({}), &[])
        ),
        tool(
            "ui_click",
            "Clicks at a position in the last screenshot's pixels, as the user would (mouse down, up). right: true opens a context menu; double: true double-clicks; shift, ctrl and alt hold those keys during the click.",
            schema(
                json!({
                    "x": num_prop("Pixels from the screenshot's left edge."), "y": num_prop("Pixels from its top edge."),
                    "right": bool_prop("A right click (context menu)."), "double": bool_prop("A double click."),
                    "shift": bool_prop("Hold Shift (Shift-click)."), "ctrl": bool_prop("Hold Ctrl (Ctrl-click)."),
                    "alt": bool_prop("Hold Alt (Alt-click)."),
                }),
                &["x", "y"]
            )
        ),
        tool(
            "ui_hover",
            "Moves the pointer to a position (the screenshot's pixels): tooltips and hover states show.",
            schema(
                json!({
                    "x": num_prop("Pixels from the left."), "y": num_prop("Pixels from the top."),
                }),
                &["x", "y"]
            )
        ),
        tool(
            "ui_drag",
            "Drags with the left button held from one position to another (the screenshot's pixels): sashes between parts, scroll bars.",
            schema(
                json!({
                    "x": num_prop("Start, from the left."), "y": num_prop("Start, from the top."),
                    "to_x": num_prop("End, from the left."), "to_y": num_prop("End, from the top."),
                }),
                &["x", "y", "to_x", "to_y"]
            )
        ),
        tool(
            "ui_type",
            "Types text where the keyboard focus is (click a field first). submit: true presses Enter after.",
            schema(
                json!({
                    "text": str_prop("What to type."), "submit": bool_prop("Press Enter after typing."),
                }),
                &["text"]
            )
        ),
        tool(
            "ui_key",
            "Presses a key or shortcut where the focus is: \"enter\", \"escape\", \"down\", \"tab\", \"f9\", \"ctrl-g\", \"ctrl-shift-p\". Studio's keybindings are VS Code's.",
            schema(
                json!({
                    "keys": str_prop("The key, with modifiers joined by - (ctrl-shift-p); + works too."), "repeat": num_prop("Times to press it (default 1)."),
                }),
                &["keys"]
            )
        ),
        tool(
            "ui_scroll",
            "Scrolls what is at a position (the screenshot's pixels) by dy pixels down (negative: up). Disassembly and Memory load what scrolls into view.",
            schema(
                json!({
                    "x": num_prop("Pixels from the left."), "y": num_prop("Pixels from the top."), "dy": num_prop("Pixels down."),
                }),
                &["x", "y", "dy"]
            )
        ),
        tool(
            "ui_commands",
            "The workbench's commands, as the command palette lists them: id, title, keybinding, and whether it can run now. query filters by words.",
            schema(
                json!({
                    "query": str_prop("Words to look for in titles and ids."),
                }),
                &[]
            )
        ),
        tool(
            "ui_run_command",
            "Runs a command by id (from ui_commands), with an argument for commands that take one, as the command palette would.",
            schema(
                json!({
                    "id": str_prop("The command id, e.g. console.openDisassembly."), "arg": str_prop("The argument, for commands that take one (an address, a path)."),
                }),
                &["id"]
            )
        ),
        tool(
            "ui_open",
            "Opens something in an editor: a file by path, or Disassembly or Memory at an address. Answers the editor opened.",
            schema(
                json!({
                    "path": str_prop("A file to open."),
                    "view": { "type": "string", "enum": ["disassembly", "memory"], "description": "disassembly or memory: open that view at address." },
                    "address": str_prop("Where to go, in hex: 0x00100000 or 100000."),
                    "cpu": str_prop("For disassembly: the CPU id (ee, iop on a PS2; arm9, arm7 on a DS); default the connected console's first CPU."),
                    "space": str_prop("For memory: the memory space id (ee-ram, ee on a PS2; arm9, main-ram on a DS); default the first CPU's code space."),
                }),
                &[]
            )
        ),
        tool(
            "ui_close",
            "Closes the active editor, or every editor (all: true).",
            schema(json!({ "all": bool_prop("Close every editor.") }), &[])
        ),
        tool(
            "ui_dialog_answer",
            "Windows' own dialogs (file pickers, save-as, questions such as \"Save changes?\") cannot be clicked: answer the next one ahead, then click what opens it. Within a minute, the next dialog takes path (a file or folder), or button (a question's button by its label), or cancel.",
            schema(
                json!({
                    "path": str_prop("For a file picker or save-as: the file or folder."),
                    "button": str_prop("For a question: the button's label (Save, Don't Save, Delete...)."),
                    "cancel": bool_prop("Cancel the next dialog."),
                }),
                &[]
            )
        ),
        tool(
            "ui_window",
            "Minimises, maximises or restores the Studio window.",
            schema(
                json!({
                    "action": { "type": "string", "enum": ["minimize", "maximize", "restore"], "description": "What to do." },
                }),
                &["action"]
            )
        ),
        tool(
            "ui_read_output",
            "The text of an Output channel (the whole of it, beyond what a screenshot shows): Emulator, Code Designer Studio, Claude... Without channel, lists the channels.",
            schema(
                json!({
                    "channel": str_prop("The channel's name."), "last": num_prop("Only the last this many lines."),
                }),
                &[]
            )
        ),
        tool(
            "ui_wait",
            "Waits for the UI (an emulator call, a load) before looking again: ms milliseconds, at most 10000.",
            schema(json!({ "ms": num_prop("Milliseconds to wait.") }), &["ms"])
        ),
        tool(
            "device_list",
            "What is connected to the emulator Studio runs: the game, every storage slot (memory cards, hard disks) with what is in it and the formats it takes, the expansion slots with what is fitted, and the controller ports. Start here for anything about save media or accessories.",
            schema(json!({}), &[])
        ),
        tool(
            "device_storage",
            "Changes a storage slot as Console Setup does: insert media (a file, or a folder for formats kept as folders), eject it, create new media (and insert it), or flush (write what the emulator holds to its file now). Slots that swap only while stopped need the game restarted.",
            schema(
                json!({
                    "action": { "type": "string", "enum": ["insert", "eject", "create", "flush"], "description": "What to do." },
                    "slot": str_prop("The slot id from device_list."),
                    "path": str_prop("insert / create: the file, or a folder for formats kept as folders."),
                    "format": str_prop("create: a format id from device_list (default: the slot's first file format)."),
                    "size": num_prop("create: bytes, for media made in several sizes; default the first listed."),
                    "insert": bool_prop("create: insert it as well (default true)."),
                }),
                &["action", "slot"]
            )
        ),
        tool(
            "device_expansion",
            "Fits an option in an expansion slot (device_list lists the slots and their options). Some take effect after a reset.",
            schema(
                json!({
                    "slot": str_prop("The expansion slot id."), "option": str_prop("The option id."),
                }),
                &["slot", "option"]
            )
        ),
    ])
}

/// One call, passed to the app: its answer as MCP content.
fn call(port: u16, token: &str, tool: &str, args: &Value) -> (Vec<Value>, bool) {
    let fail = |text: String| (vec![json!({ "type": "text", "text": text })], true);
    let mut stream = match TcpStream::connect(("127.0.0.1", port)) {
        Ok(s) => s,
        Err(e) => {
            return fail(format!(
                "Code Designer Studio is not reachable on port {port}: {e}. Is it still open?"
            ));
        }
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
    let request = json!({ "token": token, "tool": tool, "args": args });
    if writeln!(stream, "{request}").is_err() {
        return fail("Code Designer Studio closed the connection.".into());
    }
    let mut line = String::new();
    if BufReader::new(&stream).read_line(&mut line).is_err() || line.trim().is_empty() {
        return fail("Code Designer Studio did not answer.".into());
    }
    let Ok(reply) = serde_json::from_str::<Value>(&line) else {
        return fail("Code Designer Studio answered nonsense.".into());
    };
    let mut content = vec![
        json!({ "type": "text", "text": reply.get("text").and_then(Value::as_str).unwrap_or("") }),
    ];
    if let Some(png) = reply.get("png").and_then(Value::as_str) {
        content.push(json!({ "type": "image", "data": png, "mimeType": "image/png" }));
    }
    (
        content,
        reply
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    )
}

/// The server this process is.
pub struct Studio {
    /// Where the app listens; 0 for nowhere.
    port: u16,
    token: String,
    name: String,
    /// What the app's features registered on it, asked for once.
    features: OnceCell<Value>,
}

impl Studio {
    pub fn new(port: u16, token: String, name: Option<String>) -> Self {
        Self {
            port,
            token,
            name: name.unwrap_or_else(|| STUDIO.into()),
            features: OnceCell::new(),
        }
    }

    /// `{"tools", "instructions"}`, or nothing while the app does not answer.
    fn features(&self) -> Option<&Value> {
        if self.features.get().is_none() && self.port != 0 {
            let args = json!({ "server": self.name });
            let (content, error) =
                call(self.port, &self.token, super::ui_control::TOOL_LIST, &args);
            let text = content.first().and_then(|c| c["text"].as_str());
            if let Some(list) = text
                .filter(|_| !error)
                .and_then(|t| serde_json::from_str(t).ok())
            {
                let _ = self.features.set(list);
            }
        }
        self.features.get()
    }

    /// Every tool: on studio the UI's, then the features'.
    fn all_tools(&self) -> Vec<Value> {
        let mut list = if self.name == STUDIO {
            tools().as_array().cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        list.extend(
            self.features()
                .and_then(|f| f["tools"].as_array())
                .into_iter()
                .flatten()
                .cloned(),
        );
        list
    }

    fn instructions(&self) -> &str {
        if self.name == STUDIO {
            return INSTRUCTIONS;
        }
        self.features()
            .and_then(|f| f["instructions"].as_str())
            .unwrap_or_default()
    }

    /// Answers one JSON-RPC message (None for notifications).
    pub fn handle(&self, message: &Value) -> Option<Value> {
        let id = message.get("id").cloned();
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let reply = |result: Value| Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
        match method {
            "initialize" => reply(json!({
                "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": self.name, "version": env!("CARGO_PKG_VERSION") },
                "instructions": self.instructions(),
            })),
            "ping" => reply(json!({})),
            "tools/list" => reply(json!({ "tools": self.all_tools() })),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !self.all_tools().iter().any(|x| x["name"] == name) {
                    return Some(
                        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": format!("No tool {name}") } }),
                    );
                }
                let (content, is_error) = call(
                    self.port,
                    &self.token,
                    name,
                    params.get("arguments").unwrap_or(&json!({})),
                );
                reply(json!({ "content": content, "isError": is_error }))
            }
            _ if id.is_none() => None,
            _ => Some(
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("No method {method}") } }),
            ),
        }
    }
}

/// `--mcp-studio --port N [--server <name>]`: serves MCP on stdin/stdout until stdin closes. True when asked to.
pub fn serve_if_asked() -> bool {
    let args: Vec<String> = std::env::args().collect();
    if !args.iter().any(|a| a == "--mcp-studio") {
        return false;
    }
    let after = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let port: u16 = after("--port").and_then(|p| p.parse().ok()).unwrap_or(0);
    // The token comes in the environment, so other programs listing processes do not see it.
    let token = std::env::var(super::ui_control::TOKEN_ENV).unwrap_or_default();
    let studio = Studio::new(port, token, after("--server"));
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if let Some(answer) = studio.handle(&message) {
            let _ = writeln!(stdout, "{answer}");
            let _ = stdout.flush();
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_mcp_as_the_web_builds_server() {
        let studio = Studio::new(0, String::new(), None);
        let init = studio.handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}})).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "studio");
        let list = studio
            .handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .unwrap();
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(
            names.contains(&"ui_state")
                && names.contains(&"ui_screenshot")
                && names.contains(&"device_list")
        );
        assert!(
            studio
                .handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
                .is_none()
        );
        let unknown = studio
            .handle(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"nope"}}))
            .unwrap();
        assert_eq!(unknown["error"]["code"], -32602);
    }

    #[test]
    fn a_features_server_has_its_own_tools_alone() {
        let maps = Studio::new(0, String::new(), Some("map-editor".into()));
        let ask = |method: &str| maps.handle(&json!({ "id": 1, "method": method })).unwrap();
        assert_eq!(ask("tools/list")["result"]["tools"], json!([]));
        let list =
            json!({ "tools": [{ "name": "assets_open" }], "instructions": "Open a map first." });
        maps.features.set(list).unwrap();
        assert_eq!(
            ask("tools/list")["result"]["tools"][0]["name"],
            "assets_open"
        );
        let init = ask("initialize");
        assert_eq!(init["result"]["serverInfo"]["name"], "map-editor");
        assert_eq!(init["result"]["instructions"], "Open a map first.");
    }
}
