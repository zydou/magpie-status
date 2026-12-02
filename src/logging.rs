//! JSONL logging, one line per event to stderr. The daemon's stderr is
//! redirected to the log file by whoever spawned it; `daemon` in the
//! foreground prints the same lines to the terminal.

use serde_json::json;

pub fn log(msg: &str, extra: &[(&str, &str)]) {
    let mut o = json!({
        "ts": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
        "msg": msg,
    });
    for (k, v) in extra {
        if let Some(obj) = o.as_object_mut() {
            obj.insert((*k).to_string(), json!(v));
        }
    }
    eprintln!("{o}");
}
