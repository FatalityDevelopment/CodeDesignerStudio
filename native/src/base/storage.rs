//! UI state per user (layout, the open folder), as `web/src/base/storage.ts` keeps it in localStorage: one JSON
//! object in `%APPDATA%\CodeDesignerStudio\native-state.json`, written whenever a value changes.

use std::{cell::RefCell, path::PathBuf};

use serde_json::{Map, Value};

thread_local! {
    static STATE: RefCell<Option<Map<String, Value>>> = const { RefCell::new(None) };
}

fn path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(base)
            .join("CodeDesignerStudio")
            .join("native-state.json"),
    )
}

fn with_state<R>(f: impl FnOnce(&mut Map<String, Value>) -> R) -> R {
    STATE.with(|cell| {
        let mut cell = cell.borrow_mut();
        let state = cell.get_or_insert_with(|| {
            path()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default()
        });
        f(state)
    })
}

pub fn get(key: &str) -> Option<Value> {
    with_state(|s| s.get(key).cloned())
}

pub fn get_bool(key: &str, default: bool) -> bool {
    get(key).and_then(|v| v.as_bool()).unwrap_or(default)
}

pub fn get_f32(key: &str, default: f32) -> f32 {
    get(key)
        .and_then(|v| v.as_f64())
        .map(|v| v as f32)
        .unwrap_or(default)
}

pub fn get_string(key: &str) -> Option<String> {
    get(key).and_then(|v| v.as_str().map(str::to_owned))
}

/// Sets `key` (or removes it for `Value::Null`) and writes the file.
pub fn set(key: &str, value: impl Into<Value>) {
    let text = with_state(|s| {
        match value.into() {
            Value::Null => s.remove(key),
            v => s.insert(key.to_owned(), v),
        };
        serde_json::to_string_pretty(s).unwrap_or_default()
    });
    if let Some(p) = path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, text);
    }
}
