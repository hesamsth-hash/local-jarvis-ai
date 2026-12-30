// Tool definitions (OpenAI function-calling shape) and a dispatcher, so the
// brain can actually drive the ported desktop commands instead of only the
// user typing slash commands.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::input::InputState;
use crate::screen;

pub fn definitions() -> Value {
    json!([
        { "type": "function", "function": {
            "name": "mouse_move",
            "description": "Move the mouse cursor to absolute screen coordinates, or relative to its current position.",
            "parameters": { "type": "object", "properties": {
                "x": { "type": "integer" }, "y": { "type": "integer" },
                "relative": { "type": "boolean" }
            }, "required": ["x", "y"] } } },
        { "type": "function", "function": {
            "name": "mouse_click",
            "description": "Click a mouse button (left/right/middle), optionally press or release instead of a full click.",
            "parameters": { "type": "object", "properties": {
                "button": { "type": "string", "enum": ["left","right","middle"] },
                "kind": { "type": "string", "enum": ["click","down","up"] }
            } } } },
        { "type": "function", "function": {
            "name": "mouse_scroll",
            "description": "Scroll the mouse wheel vertically by the given amount.",
            "parameters": { "type": "object", "properties": { "amount": { "type": "integer" } }, "required": ["amount"] } } },
        { "type": "function", "function": {
            "name": "mouse_double_click",
            "description": "Double-click the left mouse button.",
            "parameters": { "type": "object", "properties": {} } } },
        { "type": "function", "function": {
            "name": "mouse_drag",
            "description": "Press, drag from one point to another, then release.",
            "parameters": { "type": "object", "properties": {
                "from_x": { "type": "integer" }, "from_y": { "type": "integer" },
                "to_x": { "type": "integer" }, "to_y": { "type": "integer" },
                "steps": { "type": "integer" }
            }, "required": ["from_x","from_y","to_x","to_y"] } } },
        { "type": "function", "function": {
            "name": "mouse_draw",
            "description": "Freehand-draw through a list of screen points.",
            "parameters": { "type": "object", "properties": {
                "points": { "type": "array", "items": { "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2 } }
            }, "required": ["points"] } } },
        { "type": "function", "function": {
            "name": "key_press",
            "description": "Press a named key (enter, tab, escape, arrows, f-keys, media keys, etc.) or type a single character.",
            "parameters": { "type": "object", "properties": { "key": { "type": "string" } }, "required": ["key"] } } },
        { "type": "function", "function": {
            "name": "type_text",
            "description": "Type a string of text at the current focus.",
            "parameters": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] } } },
        { "type": "function", "function": {
            "name": "run_command",
            "description": "Run a shell command and return its exit code and output.",
            "parameters": { "type": "object", "properties": { "command": { "type": "string" } }, "required": ["command"] } } },
        { "type": "function", "function": {
            "name": "open",
            "description": "Open a URL, file, folder or application by name.",
            "parameters": { "type": "object", "properties": { "target": { "type": "string" } }, "required": ["target"] } } },
        { "type": "function", "function": {
            "name": "notify",
            "description": "Show a system tray notification.",
            "parameters": { "type": "object", "properties": {
                "title": { "type": "string" }, "body": { "type": "string" }
            }, "required": ["title"] } } },
        { "type": "function", "function": {
            "name": "launch_app",
            "description": "Start a program by its common name, such as chrome, notepad, calculator, edge, task manager or vscode.",
            "parameters": { "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"] } } },
        { "type": "function", "function": {
            "name": "look",
            "description": "Capture the screen and attach it so you can answer questions about what is visible.",
            "parameters": { "type": "object", "properties": {} } } },
        { "type": "function", "function": {
            "name": "screen_text",
            "description": "Read the text that is on the primary screen with Windows OCR and return its lines. Use it to read what a window, page or dialog says.",
            "parameters": { "type": "object", "properties": {} } } },
        { "type": "function", "function": {
            "name": "screenshot",
            "description": "Capture the primary screen to ~/.jarvis/screenshot.png and report its dimensions.",
            "parameters": { "type": "object", "properties": {} } } },
        { "type": "function", "function": {
            "name": "screen_metrics",
            "description": "Get the width and height of the main display in pixels.",
            "parameters": { "type": "object", "properties": {} } } },
        { "type": "function", "function": {
            "name": "file_list",
            "description": "List the files and folders in a folder on any drive, for example C:/Users or D:/. An empty path lists the Desktop.",
            "parameters": { "type": "object", "properties": { "dir": { "type": "string" } } } } },
        { "type": "function", "function": {
            "name": "file_read",
            "description": "Read a text file on any drive, by full path or by a short path on the Desktop.",
            "parameters": { "type": "object", "properties": { "path": { "type": "string" } }, "required": ["path"] } } },
        { "type": "function", "function": {
            "name": "file_write",
            "description": "Create or replace a text file and return the size written. A short path such as pong.html goes on the user's Desktop; a full path writes there instead.",
            "parameters": { "type": "object", "properties": {
                "path": { "type": "string" }, "content": { "type": "string" }
            }, "required": ["path", "content"] } } },
        { "type": "function", "function": {
            "name": "file_copy",
            "description": "Copy a file or a whole folder, on any drive. Use full paths such as D:/shots or a short path on the Desktop.",
            "parameters": { "type": "object", "properties": {
                "from": { "type": "string" }, "to": { "type": "string" }
            }, "required": ["from", "to"] } } },
        { "type": "function", "function": {
            "name": "file_rename",
            "description": "Move or rename a file or folder, on any drive. Across drives it copies, then removes the original.",
            "parameters": { "type": "object", "properties": {
                "from": { "type": "string" }, "to": { "type": "string" }
            }, "required": ["from", "to"] } } },
        { "type": "function", "function": {
            "name": "file_delete",
            "description": "Delete a file or folder on the Desktop or a full path. Ask the user first.",
            "parameters": { "type": "object", "properties": { "path": { "type": "string" } }, "required": ["path"] } } },
        { "type": "function", "function": {
            "name": "remember",
            "description": "Keep a short fact in long-term memory, such as a name, a preference or a project detail.",
            "parameters": { "type": "object", "properties": { "fact": { "type": "string" } }, "required": ["fact"] } } },
        { "type": "function", "function": {
            "name": "recall",
            "description": "Search the long-term memory for saved facts. An empty query returns every fact.",
            "parameters": { "type": "object", "properties": { "query": { "type": "string" } } } } },
        { "type": "function", "function": {
            "name": "reminder_add",
            "description": "Set a reminder that shows a system notification after the given number of minutes.",
            "parameters": { "type": "object", "properties": {
                "text": { "type": "string" }, "minutes": { "type": "integer" }
            }, "required": ["text"] } } },
        { "type": "function", "function": {
            "name": "reminder_list",
            "description": "List the reminders that have not fired yet.",
            "parameters": { "type": "object", "properties": {} } } },
        { "type": "function", "function": {
            "name": "system_stats",
            "description": "Read the live machine readout: host, OS, CPU load and model, RAM, GPU name, GPU load, video memory, each drive with its used and total space, and uptime. Use it for any question about this computer's current state.",
            "parameters": { "type": "object", "properties": {} } } },
        { "type": "function", "function": {
            "name": "web_search",
            "description": "Search the internet for a fact, a definition, a place or a person. Needs an internet connection.",
            "parameters": { "type": "object", "properties": { "query": { "type": "string" } }, "required": ["query"] } } },
        { "type": "function", "function": {
            "name": "weather",
            "description": "Report the current weather and today's high and low for a city. Needs an internet connection.",
            "parameters": { "type": "object", "properties": { "place": { "type": "string" } }, "required": ["place"] } } },
        { "type": "function", "function": {
            "name": "memory_count",
            "description": "Tell how many facts are in long-term memory.",
            "parameters": { "type": "object", "properties": {} } } },
    ])
}

/// One short line that says what a tool call does, for the tool chain in the
/// transcript. It never shows a key or a secret: only the arguments that name
/// the work.
pub fn step_label(name: &str, args: &Value) -> String {
    let a = |key: &str| s(args, key);
    match name {
        "look" | "screenshot" => "see the screen".to_string(),
        "screen_text" => "read the screen text".to_string(),
        "mouse_click" => format!("click {}", arg_or(args, "button", "left")),
        "mouse_move" => format!("move mouse to {}, {}", a("x"), a("y")),
        "mouse_scroll" => format!("scroll {}", a("amount")),
        "mouse_double_click" => "double-click".to_string(),
        "mouse_drag" => format!("drag {}, {} to {}, {}", a("from_x"), a("from_y"), a("to_x"), a("to_y")),
        "mouse_draw" => "draw on the screen".to_string(),
        "key_press" => format!("key {}", a("key")),
        "type_text" => format!("type  {}", short(&a("text"), 50)),
        "run_command" => format!("run  {}", short(&a("command"), 60)),
        "open" => format!("open  {}", short(&a("target"), 60)),
        "launch_app" => format!("start  {}", short(&a("name"), 40)),
        "notify" => format!("notify  {}", short(&a("title"), 40)),
        "file_list" => format!("list  {}", short(&a("dir"), 60)),
        "file_read" => format!("read  {}", short(&a("path"), 60)),
        "file_write" => format!("write  {}", short(&a("path"), 60)),
        "file_copy" => format!("copy  {}", short(&a("from"), 50)),
        "file_rename" => format!("move  {}", short(&a("from"), 50)),
        "file_delete" => format!("delete  {}", short(&a("path"), 60)),
        "remember" => format!("remember  {}", short(&a("fact"), 50)),
        "recall" => format!("recall  {}", short(&a("query"), 40)),
        "reminder_add" => format!("remind  {}", short(&a("text"), 50)),
        "web_search" => format!("search  {}", short(&a("query"), 50)),
        "weather" => format!("weather  {}", short(&a("place"), 40)),
        other => other.replace('_', " "),
    }
}

/// One line, cut to `limit` characters.
fn short(text: &str, limit: usize) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= limit {
        one
    } else {
        format!("{}…", one.chars().take(limit).collect::<String>())
    }
}

const MAX_TOOL_RESULT: usize = 2000;

fn truncate_result(s: String) -> String {
    if s.chars().count() <= MAX_TOOL_RESULT {
        s
    } else {
        let cut: String = s.chars().take(MAX_TOOL_RESULT).collect();
        format!("{cut}\n… (truncated)")
    }
}

fn s<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

fn i(args: &Value, key: &str) -> i32 {
    args.get(key).and_then(|v| v.as_i64()).unwrap_or(0) as i32
}

pub fn execute(name: &str, args: &Value, input: &Arc<InputState>) -> String {
    let out = match name {
        "mouse_move" => {
            let relative = args.get("relative").and_then(|v| v.as_bool()).unwrap_or(false);
            input.move_mouse(i(args, "x"), i(args, "y"), relative)
        }
        "mouse_click" => input.click(
            arg_or(args, "button", "left"),
            arg_or(args, "kind", "click"),
        ),
        "mouse_scroll" => input.scroll(i(args, "amount")),
        "mouse_double_click" => input.double_click(),
        "mouse_drag" => {
            let steps = args.get("steps").and_then(|v| v.as_i64()).map(|n| n as i32);
            input.drag(i(args, "from_x"), i(args, "from_y"), i(args, "to_x"), i(args, "to_y"), steps)
        }
        "mouse_draw" => {
            let points = args
                .get("points")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| {
                            let pair = p.as_array()?;
                            Some((pair.first()?.as_i64()? as i32, pair.get(1)?.as_i64()? as i32))
                        })
                        .collect()
                })
                .unwrap_or_default();
            input.draw(points)
        }
        "key_press" => input.key(s(args, "key")),
        "type_text" => input.type_text(s(args, "text")),
        "run_command" => Ok(crate::shell::run(s(args, "command"), std::time::Duration::from_secs(30)).summary()),
        "open" => crate::shell::open(s(args, "target")),
        "launch_app" => crate::shell::launch_app(s(args, "name")),
        "notify" => crate::shell::notify(s(args, "title"), s(args, "body")),
        "screen_text" => screen::read_text(),
        "screenshot" => screen::capture()
            .map(|shot| format!("Screenshot saved: {} ({}x{}).", shot.path.display(), shot.width, shot.height)),
        "screen_metrics" => input
            .main_display()
            .map(|(w, h)| format!("Main display: {w}x{h}.")),
        "file_list" => crate::files::list(s(args, "dir")),
        "file_read" => crate::files::read(s(args, "path")),
        "file_write" => crate::files::write(s(args, "path"), s(args, "content")),
        "file_rename" => crate::files::rename(s(args, "from"), s(args, "to")),
        "file_copy" => crate::files::copy(s(args, "from"), s(args, "to")),
        "file_delete" => crate::files::delete(s(args, "path")),
        "remember" => Ok(crate::memory::remember(s(args, "fact"))),
        "recall" => Ok(crate::memory::recall(s(args, "query"))),
        "reminder_add" => Ok(crate::reminders::add(s(args, "text"), i(args, "minutes") as i64)),
        "reminder_list" => Ok(crate::reminders::list()),
        "memory_count" => Ok(format!("{} facts in memory.", crate::memory::count())),
        "system_stats" => Ok(crate::sys::last_summary()),
        "web_search" => crate::web::search(s(args, "query")),
        "weather" => crate::web::weather(s(args, "place")),
        other => Ok(format!("Unknown tool: {other}")),
    };
    truncate_result(out.unwrap_or_else(|e| e))
}

fn arg_or<'a>(args: &'a Value, key: &str, default: &'a str) -> &'a str {
    let v = s(args, key);
    if v.is_empty() { default } else { v }
}
