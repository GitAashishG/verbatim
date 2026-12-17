//! Local history: every recording and transcript, kept on this Mac only.
//!
//! `~/Library/Application Support/Verbatim/history/YYYY/MM/DD/<id>.flac` + `<id>.json` (dirs 0700, files 0600).
//! Audio streams to `<id>.flac.part` while recording and is renamed when the take ends, before any upload;
//! a `.part` left by a crash is a playable FLAC and is recovered at the next launch. JSON is replaced atomically.

use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const SCHEMA: u32 = 2;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Version {
    pub at: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fell_back: Option<String>,
    pub style: String,
    pub locale: String,
    pub phrases_count: usize,
    /// FNV-1a 64 of the phrase list; the list itself is saved once as `history/phrases/<hash>.txt`.
    pub phrases_hash: String,
    pub auth_ms: u64,
    pub request_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_to_text_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polish_input_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polished_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polish_model: Option<String>,
    #[serde(default)]
    pub polish_auth_ms: u64,
    #[serde(default)]
    pub polish_request_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polish_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Entry {
    pub schema: u32,
    pub id: String,
    pub app_version: String,
    /// "microphone", "file" or "recovered".
    pub source: String,
    /// "recording", "recorded" (saved, not transcribed yet), "transcribed", "failed", "cancelled", "recovered".
    pub status: String,
    pub started_at: String,
    #[serde(default)]
    pub stopped_at: Option<String>,
    #[serde(default)]
    pub duration_s: f64,
    /// Audio file name, next to this JSON.
    pub audio: String,
    #[serde(default)]
    pub audio_bytes: u64,
    /// Every transcription of this audio, oldest first (re-transcribing appends).
    #[serde(default)]
    pub versions: Vec<Version>,
    /// The latest speech-to-text output.
    #[serde(default)]
    pub raw_text: Option<String>,
    /// The latest successful polished output, if any.
    #[serde(default)]
    pub polished_text: Option<String>,
    /// What the user kept: the machine output, or their edit of it in the result window.
    #[serde(default)]
    pub final_text: Option<String>,
    #[serde(default)]
    pub edited: bool,
    #[serde(default)]
    pub copied: bool,
    #[serde(default)]
    pub pasted: bool,
}

pub fn root() -> PathBuf {
    crate::config::data_dir().join("history")
}

fn mkdirs(p: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(p)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn local_now() -> (i32, u32, u32, u32, u32, u32, i64, u32) {
    let ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let mut t = local_time(now_secs());
    t.7 = ns;
    t
}

/// Local time of a Unix timestamp as (year, month, day, hour, minute, second, utc offset seconds, 0).
fn local_time(t: i64) -> (i32, u32, u32, u32, u32, u32, i64, u32) {
    #[repr(C)]
    struct Tm {
        sec: i32,
        min: i32,
        hour: i32,
        mday: i32,
        mon: i32,
        year: i32,
        wday: i32,
        yday: i32,
        isdst: i32,
        gmtoff: i64,
        zone: *const i8,
    }
    unsafe extern "C" {
        fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    }
    let mut tm = Tm {
        sec: 0,
        min: 0,
        hour: 0,
        mday: 0,
        mon: 0,
        year: 0,
        wday: 0,
        yday: 0,
        isdst: 0,
        gmtoff: 0,
        zone: std::ptr::null(),
    };
    unsafe { localtime_r(&t, &mut tm) };
    (
        tm.year + 1900,
        tm.mon as u32 + 1,
        tm.mday as u32,
        tm.hour as u32,
        tm.min as u32,
        tm.sec as u32,
        tm.gmtoff,
        0,
    )
}

/// ISO 8601 local time with offset, e.g. 2026-12-02T12:04:05-08:00.
pub fn now_iso() -> String {
    let (y, mo, d, h, mi, s, off, _) = local_now();
    let sign = if off < 0 { '-' } else { '+' };
    format!(
        "{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}{sign}{:02}:{:02}",
        off.abs() / 3600,
        off.abs() % 3600 / 60
    )
}

impl Entry {
    pub fn new(source: &str) -> Self {
        let (y, mo, d, h, mi, s, _, ns) = local_now();
        let id = format!(
            "{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}-{:04x}",
            (ns >> 8) & 0xffff ^ std::process::id() & 0xffff
        );
        Self {
            schema: SCHEMA,
            audio: format!("{id}.flac"),
            id,
            app_version: env!("CARGO_PKG_VERSION").into(),
            source: source.into(),
            status: "recording".into(),
            started_at: now_iso(),
            ..Default::default()
        }
    }

    pub fn dir(&self) -> PathBuf {
        dir_for(&self.id)
    }
    pub fn audio_path(&self) -> PathBuf {
        self.dir().join(&self.audio)
    }
    pub fn part_path(&self) -> PathBuf {
        self.dir().join(format!("{}.part", self.audio))
    }
    fn json_path(&self) -> PathBuf {
        self.dir().join(format!("{}.json", self.id))
    }

    /// Creates the day folder, writes the JSON and opens the `.part` audio file.
    pub fn begin(&self) -> std::io::Result<File> {
        mkdirs(&self.dir())?;
        self.save()?;
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .read(true)
            .mode(0o600)
            .open(self.part_path())
    }

    /// Atomic replace: temp file, fsync, rename.
    pub fn save(&self) -> std::io::Result<()> {
        mkdirs(&self.dir())?;
        let path = self.json_path();
        let tmp = path.with_extension("json.tmp");
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        f.sync_all()?;
        fs::rename(&tmp, &path)
    }

    pub fn text(&self) -> &str {
        self.final_text
            .as_deref()
            .or(self.polished_text.as_deref())
            .or(self.raw_text.as_deref())
            .unwrap_or("")
    }

    /// Latest machine output before the user's manual edits.
    pub fn model_text(&self) -> &str {
        self.polished_text
            .as_deref()
            .or(self.raw_text.as_deref())
            .unwrap_or("")
    }
}

/// `20261202-...` -> history/2026/12/02
pub fn dir_for(id: &str) -> PathBuf {
    let d = id.get(..8).unwrap_or("00000000");
    root().join(&d[..4]).join(&d[4..6]).join(&d[6..8])
}

/// Writes a finished take's audio (for sources that don't stream, e.g. a file) with 0600 permissions, atomically.
pub fn write_audio(e: &Entry, flac: &[u8]) -> std::io::Result<()> {
    mkdirs(&e.dir())?;
    let tmp = e.part_path();
    let mut f = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(flac)?;
    f.sync_all()?;
    fs::rename(&tmp, e.audio_path())
}

/// Moves the streamed `.part` into place.
pub fn seal_audio(e: &Entry) -> std::io::Result<()> {
    fs::rename(e.part_path(), e.audio_path())
}

static LOCK: Mutex<()> = Mutex::new(());

pub fn load(id: &str) -> Option<Entry> {
    let p = dir_for(id).join(format!("{id}.json"));
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

/// Load, change, save: serialised so the worker and the UI never overwrite each other's fields.
pub fn update(id: &str, f: impl FnOnce(&mut Entry)) -> Option<Entry> {
    let _g = LOCK.lock().unwrap();
    let mut e = load(id)?;
    f(&mut e);
    if let Err(err) = e.save() {
        eprintln!("history: cannot save {id}: {err}");
    }
    Some(e)
}

pub fn save_new(e: &Entry) {
    let _g = LOCK.lock().unwrap();
    if let Err(err) = e.save() {
        eprintln!("history: cannot save {}: {err}", e.id);
    }
}

/// FNV-1a 64 over the phrases (newline-joined); also stores the list once for later training runs.
pub fn phrases_hash(phrases: &[String]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    let joined = phrases.join("\n");
    for b in joined.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    let hash = format!("{h:016x}");
    let dir = root().join("phrases");
    let p = dir.join(format!("{hash}.txt"));
    if !phrases.is_empty() && !p.exists() && mkdirs(&dir).is_ok() {
        let _ = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&p)
            .and_then(|mut f| f.write_all(joined.as_bytes()));
    }
    hash
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n != "phrases") {
                walk(&p, out);
            }
        } else {
            out.push(p);
        }
    }
}

/// All entries, newest first.
pub fn list() -> Vec<Entry> {
    let mut files = Vec::new();
    walk(&root(), &mut files);
    let mut v: Vec<Entry> = files
        .iter()
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| serde_json::from_slice(&fs::read(p).ok()?).ok())
        .collect();
    v.sort_by(|a, b| b.id.cmp(&a.id));
    v
}

/// (recordings, bytes on disk)
pub fn usage() -> (usize, u64) {
    let mut files = Vec::new();
    walk(&root(), &mut files);
    let n = files
        .iter()
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .count();
    let bytes = files
        .iter()
        .filter_map(|p| p.metadata().ok())
        .map(|m| m.len())
        .sum();
    (n, bytes)
}

/// Seals `.part` audio left by a crash or forced quit. Returns how many were recovered.
pub fn recover() -> usize {
    let mut files = Vec::new();
    walk(&root(), &mut files);
    let mut n = 0;
    for p in files
        .iter()
        .filter(|p| p.to_string_lossy().ends_with(".flac.part"))
    {
        let name = p.file_name().unwrap().to_string_lossy();
        let id = name.trim_end_matches(".flac.part").to_string();
        let mut e = load(&id).unwrap_or_else(|| Entry {
            id: id.clone(),
            audio: format!("{id}.flac"),
            schema: SCHEMA,
            app_version: env!("CARGO_PKG_VERSION").into(),
            source: "recovered".into(),
            ..Default::default()
        });
        if seal_audio(&e).is_ok() {
            e.status = "recovered".into();
            e.audio_bytes = e.audio_path().metadata().map(|m| m.len()).unwrap_or(0);
            save_new(&e);
            n += 1;
        }
    }
    n
}

/// Entries recorded more than `days` ago (none when `days` is 0). Age comes from the id (local start time),
/// not file times, which change on every save.
pub fn older_than(days: u32) -> Vec<Entry> {
    if days == 0 {
        return Vec::new();
    }
    let (y, mo, d, h, mi, s, _, _) = local_time(now_secs() - days as i64 * 86_400);
    let cutoff = format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}");
    list()
        .into_iter()
        .filter(|e| e.status != "recording" && e.id.as_str() < cutoff.as_str())
        .collect()
}

/// Deletes entries older than `days` (0 keeps everything). Returns how many were removed.
pub fn prune(days: u32) -> usize {
    let old = older_than(days);
    for e in &old {
        let _ = fs::remove_file(e.audio_path());
        let _ = fs::remove_file(e.json_path());
    }
    old.len()
}

pub fn remove(e: &Entry) -> Vec<PathBuf> {
    vec![e.audio_path(), e.json_path()]
}

/// One JSON object per transcribed recording: audio path, raw and final text, and metadata.
pub fn export_jsonl(path: &Path) -> std::io::Result<usize> {
    let mut f = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    let mut n = 0;
    for e in list().into_iter().rev() {
        let Some(raw) = e.raw_text.as_ref() else {
            continue;
        };
        let last = e.versions.iter().rev().find(|v| v.raw_text.is_some());
        let line = serde_json::json!({
            "id": e.id,
            "audio": e.audio_path(),
            "audio_format": "flac, 16 kHz, mono, 16-bit",
            "duration_s": e.duration_s,
            "raw_text": raw,
            "polished_text": e.polished_text,
            "final_text": e.final_text.as_deref().unwrap_or(raw),
            "edited": e.edited,
            "model": last.map(|v| v.model.as_str()),
            "polish_model": last.and_then(|v| v.polish_model.as_deref()),
            "polish_error": last.and_then(|v| v.polish_error.as_deref()),
            "phrases_hash": last.map(|v| v.phrases_hash.as_str()),
            "phrases_file": last.map(|v| root().join("phrases").join(format!("{}.txt", v.phrases_hash))),
            "started_at": e.started_at,
            "source": e.source,
            "status": e.status,
            "app_version": e.app_version,
        });
        writeln!(f, "{line}")?;
        n += 1;
    }
    f.sync_all()?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_sort_by_time_and_map_to_day_folders() {
        let e = Entry::new("microphone");
        assert_eq!(e.id.len(), "20261202-120405-ab12".len());
        let d = e.dir();
        let tail: Vec<_> = d
            .iter()
            .rev()
            .take(3)
            .map(|s| s.to_string_lossy().to_string())
            .collect();
        assert_eq!(tail[2], &e.id[..4]);
        assert_eq!(tail[1], &e.id[4..6]);
        assert_eq!(tail[0], &e.id[6..8]);
        assert!(now_iso().len() == 25, "{}", now_iso());
    }

    #[test]
    fn old_history_loads_without_polish_fields() {
        let value = r#"{"schema":1,"id":"20261202-120405-ab12","app_version":"0.1.4","source":"microphone","status":"transcribed","started_at":"2026-12-02T12:04:05-07:00","audio":"20261202-120405-ab12.flac","raw_text":"raw","final_text":"raw","versions":[]}"#;
        let entry: Entry = serde_json::from_str(value).unwrap();
        assert_eq!(entry.text(), "raw");
        assert!(entry.polished_text.is_none());
    }
}
