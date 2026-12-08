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
            "name": "screenshot",
            "description": "Capture the primary screen to ~/.jarvis/screenshot.png and report its dimensions.",
            "parameters": { "type": "object", "properties": {} } } },
        { "type": "function", "function": {
            "name": "screen_metrics",
            "description": "Get the width and height of the main display in pixels.",
            "parameters": { "type": "object", "properties": {} } } },
    ])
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

pub fn execute(name: &str, args: &Value, input: &Arc<InputState>) -> String {
    let get_i = |key: &str| args.get(key).and_then(|v| v.as_i64()).map(|n| n as i32);
    let get_str = |key: &str| args.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();

    let out = match name {
        "mouse_move" => {
            let x = get_i("x").unwrap_or(0);
            let y = get_i("y").unwrap_or(0);
            let relative = args.get("relative").and_then(|v| v.as_bool()).unwrap_or(false);
            input.move_mouse(x, y, relative).unwrap_or_else(|e| e)
        }
        "mouse_click" => {
            let button = get_str("button");
            let button = if button.is_empty() { "left".to_string() } else { button };
            let kind = get_str("kind");
            let kind = if kind.is_empty() { "click".to_string() } else { kind };
            input.click(&button, &kind).unwrap_or_else(|e| e)
        }
        "mouse_scroll" => {
            let amount = get_i("amount").unwrap_or(0);
            input.scroll(amount).unwrap_or_else(|e| e)
        }
        "mouse_double_click" => input.double_click().unwrap_or_else(|e| e),
        "mouse_drag" => {
            let x1 = get_i("from_x").unwrap_or(0);
            let y1 = get_i("from_y").unwrap_or(0);
            let x2 = get_i("to_x").unwrap_or(0);
            let y2 = get_i("to_y").unwrap_or(0);
            let steps = args.get("steps").and_then(|v| v.as_i64()).map(|n| n as i32);
            input.drag(x1, y1, x2, y2, steps).unwrap_or_else(|e| e)
        }
        "mouse_draw" => {
            let mut points = Vec::new();
            if let Some(arr) = args.get("points").and_then(|v| v.as_array()) {
                for p in arr {
                    if let Some(pair) = p.as_array() {
                        if pair.len() >= 2 {
                            let x = pair[0].as_i64().unwrap_or(0) as i32;
                            let y = pair[1].as_i64().unwrap_or(0) as i32;
                            points.push((x, y));
                        }
                    }
                }
            }
            input.draw(points).unwrap_or_else(|e| e)
        }
        "key_press" => {
            let key = get_str("key");
            input.key(&key).unwrap_or_else(|e| e)
        }
        "type_text" => {
            let text = get_str("text");
            input.type_text(&text).unwrap_or_else(|e| e)
        }
        "run_command" => {
            let cmd = get_str("command");
            let out = crate::shell::run(&cmd, std::time::Duration::from_secs(30));
            out.summary()
        }
        "open" => {
            let target = get_str("target");
            crate::shell::open(&target).unwrap_or_else(|e| e)
        }
        "notify" => {
            let title = get_str("title");
            let body = get_str("body");
            crate::shell::notify(&title, &body).unwrap_or_else(|e| e)
        }
        "screenshot" => match screen::capture() {
            Ok(shot) => format!("Screenshot saved: {} ({}x{}).", shot.path.display(), shot.width, shot.height),
            Err(e) => e,
        },
        "screen_metrics" => match input.main_display() {
            Ok((w, h)) => format!("Main display: {w}x{h}."),
            Err(e) => e,
        },
        other => format!("Unknown tool: {other}"),
    };
    truncate_result(out)
}
