//! JSONL logging: one line per event, to stderr and to a small in-memory
//! ring. The daemon's stderr goes to /dev/null when it is spawned, so the
//! ring is what `status` reads back — no log file to grow, rotate or
//! delete.

use std::sync::Mutex;

const KEEP: usize = 200;

static RING: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn log(msg: &str, extra: &[(&str, &str)]) {
    let mut o = serde_json::json!({
        "ts": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
        "msg": msg,
    });
    for (k, v) in extra {
        if let Some(obj) = o.as_object_mut() {
            obj.insert((*k).to_string(), serde_json::json!(v));
        }
    }
    let line = o.to_string();
    eprintln!("{line}");
    let mut ring = RING.lock().unwrap();
    ring.push(line);
    if ring.len() > KEEP {
        ring.remove(0);
    }
}

/// The ring's lines, oldest first.
pub fn recent() -> Vec<String> {
    RING.lock().unwrap().clone()
}
