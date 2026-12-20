//! Arena Bridge v3 (Rust rewrite, Android/Termux-first).
//! Compatible HTTP surface: GET /health, /tools, /prompt; POST /call, /exec, /mcp;
//! GET/PUT/DELETE /files?path=...  Stdlib-light: tiny_http + serde_json + sha2.

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tiny_http::{Header, Request, Response, Server, StatusCode};

const VERSION: &str = "3.3.0-rust.1";
const SYSTEM_PREFIXES: [&str; 6] = ["/system", "/vendor", "/proc", "/sys", "/dev", "/product"];

static START: OnceLock<Instant> = OnceLock::new();
static CONFIG: OnceLock<Config> = OnceLock::new();
static CFG_PATH: OnceLock<PathBuf> = OnceLock::new();
static AUDIT_TX: OnceLock<mpsc::Sender<String>> = OnceLock::new();
static PROCS: OnceLock<Mutex<HashMap<String, ProcSession>>> = OnceLock::new();
static RATE: OnceLock<Mutex<HashMap<String, VecDeque<Instant>>>> = OnceLock::new();
static PLUGINS: OnceLock<Mutex<Vec<Plugin>>> = OnceLock::new();
static PLUGIN_ERRORS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static CATALOG_CACHE: OnceLock<Mutex<(u64, std::sync::Arc<Vec<Value>>)>> = OnceLock::new();
static CATALOG_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Clone)]
struct Config {
    host: String,
    port: u16,
    admin_hashes: HashSet<String>,
    readonly_hash: Option<String>,
    write_roots: Option<Vec<PathBuf>>, // None = unrestricted (except deny/system)
    disabled: HashSet<String>,
    rate_per_min: usize,
    bash_default_timeout: u64,
    bash_max_timeout: u64,
    max_upload_mb: u64,
    max_call_mb: u64,
    audit_max_mb: u64,
    file_read_max_mb: u64,
    tool_output_cap: usize,
    max_sessions: u64,
    audit_enabled: bool,
    cors_origin: String,
    bash_env: HashMap<String, String>,
    plugins_enabled: bool,
    plugins_dir: PathBuf,
    plugin_timeout: u64,
    skills_enabled: bool,
    skills_dir: PathBuf,
    agent_commands: Vec<String>,
    telegram_bot_token: String,
    telegram_chat_id: String,
    mastodon_instance: String,
    mastodon_access_token: String,
    raw: Value,
}
fn cfg() -> &'static Config { CONFIG.get().expect("config not loaded") }
fn cfg_path() -> &'static PathBuf { CFG_PATH.get().expect("config path not set") }
fn cfg_dir() -> PathBuf { cfg_path().parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from(".")) }

#[derive(Debug)]
struct ApiError { status: u16, msg: String }
impl ApiError {
    fn new(status: u16, msg: impl Into<String>) -> Self { Self { status, msg: msg.into() } }
}
type TResult<T> = Result<T, ApiError>;
fn err<T>(status: u16, msg: impl Into<String>) -> TResult<T> { Err(ApiError::new(status, msg)) }

fn sha_hex(s: &str) -> String {
    let mut h = Sha256::new(); h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}
fn home_dir() -> PathBuf {
    if let Ok(h) = std::env::var("HOME") { if !h.is_empty() { return PathBuf::from(h); } }
    PathBuf::from("/root")
}
fn set_mode_600(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o600));
    }
}

// ---------------- config ----------------
fn default_raw() -> Value {
    json!({
        "host": "127.0.0.1", "port": 8788,
        "token_sha256": "", "readonly_token_sha256": "",
        "allowed_write_roots": [home_dir().to_string_lossy(), "/storage/emulated/0", "/sdcard"],
        "disabled_tools": [], "rate_limit_per_min": 600,
        "bash_default_timeout_sec": 120, "bash_max_timeout_sec": 1800,
        "max_upload_mb": 1024, "max_call_mb": 25, "audit_max_mb": 10,
        "file_read_max_mb": 256, "tool_output_cap_chars": 200000,
        "max_sessions": 32, "audit_enabled": true, "cors_allow_origin": "",
        "bash_env": {},
        "plugins_enabled": true, "plugins_dir": "", "plugin_timeout_sec": 30,
        "skills_enabled": true, "skills_dir": "",
        "agent_commands": [],
        "telegram_bot_token": "", "telegram_chat_id": "",
        "mastodon_instance": "", "mastodon_access_token": "",
        "write_pidfile": true
    })
}
fn save_raw(path: &Path, raw: &Value) -> TResult<()> {
    if let Some(parent) = path.parent() { fs::create_dir_all(parent).map_err(|e| ApiError::new(500, e.to_string()))?; }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(raw).unwrap()).map_err(|e| ApiError::new(500, e.to_string()))?;
    fs::rename(&tmp, path).map_err(|e| ApiError::new(500, e.to_string()))?;
    set_mode_600(path);
    Ok(())
}
fn load_raw(path: &Path) -> Value {
    if path.exists() {
        if let Ok(t) = fs::read_to_string(path) {
            if let Ok(v) = serde_json::from_str::<Value>(&t) {
                let mut d = default_raw();
                if let (Some(dm), Some(vm)) = (d.as_object_mut(), v.as_object()) {
                    for (k, val) in vm { dm.insert(k.clone(), val.clone()); }
                }
                return d;
            }
        }
        eprintln!("{}", json!({"event":"config_parse_failed","path":path.to_string_lossy()}));
        return default_raw();
    }
    let d = default_raw();
    if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
    let _ = save_raw(path, &d);
    d
}
fn get_str(v: &Value, k: &str, def: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or(def).to_string()
}
fn get_u64(v: &Value, k: &str, def: u64) -> u64 {
    v.get(k).and_then(|x| x.as_u64()).unwrap_or(def)
}
fn get_bool(v: &Value, k: &str, def: bool) -> bool {
    v.get(k).and_then(|x| x.as_bool()).unwrap_or(def)
}
fn load_config(path: &Path, host_override: Option<&str>, port_override: u16) -> Config {
    let mut raw = load_raw(path);
    let mut admin: HashSet<String> = HashSet::new();
    if let Ok(tok) = std::env::var("BRIDGE_TOKEN") { if !tok.is_empty() { admin.insert(sha_hex(&tok)); } }
    let cfg_hash = get_str(&raw, "token_sha256", "");
    if !cfg_hash.is_empty() { admin.insert(cfg_hash.to_lowercase()); }
    if admin.is_empty() {
        // generate + persist stable admin token (raw only in token.txt)
        let raw_tok = {
            let bytes: Vec<u8> = (0..32).map(|_| (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) % 251) as u8).collect();
            // mix pid + time for entropy in stdlib-only build
            let mut seed = format!("{}-{}-{:?}", raw_tok_seed(), std::process::id(), std::time::Instant::now());
            seed.push_str(&bytes.iter().map(|b| b.to_string()).collect::<String>());
            let mut out = String::new();
            let mut cur = seed;
            while out.len() < 43 { let h = sha_hex(&cur); out.push_str(&h); cur = format!("{}-{}", cur, h); }
            out[..43].to_string()
        };
        let cdir = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
        let tpath = cdir.join("token.txt");
        if let Some(parent) = tpath.parent() { let _ = fs::create_dir_all(parent); }
        let _ = fs::write(&tpath, format!("{}\n", raw_tok)); set_mode_600(&tpath);
        admin.insert(sha_hex(&raw_tok));
        if let Some(m) = raw.as_object_mut() { m.insert("token_sha256".into(), Value::String(sha_hex(&raw_tok))); }
        let _ = save_raw(path, &raw);
        eprintln!("{}", json!({"event":"generated_admin_token_file","path":tpath.to_string_lossy()}));
    }
    let readonly_hash = {
        let h = get_str(&raw, "readonly_token_sha256", "");
        if h.is_empty() { None } else { Some(h.to_lowercase()) }
    };
    let write_roots: Option<Vec<PathBuf>> = match raw.get("allowed_write_roots") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(a.iter().filter_map(|x| x.as_str()).map(|s| normalize_path_str(s)).collect()),
        Some(_) => None,
    };
    let disabled: HashSet<String> = raw.get("disabled_tools").and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default();
    let plugins_dir = {
        let p = get_str(&raw, "plugins_dir", "");
        if p.is_empty() {
            path.parent().map(|x| x.join("plugins")).unwrap_or_else(|| PathBuf::from("plugins"))
        } else { normalize_path_str(&p) }
    };
    let skills_dir = {
        let p = get_str(&raw, "skills_dir", "");
        if p.is_empty() {
            path.parent().map(|x| x.join("skills")).unwrap_or_else(|| PathBuf::from("skills"))
        } else { normalize_path_str(&p) }
    };
    let agent_commands: Vec<String> = raw.get("agent_commands").and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|x| x.to_string())).collect()).unwrap_or_default();
    let telegram_chat_id = raw.get("telegram_chat_id")
        .map(|v| v.as_str().map(|x| x.to_string()).unwrap_or_else(|| v.to_string())).unwrap_or_default();
    let bash_env: HashMap<String, String> = raw.get("bash_env").and_then(|v| v.as_object())
        .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|val| (k.clone(), val.to_string()))).collect())
        .unwrap_or_default();
    Config {
        host: host_override.map(|s| s.to_string()).unwrap_or_else(|| get_str(&raw, "host", "127.0.0.1")),
        port: if port_override != 0 { port_override } else { get_u64(&raw, "port", 8788) as u16 },
        admin_hashes: admin, readonly_hash, write_roots, disabled,
        rate_per_min: get_u64(&raw, "rate_limit_per_min", 600) as usize,
        bash_default_timeout: get_u64(&raw, "bash_default_timeout_sec", 120),
        bash_max_timeout: get_u64(&raw, "bash_max_timeout_sec", 1800),
        max_upload_mb: get_u64(&raw, "max_upload_mb", 1024),
        max_call_mb: get_u64(&raw, "max_call_mb", 25),
        audit_max_mb: get_u64(&raw, "audit_max_mb", 10),
        file_read_max_mb: get_u64(&raw, "file_read_max_mb", 256),
        tool_output_cap: get_u64(&raw, "tool_output_cap_chars", 200000).max(1000) as usize,
        max_sessions: get_u64(&raw, "max_sessions", 32),
        audit_enabled: get_bool(&raw, "audit_enabled", true),
        cors_origin: get_str(&raw, "cors_allow_origin", ""),
        bash_env,
        plugins_enabled: get_bool(&raw, "plugins_enabled", true),
        plugins_dir,
        plugin_timeout: get_u64(&raw, "plugin_timeout_sec", 30),
        skills_enabled: get_bool(&raw, "skills_enabled", true),
        skills_dir,
        agent_commands,
        telegram_bot_token: get_str(&raw, "telegram_bot_token", ""),
        telegram_chat_id,
        mastodon_instance: get_str(&raw, "mastodon_instance", ""),
        mastodon_access_token: get_str(&raw, "mastodon_access_token", ""),
        raw,
    }
}
fn raw_tok_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x9e3779b9)
}
fn make_readonly_token(path: &Path) -> i32 {
    let mut raw = load_raw(path);
    let mut out = String::new();
    let mut cur = format!("{}-{}-ro", raw_tok_seed(), std::process::id());
    while out.len() < 43 { let h = sha_hex(&cur); out.push_str(&h); cur = format!("{}-{}", cur, h); }
    let raw_tok = out[..43].to_string();
    let cdir = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    if let Some(parent) = cdir.clone().parent() { let _ = fs::create_dir_all(parent); }
    let _ = fs::create_dir_all(&cdir);
    let tpath = cdir.join("token_readonly.txt");
    let _ = fs::write(&tpath, format!("{}\n", raw_tok)); set_mode_600(&tpath);
    if let Some(m) = raw.as_object_mut() { m.insert("readonly_token_sha256".into(), Value::String(sha_hex(&raw_tok))); }
    let _ = save_raw(path, &raw);
    println!("{}", json!({"event":"readonly_token_created","token_file":tpath.to_string_lossy(),
                           "note":"raw token is only in that file (0600); config stores its SHA-256"}));
    0
}
fn auth_scope(header: &str) -> Option<String> {
    let tok = header.trim().strip_prefix("Bearer ").or_else(|| header.trim().strip_prefix("bearer "))?;
    let h = sha_hex(tok.trim());
    let c = cfg();
    if c.admin_hashes.contains(&h) { return Some("admin".into()); }
    if let Some(rh) = &c.readonly_hash { if *rh == h { return Some("read".into()); } }
    None
}
fn check_rate(ip: &str) -> bool {
    let limit = cfg().rate_per_min;
    if limit == 0 { return true; }
    let lock = RATE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = lock.lock().unwrap();
    let dq = map.entry(ip.to_string()).or_insert_with(VecDeque::new);
    let now = Instant::now();
    while let Some(t) = dq.front() { if now.duration_since(*t) > Duration::from_secs(60) { dq.pop_front(); } else { break; } }
    if dq.len() >= limit { return false; }
    dq.push_back(now); true
}

// ---------------- audit ----------------
fn redact(v: &Value, key: &str) -> Value {
    match v {
        Value::Object(m) => {
            let mut out = Map::new();
            for (k, val) in m { out.insert(k.clone(), redact(val, k)); }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().take(50).map(|x| redact(x, key)).collect()),
        Value::String(s) => {
            let lk = key.to_lowercase();
            if (lk.contains("token") || lk.contains("password") || lk.contains("secret") || lk.contains("api_key") || lk.contains("authorization")) && s.chars().count() > 12 {
                return Value::String("REDACTED".into());
            }
            let mut out = s.clone();
            // Bearer .... -> Bearer REDACTED (manual, no regex crate)
            if let Some(pos) = out.to_lowercase().find("bearer ") {
                let start = pos + 7; let rest = &out[start..];
                let take: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
                if take.chars().count() >= 8 { out = format!("{}{}", &out[..pos + 7], "REDACTED"); }
            }
            for pat in ["TOKEN=", "PASSWORD=", "SECRET=", "API_KEY="] {
                if let Some(pos) = out.find(pat) {
                    let tail_start = pos + pat.len();
                    let head = out[..tail_start].to_string();
                    out = format!("{}{}", head, "REDACTED");
                }
            }
            Value::String(out.chars().take(2000).collect())
        }
        _ => v.clone(),
    }
}
fn audit_writer(rx: mpsc::Receiver<String>) {
    let logp = cfg_dir().join("audit-v2.jsonl");
    let maxb = cfg().audit_max_mb * 1024 * 1024;
    for line in rx {
        if let Ok(m) = fs::metadata(&logp) {
            if m.len() > maxb {
                for i in (1..=3).rev() {
                    let src = logp.with_extension(format!("jsonl.{}", i));
                    let dst = logp.with_extension(format!("jsonl.{}", i + 1));
                    if src.exists() { let _ = fs::rename(&src, &dst); }
                }
                let _ = fs::rename(&logp, logp.with_extension("jsonl.1"));
            }
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&logp) {
            let _ = writeln!(f, "{}", line);
        }
    }
}
fn audit(tool: &str, args: &Value, ok: bool, ms: f64, err: Option<String>) {
    if CONFIG.get().map(|c| !c.audit_enabled).unwrap_or(false) { return; }
    if let Some(tx) = AUDIT_TX.get() {
        let e = json!({"ts": chrono_like_ts(), "tool": tool, "args": redact(args, ""),
                       "ok": ok, "ms": (ms * 10.0).round() / 10.0, "error": err.map(|s| s.chars().take(400).collect::<String>())});
        let _ = tx.send(e.to_string());
    }
}
fn chrono_like_ts() -> String {
    // local time via TZ-naive formatting from epoch is complex in stdlib; use epoch secs + marker.
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("epoch:{}", secs)
}

// ---------------- paths ----------------
fn normalize_path(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => { out.pop(); }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() { out.push("/"); }
    out
}
fn normalize_path_str(s: &str) -> PathBuf {
    let expanded = if let Some(rest) = s.strip_prefix("~/") { home_dir().join(rest) }
        else if s == "~" { home_dir() } else { PathBuf::from(s) };
    let abs = if expanded.is_absolute() { expanded } else { std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")).join(expanded) };
    normalize_path(&abs)
}
fn abspath_str(p: &str) -> TResult<PathBuf> {
    if p.is_empty() { return err(400, "path required"); }
    Ok(normalize_path_str(p))
}
fn is_denied(p: &Path) -> bool {
    let low = p.to_string_lossy().to_lowercase();
    let parts: HashSet<String> = p.components().filter_map(|c| c.as_os_str().to_str().map(|s| s.to_lowercase())).collect();
    for d in [".ssh", ".aws", ".gnupg", ".kube", ".azure", ".docker"] { if parts.contains(d) { return true; } }
    let base = p.file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    if [".env", "credentials", "id_rsa", "id_ed25519", "id_ecdsa"].contains(&base.as_str()) { return true; }
    for suf in [".pem", ".key", ".p12", ".pfx", ".kdbx"] { if base.ends_with(suf) { return true; } }
    if (low.contains("google-chrome") || low.contains("chromium") || low.contains(".mozilla")) && low.contains("profile") { return true; }
    false
}
fn is_system_path(p: &Path) -> bool {
    let s = p.to_string_lossy();
    SYSTEM_PREFIXES.iter().any(|pre| s == *pre || s.starts_with(&format!("{}/", pre)))
}
fn check_read_path(p: &str) -> TResult<PathBuf> {
    let ap = abspath_str(p)?;
    if is_denied(&ap) { return err(403, format!("credential/sensitive path blocked: {}", ap.display())); }
    Ok(ap)
}
fn check_write_path(p: &str) -> TResult<PathBuf> {
    let ap = abspath_str(p)?;
    if is_denied(&ap) { return err(403, format!("credential/sensitive path blocked: {}", ap.display())); }
    if is_system_path(&ap) { return err(403, format!("system path blocked: {}", ap.display())); }
    if let Some(roots) = &cfg().write_roots {
        // resolve parent symlinks where possible
        let mut rp = ap.clone();
        if let (Some(parent), Some(base)) = (ap.parent(), ap.file_name()) {
            if let Ok(canon_parent) = fs::canonicalize(parent) { rp = canon_parent.join(base); }
        }
        let ok = roots.iter().any(|r| {
            let rr = fs::canonicalize(r).unwrap_or_else(|_| r.clone());
            rp == rr || rp.starts_with(&rr)
        });
        if !ok { return err(403, format!("path outside allowed write roots: {}", ap.display())); }
    }
    Ok(ap)
}
fn move_path(src: &Path, dst: &Path) -> TResult<()> {
    if fs::rename(src, dst).is_ok() { return Ok(()); }
    // cross-filesystem fallback
    if src.is_dir() {
        fs::create_dir_all(dst).map_err(|e| ApiError::new(500, e.to_string()))?;
        for ent in fs::read_dir(src).map_err(|e| ApiError::new(500, e.to_string()))? {
            let ent = ent.map_err(|e| ApiError::new(500, e.to_string()))?;
            move_path(&ent.path(), &dst.join(ent.file_name()))?;
        }
        fs::remove_dir(src).map_err(|e| ApiError::new(500, e.to_string()))?;
    } else {
        fs::copy(src, dst).map_err(|e| ApiError::new(500, e.to_string()))?;
        fs::remove_file(src).map_err(|e| ApiError::new(500, e.to_string()))?;
    }
    Ok(())
}
fn move_to_trash(ap: &Path) -> TResult<PathBuf> {
    let home = home_dir();
    let s = ap.to_string_lossy().to_string();
    if s == "/" || *ap == *home || s == "/storage/emulated/0" || s == "/sdcard" || is_system_path(ap) {
        return err(403, format!("refusing to delete protected path: {}", ap.display()));
    }
    let stamp = chrono_like_ts().replace("epoch:", "");
    let dest_dir = cfg_dir().join("trash").join(stamp);
    fs::create_dir_all(&dest_dir).map_err(|e| ApiError::new(500, e.to_string()))?;
    let base = ap.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "item".into());
    let mut dest = dest_dir.join(&base); let mut n = 1;
    while dest.exists() { dest = dest_dir.join(format!("{}.{}", base, n)); n += 1; }
    move_path(ap, &dest)?;
    Ok(dest)
}
fn cap_text(s: &str, cap: usize) -> (String, bool) {
    if s.chars().count() <= cap { return (s.to_string(), false); }
    let half = cap / 2;
    let head: String = s.chars().take(half).collect();
    let tail: String = s.chars().rev().take(half).collect::<Vec<_>>().into_iter().rev().collect();
    (format!("{}\n...[truncated]...\n{}", head, tail), true)
}

// ---------------- subprocess helper ----------------
#[cfg(unix)]
extern "C" { fn setpgid(pid: i32, pgid: i32) -> i32; fn kill(pid: i32, sig: i32) -> i32; }
fn shell_path() -> String {
    if let Ok(sh) = std::env::var("SHELL") { if !sh.is_empty() && Path::new(&sh).exists() { return sh; } }
    for c in ["bash", "sh"] { if let Some(p) = which(c) { return p; } }
    "/bin/sh".into()
}
fn which(prog: &str) -> Option<String> {
    if prog.contains('/') {
        let p = PathBuf::from(prog);
        return if p.exists() { Some(prog.to_string()) } else { None };
    }
    let path_var = std::env::var("PATH").unwrap_or_default();
    for dir in path_var.split(':') {
        let cand = PathBuf::from(dir).join(prog);
        if cand.exists() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(m) = fs::metadata(&cand) { if m.permissions().mode() & 0o111 != 0 { return Some(cand.to_string_lossy().to_string()); } }
            }
            return Some(cand.to_string_lossy().to_string());
        }
    }
    None
}
struct Capture { code: Option<i32>, stdout: String, stderr: String, timed_out: bool, ms: u64 }
fn run_capture(mut cmd: Command, timeout_sec: u64) -> Capture {
    let t0 = Instant::now();
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| { setpgid(0, 0); Ok(()) });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Capture { code: None, stdout: String::new(), stderr: e.to_string(), timed_out: false, ms: t0.elapsed().as_millis() as u64 },
    };
    let mut o_rx = None; let mut e_rx = None;
    if let Some(mut so) = child.stdout.take() {
        let (tx, rx) = mpsc::channel(); o_rx = Some(rx);
        std::thread::spawn(move || { let mut b = Vec::new(); let _ = so.read_to_end(&mut b); let _ = tx.send(b); });
    }
    if let Some(mut se) = child.stderr.take() {
        let (tx, rx) = mpsc::channel(); e_rx = Some(rx);
        std::thread::spawn(move || { let mut b = Vec::new(); let _ = se.read_to_end(&mut b); let _ = tx.send(b); });
    }
    let pid = child.id() as i32;
    let deadline = Instant::now() + Duration::from_secs(timeout_sec.max(1));
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    #[cfg(unix)] unsafe { kill(-pid, 9); }
                    let _ = child.kill(); let _ = child.wait(); break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(_) => break,
        }
    }
    let code = child.try_wait().ok().flatten().and_then(|s| s.code());
    let collect = |rx: &Option<mpsc::Receiver<Vec<u8>>>| -> String {
        if let Some(r) = rx {
            match r.recv_timeout(Duration::from_secs(2)) {
                Ok(b) => String::from_utf8_lossy(&b).to_string(),
                Err(_) => String::new(),
            }
        } else { String::new() }
    };
    Capture { code, stdout: collect(&o_rx), stderr: collect(&e_rx), timed_out, ms: t0.elapsed().as_millis() as u64 }
}
fn arg_str<'a>(args: &'a Value, k: &str) -> Option<&'a str> { args.get(k).and_then(|v| v.as_str()) }
fn arg_u64(args: &Value, k: &str, def: u64) -> u64 { args.get(k).and_then(|v| v.as_u64()).unwrap_or(def) }

// ---------------- tools ----------------
fn t_bash(args: &Value) -> TResult<Value> {
    let command = arg_str(args, "command").unwrap_or("");
    if command.is_empty() { return err(400, "command required"); }
    let timeout = arg_u64(args, "timeout_sec", cfg().bash_default_timeout).clamp(1, cfg().bash_max_timeout);
    let cwd = match arg_str(args, "cwd") {
        Some(c) => { let p = abspath_str(c)?; if !p.is_dir() { return err(400, format!("cwd not a directory: {}", p.display())); } p }
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
    };
    let mut cmd = Command::new(shell_path());
    cmd.arg("-c").arg(command).current_dir(&cwd);
    for (k, v) in &cfg().bash_env { cmd.env(k, v); }
    if let Some(envobj) = args.get("env").and_then(|v| v.as_object()) {
        for (k, v) in envobj { if let Some(s) = v.as_str() { cmd.env(k, s); } }
    }
    let cap = run_capture(cmd, timeout);
    let (o, ot) = cap_text(&cap.stdout, cfg().tool_output_cap);
    let (e, et) = cap_text(&cap.stderr, cfg().tool_output_cap);
    Ok(json!({"ok": cap.code == Some(0), "exit_code": cap.code, "timed_out": cap.timed_out,
              "duration_ms": cap.ms, "stdout": o, "stderr": e, "stdout_truncated": ot,
              "stderr_truncated": et, "cwd": cwd.display().to_string()}))
}
fn t_read_file(args: &Value) -> TResult<Value> {
    let p = check_read_path(arg_str(args, "path").unwrap_or(""))?;
    if !p.is_file() { return err(404, format!("not a file: {}", p.display())); }
    let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ["png", "jpg", "jpeg", "gif", "webp"].contains(&ext.as_str()) {
        if size > 10 * 1024 * 1024 { return err(413, "image too large for read_file (use GET /files)"); }
        let bytes = fs::read(&p).map_err(|e| ApiError::new(500, e.to_string()))?;
        return Ok(json!({"path": p.display().to_string(), "size": size, "kind": "image",
                         "content_base64": b64(&bytes)}));
    }
    if size > cfg().file_read_max_mb * 1024 * 1024 { return err(413, "file too large for read_file (use GET /files)"); }
    let text = fs::read(&p).map(|b| String::from_utf8_lossy(&b).to_string()).map_err(|e| ApiError::new(500, e.to_string()))?;
    let lines: Vec<&str> = text.lines().collect();
    let offset = arg_u64(args, "offset", 0) as usize;
    let limit = arg_u64(args, "limit", 10000) as usize;
    let sel: Vec<&str> = lines.iter().skip(offset).take(limit).cloned().collect();
    let numbered: Vec<String> = sel.iter().enumerate()
        .map(|(i, l)| format!("{}|{}", offset + i + 1, l)).collect();
    Ok(json!({"path": p.display().to_string(), "size": size, "total_lines": lines.len(),
              "offset": offset, "content": sel.join("\n"), "numbered_content": numbered.join("\n")}))
}
fn b64(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(T[(b[0] >> 2) as usize] as char);
        out.push(T[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { T[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(b[2] & 63) as usize] as char } else { '=' });
    }
    out
}
fn unb64(s: &str) -> TResult<Vec<u8>> {
    // small decoder (inputs are tool-sized); skip whitespace
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let val = |c: u8| -> Option<u32> {
        match c { b'A'..=b'Z' => Some((c - b'A') as u32), b'a'..=b'z' => Some((c - b'a' + 26) as u32),
                  b'0'..=b'9' => Some((c - b'0' + 52) as u32), b'+' => Some(62), b'/' => Some(63), b'=' => Some(0), _ => None }
    };
    if clean.len() % 4 != 0 { return err(400, "invalid base64 length"); }
    let mut out = Vec::new();
    for ch in clean.chunks(4) {
        let mut n: u32 = 0;
        for &c in ch { n = (n << 6) | val(c).ok_or_else(|| ApiError::new(400, "invalid base64"))?; }
        let pad = ch.iter().filter(|&&c| c == b'=').count();
        out.push((n >> 16) as u8);
        if pad < 2 { out.push((n >> 8) as u8); }
        if pad < 1 { out.push(n as u8); }
    }
    Ok(out)
}
fn t_write_file(args: &Value) -> TResult<Value> {
    let p = check_write_path(arg_str(args, "path").unwrap_or(""))?;
    let content = args.get("content").and_then(|v| v.as_str()).ok_or_else(|| ApiError::new(400, "content required"))?;
    if let Some(parent) = p.parent() { fs::create_dir_all(parent).map_err(|e| ApiError::new(500, e.to_string()))?; }
    let mut f = OpenOptions::new().create(true).append(args.get("append").and_then(|v| v.as_bool()).unwrap_or(false)).truncate(!args.get("append").and_then(|v| v.as_bool()).unwrap_or(false)).write(true)
        .open(&p).map_err(|e| ApiError::new(500, e.to_string()))?;
    f.write_all(content.as_bytes()).map_err(|e| ApiError::new(500, e.to_string()))?;
    Ok(json!({"path": p.display().to_string(), "bytes": fs::metadata(&p).map(|m| m.len()).unwrap_or(0),
              "appended": args.get("append").and_then(|v| v.as_bool()).unwrap_or(false)}))
}
fn t_edit_file(args: &Value) -> TResult<Value> {
    let p = check_write_path(arg_str(args, "path").unwrap_or(""))?;
    let old = arg_str(args, "old_text").unwrap_or("");
    let new = arg_str(args, "new_text").unwrap_or("");
    if old.is_empty() { return err(400, "old_text required"); }
    let text = fs::read_to_string(&p).map_err(|e| ApiError::new(500, e.to_string()))?;
    let n = text.matches(old).count();
    if n != 1 { return err(400, format!("old_text found {} times (need exactly 1) in {}", n, p.display())); }
    fs::write(&p, text.replacen(old, new, 1)).map_err(|e| ApiError::new(500, e.to_string()))?;
    Ok(json!({"path": p.display().to_string(), "bytes": fs::metadata(&p).map(|m| m.len()).unwrap_or(0)}))
}
fn entry_json(full: &Path) -> Option<Value> {
    let md = fs::metadata(full).ok()?;
    let mtime = md.modified().ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs()).unwrap_or(0);
    Some(json!({"path": full.display().to_string(),
                "name": full.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default(),
                "type": if full.is_dir() { "dir" } else { "file" },
                "size": md.len(), "modified_epoch": mtime}))
}
fn t_list_dir(args: &Value) -> TResult<Value> {
    let p = check_read_path(arg_str(args, "path").unwrap_or("."))?;
    if !p.is_dir() { return err(404, format!("not a directory: {}", p.display())); }
    let recursive = args.get("recursive").and_then(|v| v.as_bool()).unwrap_or(false);
    let mut out: Vec<Value> = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<Value>, depth: usize) {
        if out.len() >= 500 || depth > 8 { return; }
        if let Ok(rd) = fs::read_dir(dir) {
            let mut names: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|x| x.path())).collect();
            names.sort();
            for full in names {
                if is_denied(&full) { continue; }
                if let Some(e) = entry_json(&full) { out.push(e); }
                if full.is_dir() { walk(&full, out, depth + 1); }
                if out.len() >= 500 { return; }
            }
        }
    }
    if recursive { walk(&p, &mut out, 0); }
    else if let Ok(rd) = fs::read_dir(&p) {
        let mut names: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|x| x.path())).collect(); names.sort();
        for full in names { if let Some(e) = entry_json(&full) { out.push(e); } }
    }
    Ok(json!({"path": p.display().to_string(), "entries": out, "truncated": out.len() >= 500}))
}
fn glob_match(pattern: &str, name: &str) -> bool {
    // tiny glob: * and ? only
    let p: Vec<char> = pattern.chars().collect(); let s: Vec<char> = name.chars().collect();
    fn m(p: &[char], s: &[char]) -> bool {
        if p.is_empty() { return s.is_empty(); }
        if p[0] == '*' {
            for i in 0..=s.len() { if m(&p[1..], &s[i..]) { return true; } }
            return false;
        }
        if s.is_empty() { return false; }
        if p[0] == '?' || p[0] == s[0] { return m(&p[1..], &s[1..]); }
        false
    }
    m(&p, &s)
}
fn t_search_files(args: &Value) -> TResult<Value> {
    let base = check_read_path(arg_str(args, "path").unwrap_or("."))?;
    let q = arg_str(args, "query").or_else(|| arg_str(args, "pattern")).unwrap_or("");
    if q.is_empty() { return err(400, "query required"); }
    let regex = args.get("regex").and_then(|v| v.as_bool()).unwrap_or(false);
    let globp = arg_str(args, "glob").unwrap_or("*");
    let maxr = arg_u64(args, "max_results", 100).min(1000) as usize;
    let mut files: Vec<PathBuf> = Vec::new();
    if base.is_file() { files.push(base.clone()); }
    else if base.is_dir() {
        fn collect(dir: &Path, out: &mut Vec<PathBuf>, globp: &str) {
            if let Ok(rd) = fs::read_dir(dir) {
                for e in rd.flatten() {
                    let p = e.path();
                    let name = e.file_name().to_string_lossy().to_string();
                    if p.is_dir() {
                        if [".git", "node_modules", "__pycache__"].contains(&name.as_str()) || is_denied(&p) { continue; }
                        collect(&p, out, globp);
                    } else if glob_match(globp, &name) { out.push(p); }
                }
            }
        }
        collect(&base, &mut files, globp);
    }
    let mut hits: Vec<Value> = Vec::new();
    for fp in files {
        if is_denied(&fp) { continue; }
        if fs::metadata(&fp).map(|m| m.len()).unwrap_or(0) > 1024 * 1024 { continue; }
        let text = match fs::read(&fp) { Ok(b) => String::from_utf8_lossy(&b).to_string(), Err(_) => continue };
        for (i, ln) in text.lines().enumerate() {
            let found = if regex { simple_regex_search(q, ln) } else { ln.contains(q) };
            if found {
                hits.push(json!({"path": fp.display().to_string(), "line": i + 1,
                                  "text": ln.trim().chars().take(300).collect::<String>()}));
                if hits.len() >= maxr { return Ok(json!({"matches": hits, "truncated": true})); }
            }
        }
    }
    Ok(json!({"matches": hits, "truncated": false}))
}
fn simple_regex_search(pat: &str, text: &str) -> bool {
    // Deliberately tiny fallback: treat regex as literal if it uses no class escapes,
    // otherwise do a very small subset by splitting on common alternation metachars.
    if !pat.contains('\\') && !pat.contains('[') && !pat.contains('(') && !pat.contains('|') {
        return text.contains(pat.trim_matches(|c| c == '^' || c == '$' || c == '.'));
    }
    // crude: try each | alternative as literal substring
    pat.split('|').any(|alt| {
        let a = alt.trim().trim_matches(|c| c == '^' || c == '$' || c == '.' || c == '(' || c == ')');
        !a.is_empty() && text.contains(a)
    })
}
fn t_delete_path(args: &Value) -> TResult<Value> {
    let p = check_write_path(arg_str(args, "path").unwrap_or(""))?;
    if !p.exists() { return err(404, format!("not found: {}", p.display())); }
    let dest = move_to_trash(&p)?;
    Ok(json!({"path": p.display().to_string(), "trashed_to": dest.display().to_string(), "permanent": false}))
}
fn t_file_get(args: &Value) -> TResult<Value> {
    let p = check_read_path(arg_str(args, "path").unwrap_or(""))?;
    if !p.is_file() { return err(404, format!("not a file: {}", p.display())); }
    let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    if size > cfg().max_upload_mb * 1024 * 1024 { return err(413, "file too large for file_get (use GET /files)"); }
    let bytes = fs::read(&p).map_err(|e| ApiError::new(500, e.to_string()))?;
    Ok(json!({"path": p.display().to_string(), "size": size, "content_base64": b64(&bytes)}))
}
fn t_file_put(args: &Value) -> TResult<Value> {
    let p = check_write_path(arg_str(args, "path").unwrap_or(""))?;
    let raw = unb64(arg_str(args, "data_base64").unwrap_or(""))?;
    if raw.len() as u64 > cfg().max_upload_mb * 1024 * 1024 { return err(413, "upload too large"); }
    if let Some(parent) = p.parent() { fs::create_dir_all(parent).map_err(|e| ApiError::new(500, e.to_string()))?; }
    let tmp = p.with_extension("part-tmp");
    fs::write(&tmp, &raw).map_err(|e| ApiError::new(500, e.to_string()))?;
    fs::rename(&tmp, &p).map_err(|e| ApiError::new(500, e.to_string()))?;
    Ok(json!({"path": p.display().to_string(), "bytes": raw.len()}))
}
fn read_trim(path: &str) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}
fn loadavg() -> Option<Value> {
    read_trim("/proc/loadavg").map(|s| Value::Array(s.split_whitespace().take(3).map(|x| Value::String(x.into())).collect()))
}
fn meminfo() -> Value {
    let mut total = 0u64; let mut avail = 0u64;
    if let Ok(t) = fs::read_to_string("/proc/meminfo") {
        for ln in t.lines() {
            let ps: Vec<&str> = ln.split_whitespace().collect();
            if ps.len() >= 2 {
                if ps[0] == "MemTotal:" { total = ps[1].parse().unwrap_or(0); }
                if ps[0] == "MemAvailable:" { avail = ps[1].parse().unwrap_or(0); }
            }
        }
    }
    let pct: Value = if total > 0 { json!(((avail as f64 / total as f64) * 1000.0).round() / 10.0) } else { Value::Null };
    json!({"total_mb": total / 1024, "available_mb": avail / 1024, "available_pct": pct})
}
fn getprop(k: &str) -> Option<String> {
    if which("getprop").is_none() { return None; }
    let mut gp = Command::new("getprop");
    gp.arg(k);
    let cap = run_capture(gp, 3);
    let v = cap.stdout.trim().to_string();
    if v.is_empty() { None } else { Some(v) }
}
fn pidfile_info(name: &str) -> Value {
    let p = cfg_dir().join(name);
    if let Ok(s) = fs::read_to_string(&p) {
        if let Ok(pid) = s.trim().parse::<i32>() {
            let comm = read_trim(&format!("/proc/{}/comm", pid));
            return json!({"pid": pid, "comm": comm});
        }
    }
    Value::Null
}
fn t_sysinfo(_args: &Value) -> TResult<Value> {
    let mut android = Map::new();
    for k in ["ro.soc.model", "ro.product.model", "ro.build.version.release", "ro.build.version.sdk"] {
        if let Some(v) = getprop(k) { android.insert(k.into(), Value::String(v)); }
    }
    let gov = read_trim("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor")
        .unwrap_or_else(|| "locked (permission denied)".into());
    let mut freqs = Vec::new();
    for i in 0..8 {
        let cur = read_trim(&format!("/sys/devices/system/cpu/cpu{}/cpufreq/scaling_cur_freq", i))
            .and_then(|s| s.parse::<u64>().ok()).map(|v| v / 1000);
        let mx = read_trim(&format!("/sys/devices/system/cpu/cpu{}/cpufreq/cpuinfo_max_freq", i))
            .and_then(|s| s.parse::<u64>().ok()).map(|v| v / 1000);
        if cur.is_some() || mx.is_some() { freqs.push(json!({"cpu": i, "cur_mhz": cur, "max_mhz": mx})); }
    }
    let uname = read_trim("/proc/sys/kernel/osrelease").unwrap_or_default();
    Ok(json!({"version": VERSION, "uptime_sec": START.get().map(|t| t.elapsed().as_secs()).unwrap_or(0),
              "platform": std::env::consts::OS, "arch": std::env::consts::ARCH,
              "python_or_rust": format!("rust {}", env!("CARGO_PKG_VERSION")),
              "kernel": uname, "android": Value::Object(android),
              "cpu_count": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
              "loadavg": loadavg(), "memory": meminfo(), "governor": gov,
              "cpufreq_mhz": freqs, "thermal": "unavailable (Android locked)",
              "disk_free_mb_home": disk_free(&home_dir()) / 1_000_000,
              "disk_home_free_bytes": disk_free(&home_dir()),
              "bridge_pidfile": pidfile_info("bridge.pid"),
              "tunnel_pidfile": pidfile_info("tunnel.pid"),
              "cwd": std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default()}))
}
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
extern "C" { fn statvfs(path: *const u8, buf: *mut u64) -> i32; }
fn disk_free(p: &Path) -> u64 {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    unsafe {
        if let Ok(cs) = std::ffi::CString::new(p.to_string_lossy().as_bytes()) {
            let mut buf = [0u64; 16];
            if statvfs(cs.as_ptr() as *const u8, buf.as_mut_ptr()) == 0 {
                return buf[4].saturating_mul(buf[0]); // f_bavail * f_bsize
            }
        }
    }
    if let Some(df) = which("df") {
        let mut c = Command::new(&df);
        c.arg("-Pk").arg(p);
        let cap = run_capture(c, 10);
        if cap.code == Some(0) {
            if let Some(line) = cap.stdout.lines().nth(1) {
                let f: Vec<&str> = line.split_whitespace().collect();
                if f.len() >= 4 { if let Ok(kb) = f[3].parse::<u64>() { return kb * 1024; } }
            }
        }
    }
    0
}
fn run_argv(argv: &[&str], timeout: u64) -> Capture {
    let mut c = Command::new(argv[0]);
    if argv.len() > 1 { c.args(&argv[1..]); }
    run_capture(c, timeout)
}
fn t_adb_devices(_args: &Value) -> TResult<Value> {
    if which("adb").is_none() { return err(501, "adb not found on this host"); }
    let cap = run_argv(&["adb", "devices"], 15);
    let mut devs = Vec::new();
    for ln in cap.stdout.lines().skip(1) {
        let ps: Vec<&str> = ln.split_whitespace().collect();
        if ps.len() >= 2 { devs.push(json!({"id": ps[0], "state": ps[1]})); }
    }
    Ok(json!({"devices": devs}))
}
fn t_adb_connect(args: &Value) -> TResult<Value> {
    if which("adb").is_none() { return err(501, "adb not found on this host"); }
    let target = arg_str(args, "target").unwrap_or("");
    let valid = target.split(':').count() == 2 && !target.is_empty()
        && target.rsplit(':').next().and_then(|p| p.parse::<u32>().ok()).map(|p| (1..=65535).contains(&p)).unwrap_or(false)
        && target.chars().all(|c| c.is_ascii_alphanumeric() || "._:-".contains(c));
    if !valid { return err(400, "target must be host:port"); }
    let cap = run_argv(&["adb", "connect", target], 20);
    Ok(json!({"target": target, "output": cap.stdout.trim(), "ok": cap.code == Some(0)}))
}
fn adb_shell_blocked(cmd: &str) -> Option<String> {
    let low = cmd.to_lowercase();
    for pat in ["su ", "sudo ", "magisk", "reboot", "fastboot", "dd if=", "> /sys/", ">/sys/", "> /proc/", ">/proc/"] {
        if low.contains(pat) { return Some(pat.into()); }
    }
    if low == "su" { return Some("su".into()); }
    if low.contains("setprop") {
        for w in ["perf", "thermal", "cpufreq"] { if low.contains(w) { return Some("setprop-perf".into()); } }
    }
    None
}
fn t_adb_shell(args: &Value) -> TResult<Value> {
    let command = arg_str(args, "command").unwrap_or("");
    if command.is_empty() { return err(400, "command required"); }
    if let Some(pat) = adb_shell_blocked(command) {
        return err(403, format!("adb shell command blocked by safety policy (pattern: {})", pat));
    }
    if which("adb").is_none() { return err(501, "adb not found on this host"); }
    let timeout = arg_u64(args, "timeout_sec", 30).min(300);
    let mut argv: Vec<String> = vec!["adb".into()];
    if let Some(s) = arg_str(args, "serial") { argv.push("-s".into()); argv.push(s.into()); }
    argv.push("shell".into()); argv.push(command.to_string());
    let refs: Vec<&str> = argv.iter().map(|s| s.as_str()).collect();
    let cap = run_argv(&refs, timeout);
    let (o, ot) = cap_text(&cap.stdout, cfg().tool_output_cap);
    let (e, et) = cap_text(&cap.stderr, cfg().tool_output_cap);
    Ok(json!({"ok": cap.code == Some(0), "exit_code": cap.code, "timed_out": cap.timed_out,
              "stdout": o, "stderr": e, "stdout_truncated": ot, "stderr_truncated": et}))
}
fn t_wake_lock(_args: &Value) -> TResult<Value> {
    if which("termux-wake-lock").is_none() { return err(501, "termux-wake-lock not found (Termux:API?)"); }
    let cap = run_argv(&["termux-wake-lock"], 15);
    Ok(json!({"ok": cap.code == Some(0), "output": cap.stdout.trim()}))
}
fn t_wake_unlock(_args: &Value) -> TResult<Value> {
    if which("termux-wake-unlock").is_none() { return err(501, "termux-wake-unlock not found"); }
    let cap = run_argv(&["termux-wake-unlock"], 15);
    Ok(json!({"ok": cap.code == Some(0), "output": cap.stdout.trim()}))
}

// ---- process sessions ----
struct ProcSession {
    child: Mutex<Child>,
    stdin: Mutex<Option<std::process::ChildStdin>>,
    log_path: PathBuf,
    cursor: Mutex<u64>,
    started: Instant,
    command: String,
}
fn procs() -> &'static Mutex<HashMap<String, ProcSession>> {
    PROCS.get_or_init(|| Mutex::new(HashMap::new()))
}
fn t_start_process(args: &Value) -> TResult<Value> {
    let command = arg_str(args, "command").unwrap_or("");
    if command.is_empty() { return err(400, "command required"); }
    let cwd = match arg_str(args, "cwd") {
        Some(c) => { let p = abspath_str(c)?; if !p.is_dir() { return err(400, format!("cwd not a directory: {}", p.display())); } p }
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
    };
    if cfg().max_sessions > 0 && procs().lock().unwrap().len() >= cfg().max_sessions as usize {
        return err(429, "max background sessions reached (max_sessions)"); }
    let sid = format!("proc_{}", &sha_hex(&format!("{}-{}-{}", command, std::process::id(), raw_tok_seed()))[..12]);
    let logdir = cfg_dir().join("processes");
    fs::create_dir_all(&logdir).map_err(|e| ApiError::new(500, e.to_string()))?;
    let logp = logdir.join(format!("{}.log", sid));
    let logf = OpenOptions::new().create(true).append(true).open(&logp).map_err(|e| ApiError::new(500, e.to_string()))?;
    let logf2 = logf.try_clone().map_err(|e| ApiError::new(500, e.to_string()))?;
    let mut cmd = Command::new(shell_path());
    cmd.arg("-c").arg(command).current_dir(&cwd)
        .stdin(Stdio::piped()).stdout(Stdio::from(logf)).stderr(Stdio::from(logf2));
    for (k, v) in &cfg().bash_env { cmd.env(k, v); }
    if let Some(envobj) = args.get("env").and_then(|v| v.as_object()) {
        for (k, v) in envobj { if let Some(s) = v.as_str() { cmd.env(k, s); } }
    }
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| { setpgid(0, 0); Ok(()) });
    }
    let mut child = cmd.spawn().map_err(|e| ApiError::new(500, e.to_string()))?;
    let pid = child.id();
    let stdin = child.stdin.take();
    procs().lock().unwrap().insert(sid.clone(), ProcSession {
        child: Mutex::new(child), stdin: Mutex::new(stdin), log_path: logp.clone(),
        cursor: Mutex::new(0), started: Instant::now(), command: command.chars().take(300).collect(),
    });
    Ok(json!({"session_id": sid, "pid": pid, "log": logp.display().to_string(), "running": true}))
}
fn with_proc<R>(sid: &str, f: impl FnOnce(&ProcSession) -> TResult<R>) -> TResult<R> {
    let map = procs().lock().unwrap();
    let pr = map.get(sid).ok_or_else(|| ApiError::new(404, format!("unknown session: {}", sid)))?;
    f(pr)
}
fn t_read_process_output(args: &Value) -> TResult<Value> {
    let sid = arg_str(args, "session_id").unwrap_or("").to_string();
    let timeout = arg_u64(args, "timeout_sec", 5).min(120);
    let tail_lines = arg_u64(args, "tail_lines", 0) as usize;
    let drain = args.get("drain").and_then(|v| v.as_bool()).unwrap_or(true);
    let deadline = Instant::now() + Duration::from_secs(timeout);
    loop {
        let ready = with_proc(&sid, |pr| {
            let size = fs::metadata(&pr.log_path).map(|m| m.len()).unwrap_or(0);
            let cur = *pr.cursor.lock().unwrap();
            let exited = pr.child.lock().unwrap().try_wait().map(|o| o.is_some()).unwrap_or(true);
            Ok(size > cur || exited)
        })?;
        if ready || Instant::now() >= deadline { break; }
        std::thread::sleep(Duration::from_millis(120));
    }
    let (text, running, code, cursor) = with_proc(&sid, |pr| {
        let cur = *pr.cursor.lock().unwrap();
        let mut f = File::open(&pr.log_path).map_err(|e| ApiError::new(500, e.to_string()))?;
        f.seek(SeekFrom::Start(cur)).map_err(|e| ApiError::new(500, e.to_string()))?;
        let mut buf = vec![0u8; 400000];
        let n = f.read(&mut buf).map_err(|e| ApiError::new(500, e.to_string()))?;
        buf.truncate(n);
        let new_cursor = if drain { cur + n as u64 } else { cur };
        if drain { *pr.cursor.lock().unwrap() = new_cursor; }
        let mut child = pr.child.lock().unwrap();
        let st = child.try_wait().ok().flatten();
        Ok((String::from_utf8_lossy(&buf).to_string(), st.is_none(),
            st.and_then(|s| s.code()), new_cursor))
    })?;
    let text = if tail_lines > 0 {
        let lines: Vec<&str> = text.lines().collect();
        let skip = lines.len().saturating_sub(tail_lines);
        lines[skip..].join("\n")
    } else { text };
    Ok(json!({"session_id": sid, "running": running, "exit_code": code,
              "stdout": text, "stderr": "", "cursor": cursor}))
}
fn t_write_process(args: &Value) -> TResult<Value> {
    let sid = arg_str(args, "session_id").unwrap_or("").to_string();
    let data = args.get("data").or_else(|| args.get("input")).or_else(|| args.get("text"))
        .and_then(|v| v.as_str()).unwrap_or("");
    with_proc(&sid, |pr| {
        if pr.child.lock().unwrap().try_wait().map(|o| o.is_some()).unwrap_or(true) {
            return err(400, "process already exited");
        }
        let mut guard = pr.stdin.lock().unwrap();
        if let Some(stdin) = guard.as_mut() {
            stdin.write_all(data.as_bytes()).map_err(|e| ApiError::new(500, e.to_string()))?;
            stdin.flush().map_err(|e| ApiError::new(500, e.to_string()))?;
        } else { return err(400, "process stdin unavailable"); }
        Ok(json!({"session_id": sid, "written": data.len()}))
    })
}
fn t_kill_process(args: &Value) -> TResult<Value> {
    let sid = arg_str(args, "session_id").unwrap_or("").to_string();
    with_proc(&sid, |pr| {
        let pid = pr.child.lock().unwrap().id() as i32;
        let already = pr.child.lock().unwrap().try_wait().map(|o| o.is_some()).unwrap_or(true);
        if !already {
            #[cfg(unix)] unsafe { kill(-pid, 15); }
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let done = pr.child.lock().unwrap().try_wait().map(|o| o.is_some()).unwrap_or(true);
                if done || Instant::now() >= deadline { break; }
                std::thread::sleep(Duration::from_millis(100));
            }
            let done = pr.child.lock().unwrap().try_wait().map(|o| o.is_some()).unwrap_or(true);
            if !done {
                #[cfg(unix)] unsafe { kill(-pid, 9); }
                let mut c = pr.child.lock().unwrap(); let _ = c.wait();
            }
        }
        let st = pr.child.lock().unwrap().try_wait().ok().flatten();
        Ok(json!({"session_id": sid, "running": st.is_none(), "exit_code": st.and_then(|s| s.code())}))
    })
}
fn t_list_processes(_args: &Value) -> TResult<Value> {
    let map = procs().lock().unwrap();
    let mut out = Vec::new();
    for (sid, pr) in map.iter() {
        let running = pr.child.lock().unwrap().try_wait().map(|o| o.is_none()).unwrap_or(false);
        out.push(json!({"session_id": sid, "running": running, "command": pr.command,
                        "uptime_sec": pr.started.elapsed().as_secs()}));
    }
    Ok(json!({"processes": out}))
}
fn t_audit_log(args: &Value) -> TResult<Value> {
    let logp = cfg_dir().join("audit-v2.jsonl");
    let limit = arg_u64(args, "limit", 50).min(500) as usize;
    let toolf = arg_str(args, "tool");
    let mut entries: Vec<Value> = Vec::new();
    if let Ok(text) = fs::read_to_string(&logp) {
        let lines: Vec<&str> = text.lines().collect();
        let take = if toolf.is_some() { (limit * 5).min(lines.len()) } else { limit.min(lines.len()) };
        for ln in &lines[lines.len().saturating_sub(take)..] {
            if let Ok(e) = serde_json::from_str::<Value>(ln) {
                if toolf.is_none() || e.get("tool").and_then(|v| v.as_str()) == toolf { entries.push(e); }
            }
        }
        if entries.len() > limit { entries = entries[entries.len() - limit..].to_vec(); }
    }
    Ok(json!({"entries": entries, "count": entries.len()}))
}
fn t_log_note(args: &Value) -> TResult<Value> {
    let msg = args.get("message").or_else(|| args.get("note")).or_else(|| args.get("text"))
        .and_then(|v| v.as_str()).unwrap_or("");
    audit("log_note", &json!({"message": msg}), true, 0.0, None);
    Ok(json!({"noted": true, "chars": msg.chars().count()}))
}
fn t_audit_artifact(args: &Value) -> TResult<Value> {
    let base = cfg_dir();
    let p = abspath_str(arg_str(args, "path").unwrap_or(""))?;
    if !(p == base || p.starts_with(&base)) { return err(403, "artifact must be under the bridge data dir"); }
    if !p.is_file() { return err(404, format!("not a file: {}", p.display())); }
    let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    if size > 25 * 1024 * 1024 { return err(413, "artifact too large"); }
    let bytes = fs::read(&p).map_err(|e| ApiError::new(500, e.to_string()))?;
    Ok(json!({"path": p.display().to_string(), "size": size, "content_base64": b64(&bytes)}))
}
fn t_notify_user(args: &Value) -> TResult<Value> {
    let msg = arg_str(args, "message").or_else(|| arg_str(args, "text")).unwrap_or("");
    if which("termux-notification").is_some() {
        let title = arg_str(args, "title").unwrap_or("Arena Bridge v3");
        let cap = run_argv(&["termux-notification", "-t", title, "-c", &msg.chars().take(500).collect::<String>(), "--id", "arena-v3"], 15);
        return Ok(json!({"ok": cap.code == Some(0), "via": "termux-notification"}));
    }
    Ok(json!({"ok": false, "configured": false,
              "detail": "no notification backend (install Termux:API for termux-notification)"}))
}
fn t_telegram(_args: &Value) -> TResult<Value> {
    Ok(json!({"configured": false, "detail": "Telegram not configured for this host"}))
}

// ---------------- plugins (manifest-based external tools) ----------------
// A plugin is a JSON manifest in plugins_dir (default: <config dir>/plugins):
//   {"name":"echo_test","description":"...","command":["python3","echo.py"],
//    "scope":"read","timeout_sec":10}
// The command receives the tool args as JSON on stdin (and in env
// ARENA_BRIDGE_PLUGIN_ARGS) and must print a JSON value to stdout.
// Only install plugins you trust: an "exec" plugin runs arbitrary code,
// exactly like the bash tool.
#[derive(Clone)]
struct Plugin {
    name: String,
    description: String,
    command: Vec<String>,
    scope: String,
    timeout_sec: u64,
    schema: Value,
    dir: PathBuf,
}
fn plugins() -> &'static Mutex<Vec<Plugin>> { PLUGINS.get_or_init(|| Mutex::new(Vec::new())) }
fn plugin_errors() -> &'static Mutex<Vec<String>> { PLUGIN_ERRORS.get_or_init(|| Mutex::new(Vec::new())) }
fn plugin_count() -> usize { plugins().lock().map(|v| v.len()).unwrap_or(0) }
fn plugin_by_name(name: &str) -> Option<Plugin> {
    plugins().lock().ok()?.iter().find(|p| p.name == name).cloned()
}
fn load_plugins() -> Value {
    let dir = cfg().plugins_dir.clone();
    let mut defs: Vec<Plugin> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    if cfg().plugins_enabled && dir.is_dir() {
        let mut files: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().map(|x| x == "json").unwrap_or(false) { files.push(p); }
            }
        }
        files.sort();
        for f in files {
            let fname = f.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            let parsed: Result<Value, _> = fs::read_to_string(&f).map_err(|e| e.to_string())
                .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()));
            let m = match parsed { Ok(v) => v, Err(e) => { errors.push(format!("{}: {}", fname, e)); continue; } };
            let name = m.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let valid_name = !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                && name.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false);
            if !valid_name { errors.push(format!("{}: invalid or missing name", fname)); continue; }
            if builtin_scope_of(&name).is_some() || defs.iter().any(|p| p.name == name) {
                errors.push(format!("{}: name '{}' collides with a built-in or earlier plugin", fname, name)); continue;
            }
            let cmdv: Vec<String> = m.get("command").and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default();
            if cmdv.is_empty() { errors.push(format!("{}: command must be a non-empty array of strings", fname)); continue; }
            let mut command = cmdv;
            if command[0].contains('/') {
                let p0 = PathBuf::from(&command[0]);
                if !p0.is_absolute() { command[0] = dir.join(p0).to_string_lossy().to_string(); }
            }
            let scope = m.get("scope").and_then(|v| v.as_str()).unwrap_or("exec").to_string();
            if !["read", "write", "exec"].contains(&scope.as_str()) {
                errors.push(format!("{}: scope must be read|write|exec", fname)); continue;
            }
            let timeout_sec = m.get("timeout_sec").and_then(|v| v.as_u64())
                .unwrap_or(cfg().plugin_timeout).clamp(1, 600);
            defs.push(Plugin {
                name, scope,
                description: m.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                command,
                timeout_sec,
                dir: dir.clone(),
                schema: m.get("input_schema").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}, "additionalProperties": true})),
            });
        }
    }
    let names: Vec<String> = defs.iter().map(|p| p.name.clone()).collect();
    if let Ok(mut g) = plugins().lock() { *g = defs; }
    if let Ok(mut g) = plugin_errors().lock() { *g = errors.clone(); }
    json!({"enabled": cfg().plugins_enabled, "dir": dir.display().to_string(),
           "loaded": names, "count": names.len(), "errors": errors})
}
fn plugin_catalog() -> Vec<Value> {
    match plugins().lock() {
        Ok(g) => g.iter().map(|p| json!({
            "name": p.name, "description": format!("{} [plugin]", p.description),
            "inputSchema": p.schema})).collect(),
        Err(_) => Vec::new(),
    }
}
fn run_capture_stdin(mut cmd: Command, input: &[u8], timeout_sec: u64) -> Capture {
    let t0 = Instant::now();
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| { setpgid(0, 0); Ok(()) });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Capture { code: None, stdout: String::new(), stderr: e.to_string(), timed_out: false, ms: t0.elapsed().as_millis() as u64 },
    };
    if let Some(mut si) = child.stdin.take() {
        let data = input.to_vec();
        std::thread::spawn(move || { let _ = si.write_all(&data); });
    }
    let mut o_rx = None; let mut e_rx = None;
    if let Some(mut so) = child.stdout.take() {
        let (tx, rx) = mpsc::channel(); o_rx = Some(rx);
        std::thread::spawn(move || { let mut b = Vec::new(); let _ = so.read_to_end(&mut b); let _ = tx.send(b); });
    }
    if let Some(mut se) = child.stderr.take() {
        let (tx, rx) = mpsc::channel(); e_rx = Some(rx);
        std::thread::spawn(move || { let mut b = Vec::new(); let _ = se.read_to_end(&mut b); let _ = tx.send(b); });
    }
    let pid = child.id() as i32;
    let deadline = Instant::now() + Duration::from_secs(timeout_sec.max(1));
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    #[cfg(unix)] unsafe { kill(-pid, 9); }
                    let _ = child.kill(); let _ = child.wait(); break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(_) => break,
        }
    }
    let code = child.try_wait().ok().flatten().and_then(|s| s.code());
    let collect = |rx: &Option<mpsc::Receiver<Vec<u8>>>| -> String {
        if let Some(r) = rx {
            match r.recv_timeout(Duration::from_secs(2)) {
                Ok(b) => String::from_utf8_lossy(&b).to_string(),
                Err(_) => String::new(),
            }
        } else { String::new() }
    };
    Capture { code, stdout: collect(&o_rx), stderr: collect(&e_rx), timed_out, ms: t0.elapsed().as_millis() as u64 }
}
fn run_plugin(p: &Plugin, args: &Value) -> TResult<Value> {
    let mut cmd = Command::new(&p.command[0]);
    if p.command.len() > 1 { cmd.args(&p.command[1..]); }
    let arg_json = serde_json::to_string(args).unwrap_or_else(|_| "{}".into());
    cmd.env("ARENA_BRIDGE_PLUGIN_ARGS", &arg_json);
    cmd.current_dir(&p.dir);
    let cap = run_capture_stdin(cmd, arg_json.as_bytes(), p.timeout_sec);
    if cap.timed_out { return err(504, format!("plugin {} timed out after {}s", p.name, p.timeout_sec)); }
    if cap.code != Some(0) {
        let detail = cap_text(&format!("{} {}", cap.stderr.trim(), cap.stdout.trim()), 2000).0;
        return err(502, format!("plugin {} failed (exit {:?}): {}", p.name, cap.code, detail));
    }
    let out = cap.stdout.trim();
    if out.is_empty() { return Ok(json!({"ok": true, "plugin": p.name, "exit_code": 0})); }
    match serde_json::from_str::<Value>(out) {
        Ok(Value::Object(_)) => Ok(serde_json::from_str(out).unwrap()),
        Ok(v) => Ok(json!({"ok": true, "plugin": p.name, "result": v})),
        Err(_) => Ok(json!({"ok": true, "plugin": p.name, "stdout": cap_text(out, 200000).0})),
    }
}
fn t_plugins_list(_args: &Value) -> TResult<Value> {
    let list: Vec<Value> = match plugins().lock() {
        Ok(g) => g.iter().map(|p| json!({"name": p.name, "description": p.description,
            "command": p.command, "scope": p.scope, "timeout_sec": p.timeout_sec})).collect(),
        Err(_) => Vec::new(),
    };
    let errs = plugin_errors().lock().map(|g| g.clone()).unwrap_or_default();
    Ok(json!({"enabled": cfg().plugins_enabled, "dir": cfg().plugins_dir.display().to_string(),
              "plugins": list, "count": list.len(), "errors": errs}))
}
fn t_plugin_reload(_args: &Value) -> TResult<Value> { let r = load_plugins(); CATALOG_EPOCH.fetch_add(1, std::sync::atomic::Ordering::SeqCst); Ok(r) }

// ---------------- settings (config_get / config_set / doctor) ----------------
const CONFIG_MUTABLE_KEYS: &[&str] = &[
    "disabled_tools", "bash_env", "plugins_dir", "cors_allow_origin",
    "rate_limit_per_min", "bash_default_timeout_sec", "bash_max_timeout_sec",
    "max_upload_mb", "max_call_mb", "audit_max_mb", "tool_output_cap_chars",
    "plugin_timeout_sec", "plugins_enabled", "max_sessions", "audit_enabled",
    "file_read_max_mb", "skills_enabled", "skills_dir", "agent_commands",
    "telegram_bot_token", "telegram_chat_id", "mastodon_instance", "mastodon_access_token",
];
fn t_config_get(_args: &Value) -> TResult<Value> {
    let c = cfg();
    let roots: Vec<String> = c.write_roots.as_ref().map(|r| r.iter().map(|p| p.display().to_string()).collect()).unwrap_or_default();
    Ok(json!({
        "config_file": cfg_path().display().to_string(),
        "effective": {
            "host": c.host, "port": c.port,
            "write_roots": roots, "write_roots_restricted": c.write_roots.is_some(),
            "disabled_tools": c.disabled.iter().collect::<Vec<_>>(),
            "rate_limit_per_min": c.rate_per_min,
            "bash_default_timeout_sec": c.bash_default_timeout,
            "bash_max_timeout_sec": c.bash_max_timeout,
            "max_upload_mb": c.max_upload_mb, "max_call_mb": c.max_call_mb,
            "audit_max_mb": c.audit_max_mb,
            "tool_output_cap_chars": c.tool_output_cap,
            "file_read_max_mb": c.file_read_max_mb,
            "max_sessions": c.max_sessions,
            "audit_enabled": c.audit_enabled,
            "cors_allow_origin": c.cors_origin,
            "bash_env_keys": c.bash_env.keys().collect::<Vec<_>>(),
            "plugins_enabled": c.plugins_enabled,
            "plugins_dir": c.plugins_dir.display().to_string(),
            "plugin_timeout_sec": c.plugin_timeout,
            "plugins_loaded": plugin_count(),
            "skills_enabled": c.skills_enabled,
            "skills_dir": c.skills_dir.display().to_string(),
            "agent_commands": c.agent_commands,
            "telegram_configured": !c.telegram_bot_token.is_empty() && !c.telegram_chat_id.is_empty(),
            "mastodon_configured": !c.mastodon_instance.is_empty() && !c.mastodon_access_token.is_empty(),
            "admin_token_configured": !c.admin_hashes.is_empty(),
            "readonly_token_configured": c.readonly_hash.is_some(),
            "tools_count": catalog_snapshot().len(),
        },
        "file_redacted": redact(&c.raw, ""),
        "note": "Token hashes are redacted and never returned. Changes via config_set are written to the config file and apply on restart (plugins reload live via plugin_reload).",
    }))
}
fn t_config_set(args: &Value) -> TResult<Value> {
    let settings = args.get("settings").unwrap_or(args);
    let obj = settings.as_object().ok_or_else(|| ApiError::new(400, "settings must be an object"))?;
    let mut raw = load_raw(cfg_path());
    let mut updated: Vec<String> = Vec::new();
    let mut ignored: Vec<String> = Vec::new();
    for (k, v) in obj {
        if !CONFIG_MUTABLE_KEYS.contains(&k.as_str()) { ignored.push(k.clone()); continue; }
        match k.as_str() {
            "disabled_tools" => {
                if !v.as_array().map(|a| a.iter().all(|x| x.as_str().is_some())).unwrap_or(false) {
                    return err(400, "disabled_tools must be an array of strings");
                }
            }
            "bash_env" => { if !v.is_object() { return err(400, "bash_env must be an object"); } }
            "agent_commands" => {
                if !v.as_array().map(|a| a.iter().all(|x| x.as_str().is_some())).unwrap_or(false) {
                    return err(400, "agent_commands must be an array of strings");
                }
            }
            "plugins_enabled" | "audit_enabled" | "skills_enabled" => {
                if v.as_bool().is_none() { return err(400, "must be a boolean"); }
            }
            "rate_limit_per_min" | "bash_default_timeout_sec" | "bash_max_timeout_sec" | "max_upload_mb"
            | "max_call_mb" | "audit_max_mb" | "tool_output_cap_chars" | "plugin_timeout_sec"
            | "max_sessions" | "file_read_max_mb" => {
                if !v.as_u64().is_some() { return err(400, "must be a non-negative integer"); }
            }
            _ => {}
        }
        if let Some(m) = raw.as_object_mut() { m.insert(k.clone(), v.clone()); }
        updated.push(k.clone());
    }
    save_raw(cfg_path(), &raw)?;
    Ok(json!({"ok": true, "updated": updated, "ignored": ignored, "restart_required": true,
              "note": "Settings saved to the config file. Restart the bridge to apply (plugins can reload live with plugin_reload)."}))
}
fn t_doctor(args: &Value) -> TResult<Value> {
    let mut checks: Vec<Value> = Vec::new();
    let push = |name: &str, ok: bool, detail: String, checks: &mut Vec<Value>| {
        checks.push(json!({"name": name, "ok": ok, "detail": detail}));
    };
    let exe = std::env::current_exe().ok();
    push("binary", exe.as_ref().map(|p| p.exists()).unwrap_or(false),
         exe.map(|p| p.display().to_string()).unwrap_or_else(|| "unknown".into()), &mut checks);
    let cp = cfg_path();
    push("config_file", cp.exists(), cp.display().to_string(), &mut checks);
    push("admin_token", !cfg().admin_hashes.is_empty(), "a token is configured (hash only stored)".into(), &mut checks);
    push("readonly_token", cfg().readonly_hash.is_some(), "read-only token configured".into(), &mut checks);
    if let Some(roots) = &cfg().write_roots {
        for r in roots {
            push("write_root", r.exists(), r.display().to_string(), &mut checks);
        }
    }
    let perrs = plugin_errors().lock().map(|g| g.len()).unwrap_or(0);
    push("plugins", perrs == 0,
         format!("enabled={} loaded={} errors={} dir={}", cfg().plugins_enabled, plugin_count(), perrs, cfg().plugins_dir.display()), &mut checks);
    push("skills", true, format!("enabled={} dir={}", cfg().skills_enabled, cfg().skills_dir.display()), &mut checks);
    push("telegram_connector", true, if !cfg().telegram_bot_token.is_empty() && !cfg().telegram_chat_id.is_empty() {
        "configured (values hidden)".into() } else { "not configured (optional)".into() }, &mut checks);
    push("mastodon_connector", true, if !cfg().mastodon_instance.is_empty() && !cfg().mastodon_access_token.is_empty() {
        "configured (values hidden)".into() } else { "not configured (optional)".into() }, &mut checks);
    push("agent_commands", true, format!("{} program(s) allowlisted for agent_run", cfg().agent_commands.len()), &mut checks);
    push("bridge_pidfile", pidfile_info("bridge.pid") != Value::Null, "bridge.pid present".into(), &mut checks);
    push("tunnel_pidfile", pidfile_info("tunnel.pid") != Value::Null, "tunnel.pid present".into(), &mut checks);
    let progs: Vec<String> = args.get("programs").and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).take(50).collect())
        .unwrap_or_else(|| ["sh", "bash", "adb", "cloudflared", "git", "rg", "curl", "python3"].iter().map(|s| s.to_string()).collect());
    for p in &progs {
        match which(p) {
            Some(path) => push("program", true, format!("{} -> {}", p, path), &mut checks),
            None => push("program", false, format!("{} not found", p), &mut checks),
        }
    }
    let ok = checks.iter().filter(|c| c.get("name").and_then(|v| v.as_str()) != Some("program"))
        .all(|c| c.get("ok").and_then(|v| v.as_bool()).unwrap_or(false));
    Ok(json!({"ok": ok, "version": VERSION, "checks": checks}))
}
fn t_tool_which(args: &Value) -> TResult<Value> {
    let mut names: Vec<String> = Vec::new();
    if let Some(a) = args.get("programs").and_then(|v| v.as_array()) {
        names = a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect();
    } else if let Some(a) = args.get("names").and_then(|v| v.as_array()) {
        names = a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect();
    } else if let Some(s) = arg_str(args, "program").or_else(|| arg_str(args, "name")).or_else(|| arg_str(args, "command")) {
        names = vec![s.to_string()];
    }
    if names.is_empty() { return err(400, "program or programs[] required"); }
    let out: Vec<Value> = names.iter().take(100).map(|n| match which(n) {
        Some(p) => json!({"name": n, "found": true, "path": p}),
        None => json!({"name": n, "found": false, "path": Value::Null}),
    }).collect();
    Ok(json!({"tools": out}))
}

// ---------------- file diagnostics ----------------
fn t_file_stat(args: &Value) -> TResult<Value> {
    let p = check_read_path(arg_str(args, "path").unwrap_or(""))?;
    let md = fs::symlink_metadata(&p).map_err(|e| ApiError::new(404, format!("not found: {} ({})", p.display(), e)))?;
    let ft = md.file_type();
    let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    #[cfg(unix)]
    let mode = { use std::os::unix::fs::PermissionsExt; Some(md.permissions().mode()) };
    #[cfg(not(unix))]
    let mode: Option<u32> = None;
    Ok(json!({"path": p.display().to_string(), "exists": true, "size": md.len(),
              "is_file": ft.is_file(), "is_dir": ft.is_dir(), "is_symlink": ft.is_symlink(),
              "modified_epoch": mtime, "mode_octal": mode.map(|m| format!("{:o}", m & 0o7777))}))
}
fn t_disk_usage(args: &Value) -> TResult<Value> {
    let root = check_read_path(arg_str(args, "path").unwrap_or(""))?;
    let root_md = fs::symlink_metadata(&root).map_err(|_| ApiError::new(404, format!("not found: {}", root.display())))?;
    let limit = arg_u64(args, "max_entries", 100000).clamp(1, 1_000_000) as usize;
    let mut total: u64 = 0; let mut entries: usize = 0; let mut truncated = false;
    let mut stack: Vec<PathBuf> = vec![root.clone()];
    while let Some(cur) = stack.pop() {
        let md = match fs::symlink_metadata(&cur) { Ok(m) => m, Err(_) => continue };
        entries += 1;
        if entries >= limit { truncated = true; break; }
        let ft = md.file_type();
        if ft.is_dir() {
            if let Ok(rd) = fs::read_dir(&cur) {
                for e in rd.flatten() { stack.push(e.path()); }
            }
        } else {
            total += md.len();
        }
    }
    Ok(json!({"path": root.display().to_string(), "is_dir": root_md.file_type().is_dir(),
              "bytes": total, "entries": entries, "truncated": truncated, "max_entries": limit}))
}
fn t_file_tail(args: &Value) -> TResult<Value> {
    let p = check_read_path(arg_str(args, "path").unwrap_or(""))?;
    if !p.is_file() { return err(404, format!("not a file: {}", p.display())); }
    let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    if size > 32 * 1024 * 1024 { return err(413, "file too large for file_tail (use read_file with offset)"); }
    let text = fs::read(&p).map(|b| String::from_utf8_lossy(&b).to_string()).map_err(|e| ApiError::new(500, e.to_string()))?;
    let lines: Vec<&str> = text.lines().collect();
    let n = arg_u64(args, "lines", 50).clamp(1, 1000) as usize;
    let start = lines.len().saturating_sub(n);
    Ok(json!({"path": p.display().to_string(), "size": size, "total_lines": lines.len(),
              "returned_lines": lines.len() - start, "content": lines[start..].join("\n")}))
}
fn t_hash_file(args: &Value) -> TResult<Value> {
    let p = check_read_path(arg_str(args, "path").unwrap_or(""))?;
    if !p.is_file() { return err(404, format!("not a file: {}", p.display())); }
    let algo = arg_str(args, "algorithm").unwrap_or("sha256").to_lowercase();
    if algo != "sha256" { return err(400, "only sha256 is supported"); }
    let mut f = File::open(&p).map_err(|e| ApiError::new(500, e.to_string()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 65536];
    let mut size: u64 = 0;
    loop {
        let n = f.read(&mut buf).map_err(|e| ApiError::new(500, e.to_string()))?;
        if n == 0 { break; }
        h.update(&buf[..n]); size += n as u64;
    }
    let hex: String = h.finalize().iter().map(|b| format!("{:02x}", b)).collect();
    Ok(json!({"path": p.display().to_string(), "algorithm": "sha256", "sha256": hex, "size": size}))
}

// ---------------- host process / port diagnostics ----------------
fn t_process_list(args: &Value) -> TResult<Value> {
    let limit = arg_u64(args, "limit", 200).clamp(1, 1000) as usize;
    let needle = arg_str(args, "filter").unwrap_or("").to_lowercase();
    let mut out: Vec<Value> = Vec::new();
    let rd = match fs::read_dir("/proc") {
        Ok(r) => r,
        Err(_) => return Ok(json!({"processes": [], "note": "/proc not available on this host"})),
    };
    let mut pids: Vec<i64> = rd.flatten().filter_map(|e| e.file_name().to_string_lossy().parse::<i64>().ok()).collect();
    pids.sort();
    for pid in pids {
        if out.len() >= limit { break; }
        let comm = read_trim(&format!("/proc/{}/comm", pid)).unwrap_or_default();
        let cmdline_raw = fs::read(format!("/proc/{}/cmdline", pid)).unwrap_or_default();
        let cmdline = String::from_utf8_lossy(&cmdline_raw).replace('\0', " ");
        let cmdline = cmdline.trim().to_string();
        if !needle.is_empty() && !comm.to_lowercase().contains(&needle) && !cmdline.to_lowercase().contains(&needle) { continue; }
        let mut state = String::new(); let mut ppid: i64 = 0;
        if let Ok(stat) = fs::read_to_string(format!("/proc/{}/stat", pid)) {
            if let Some(idx) = stat.rfind(')') {
                let rest: Vec<&str> = stat[idx + 1..].split_whitespace().collect();
                if rest.len() >= 2 { state = rest[0].to_string(); ppid = rest[1].parse().unwrap_or(0); }
            }
        }
        out.push(json!({"pid": pid, "ppid": ppid, "comm": comm, "state": state,
                        "cmdline": cmdline.chars().take(300).collect::<String>()}));
    }
    Ok(json!({"processes": out, "count": out.len()}))
}
fn decode_ip_hex(hex: &str, v6: bool) -> String {
    let bytes: Vec<u8> = (0..hex.len()).step_by(2)
        .filter_map(|i| u8::from_str_radix(hex.get(i..i + 2).unwrap_or(""), 16).ok()).collect();
    if !v6 {
        if bytes.len() == 4 {
            return format!("{}.{}.{}.{}", bytes[3], bytes[2], bytes[1], bytes[0]);
        }
        return "?".into();
    }
    let mut b = [0u8; 16];
    if bytes.len() == 16 {
        for chunk in 0..4 {
            for i in 0..4 { b[chunk * 4 + i] = bytes[chunk * 4 + (3 - i)]; }
        }
        return std::net::Ipv6Addr::from(b).to_string();
    }
    "?".into()
}
fn t_port_list(args: &Value) -> TResult<Value> {
    let only_listening = args.get("listening_only").and_then(|v| v.as_bool()).unwrap_or(true);
    let limit = arg_u64(args, "limit", 500).clamp(1, 5000) as usize;
    // inode -> (pid, comm)
    let mut owners: HashMap<String, (i64, String)> = HashMap::new();
    if let Ok(rd) = fs::read_dir("/proc") {
        for e in rd.flatten() {
            let pid: i64 = match e.file_name().to_string_lossy().parse() { Ok(p) => p, Err(_) => continue };
            let fd_dir = format!("/proc/{}/fd", pid);
            if let Ok(fds) = fs::read_dir(&fd_dir) {
                for fd in fds.flatten() {
                    if let Ok(link) = fs::read_link(fd.path()) {
                        let s = link.to_string_lossy().to_string();
                        if let Some(inode) = s.strip_prefix("socket:[").and_then(|x| x.strip_suffix(']')) {
                            owners.entry(inode.to_string()).or_insert_with(|| {
                                (pid, read_trim(&format!("/proc/{}/comm", pid)).unwrap_or_default())
                            });
                        }
                    }
                }
            }
        }
    }
    let mut out: Vec<Value> = Vec::new();
    for (fname, v6) in [("tcp", false), ("tcp6", true), ("udp", false), ("udp6", true)] {
        let content = match fs::read_to_string(format!("/proc/net/{}", fname)) { Ok(c) => c, Err(_) => continue };
        for line in content.lines().skip(1) {
            if out.len() >= limit { break; }
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 10 { continue; }
            let state = f[3];
            if only_listening && !v6 && fname.starts_with("tcp") && state != "0A" { continue; }
            let (addr_hex, port_hex) = match f[1].split_once(':') { Some(x) => x, None => continue };
            let port = u32::from_str_radix(port_hex, 16).unwrap_or(0);
            let (pid, comm) = owners.get(f[9]).cloned().unwrap_or((0, String::new()));
            out.push(json!({"protocol": fname, "local_ip": decode_ip_hex(addr_hex, v6),
                            "local_port": port, "state": state, "inode": f[9],
                            "pid": pid, "comm": comm}));
        }
    }
    Ok(json!({"ports": out, "count": out.len(),
              "note": "pid/comm are best-effort via /proc/*/fd; empty on hosts without /proc"}))
}

// ---------------- agent-native coding tools ----------------
// Glob / git / patch / todo: the everyday capabilities a coding agent
// expects from its harness, implemented natively in the bridge.
fn path_glob_match(pattern: &str, rel: &str) -> bool {
    fn segs_match(p: &[&str], s: &[&str]) -> bool {
        if p.is_empty() { return s.is_empty(); }
        if p[0] == "**" {
            for i in 0..=s.len() { if segs_match(&p[1..], &s[i..]) { return true; } }
            return false;
        }
        if s.is_empty() { return false; }
        glob_match(p[0], s[0]) && segs_match(&p[1..], &s[1..])
    }
    let ps: Vec<&str> = pattern.split('/').filter(|x| !x.is_empty()).collect();
    let ss: Vec<&str> = rel.split('/').filter(|x| !x.is_empty()).collect();
    segs_match(&ps, &ss)
}
fn t_glob_files(args: &Value) -> TResult<Value> {
    let base = check_read_path(arg_str(args, "path").unwrap_or("."))?;
    if !base.is_dir() { return err(400, format!("path not a directory: {}", base.display())); }
    let pattern = arg_str(args, "pattern").or_else(|| arg_str(args, "glob"))
        .ok_or_else(|| ApiError::new(400, "pattern required"))?;
    let maxr = arg_u64(args, "max_results", 200).clamp(1, 1000) as usize;
    let mut out: Vec<Value> = Vec::new();
    let mut truncated = false;
    let mut stack: Vec<PathBuf> = vec![base.clone()];
    let mut visited: usize = 0;
    while let Some(dir) = stack.pop() {
        let mut names: Vec<PathBuf> = match fs::read_dir(&dir) {
            Ok(rd) => rd.flatten().map(|e| e.path()).collect(),
            Err(_) => continue,
        };
        names.sort();
        for full in names.into_iter().rev() {
            visited += 1;
            if visited > 200_000 { truncated = true; break; }
            if is_denied(&full) { continue; }
            let ft = match fs::symlink_metadata(&full) { Ok(m) => m.file_type(), Err(_) => continue };
            if ft.is_dir() {
                let name = full.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                if ["target", ".git", "node_modules"].contains(&name.as_str()) { continue; }
                stack.push(full.clone());
            }
            let rel = full.strip_prefix(&base).map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| full.display().to_string());
            let matched = if !pattern.contains('/') {
                let fname = full.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                glob_match(pattern, &fname)
            } else {
                path_glob_match(pattern, &rel)
            };
            if matched {
                out.push(json!({"path": full.display().to_string(), "relative": rel,
                                "type": if ft.is_dir() { "dir" } else { "file" },
                                "size": fs::symlink_metadata(&full).map(|m| m.len()).unwrap_or(0)}));
                if out.len() >= maxr { truncated = true; break; }
            }
        }
        if truncated { break; }
    }
    Ok(json!({"base": base.display().to_string(), "pattern": pattern,
              "matches": out, "count": out.len(), "truncated": truncated}))
}
fn git_dir_arg(args: &Value) -> TResult<PathBuf> {
    let raw = arg_str(args, "path").or_else(|| arg_str(args, "cwd")).unwrap_or(".");
    let p = abspath_str(raw)?;
    if !p.is_dir() { return err(400, format!("not a directory: {}", p.display())); }
    Ok(p)
}
fn run_git(cwd: &Path, argv: &[&str], timeout: u64) -> Capture {
    let mut c = Command::new("git");
    c.arg("-C").arg(cwd).args(argv);
    run_capture(c, timeout)
}
fn t_git_status(args: &Value) -> TResult<Value> {
    if which("git").is_none() { return err(501, "git not found on this host"); }
    let cwd = git_dir_arg(args)?;
    let cap = run_git(&cwd, &["status", "--porcelain=v1", "-b"], 30);
    let mut branch = String::new();
    let mut entries: Vec<Value> = Vec::new();
    for line in cap.stdout.lines() {
        if let Some(b) = line.strip_prefix("## ") {
            branch = b.trim().to_string();
        } else if line.len() >= 3 {
            entries.push(json!({"status": line[..2].trim(), "path": line[3..].trim(),
                                "raw": line}));
        }
    }
    Ok(json!({"ok": cap.code == Some(0), "exit_code": cap.code, "cwd": cwd.display().to_string(),
              "branch": branch, "dirty": !entries.is_empty(), "entries": entries,
              "detail": cap_text(cap.stderr.trim(), 2000).0}))
}
fn t_git_diff(args: &Value) -> TResult<Value> {
    if which("git").is_none() { return err(501, "git not found on this host"); }
    let cwd = git_dir_arg(args)?;
    let mut argv: Vec<String> = vec!["diff".into()];
    if args.get("staged").and_then(|v| v.as_bool()).unwrap_or(false) { argv.push("--cached".into()); }
    if args.get("stat").and_then(|v| v.as_bool()).unwrap_or(false) { argv.push("--stat".into()); }
    let refs: Vec<&str> = argv.iter().map(|x| x.as_str()).collect();
    let cap = run_git(&cwd, &refs, 60);
    let (text, trunc) = cap_text(&cap.stdout, cfg().tool_output_cap);
    Ok(json!({"ok": cap.code == Some(0), "exit_code": cap.code, "cwd": cwd.display().to_string(),
              "staged": args.get("staged").and_then(|v| v.as_bool()).unwrap_or(false),
              "diff": text, "truncated": trunc,
              "detail": cap_text(cap.stderr.trim(), 2000).0}))
}
fn t_git_log(args: &Value) -> TResult<Value> {
    if which("git").is_none() { return err(501, "git not found on this host"); }
    let cwd = git_dir_arg(args)?;
    let limit = arg_u64(args, "limit", 20).clamp(1, 200);
    let nflag = format!("-{}", limit);
    let cap = run_git(&cwd, &["log", "--oneline", "--decorate", &nflag], 30);
    let lines: Vec<String> = cap.stdout.lines().map(|l| l.to_string()).collect();
    Ok(json!({"ok": cap.code == Some(0), "exit_code": cap.code, "cwd": cwd.display().to_string(),
              "log": lines, "detail": cap_text(cap.stderr.trim(), 2000).0}))
}
fn t_apply_patch(args: &Value) -> TResult<Value> {
    let patch = arg_str(args, "patch").ok_or_else(|| ApiError::new(400, "patch required (unified diff text)"))?;
    let cwd = { let p = check_write_path(arg_str(args, "path").or_else(|| arg_str(args, "cwd")).unwrap_or("."))?;
                if !p.is_dir() { return err(400, format!("not a directory: {}", p.display())); } p };
    for line in patch.lines() {
        if line.starts_with("+++ ") || line.starts_with("--- ") {
            let target = line[4..].trim().split_whitespace().next().unwrap_or("");
            if target != "/dev/null" && (target.starts_with('/') || target.split('/').any(|c| c == "..")) {
                return err(403, format!("patch path escapes the target dir: {}", target));
            }
        }
    }
    let timeout = arg_u64(args, "timeout_sec", 60).clamp(1, cfg().bash_max_timeout);
    if which("git").is_some() {
        let cwd_s = cwd.to_string_lossy().to_string();
        let mut check = Command::new("git");
        check.arg("-C").arg(&cwd_s).args(["apply", "--check", "-"]);
        let chk = run_capture_stdin(check, patch.as_bytes(), timeout);
        if chk.timed_out { return err(504, "git apply --check timed out"); }
        if chk.code != Some(0) {
            return err(400, format!("patch does not apply cleanly: {}", cap_text(chk.stderr.trim(), 2000).0));
        }
        let mut apply = Command::new("git");
        apply.arg("-C").arg(&cwd_s).args(["apply", "-"]);
        let done = run_capture_stdin(apply, patch.as_bytes(), timeout);
        if done.code == Some(0) {
            return Ok(json!({"ok": true, "via": "git apply", "cwd": cwd.display().to_string(),
                             "checked": true}));
        }
        return err(502, format!("git apply failed: {}", cap_text(done.stderr.trim(), 2000).0));
    }
    if let Some(patchbin) = which("patch") {
        let strip = arg_u64(args, "strip", 1).clamp(0, 5);
        let mut cmd = Command::new(&patchbin);
        cmd.current_dir(&cwd).arg(format!("-p{}", strip)).arg("--forward");
        let done = run_capture_stdin(cmd, patch.as_bytes(), timeout);
        if done.code == Some(0) {
            return Ok(json!({"ok": true, "via": "patch", "cwd": cwd.display().to_string()}));
        }
        return err(502, format!("patch failed: {}", cap_text(done.stderr.trim(), 2000).0));
    }
    err(501, "neither git nor patch found on this host")
}
fn todo_path() -> PathBuf { cfg_dir().join("todos.json") }
fn load_todos() -> Vec<Value> {
    let raw: Value = fs::read_to_string(todo_path()).ok()
        .and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!([]));
    match raw { Value::Array(a) => a, _ => Vec::new() }
}
fn t_todo_write(args: &Value) -> TResult<Value> {
    let arr = args.get("todos").and_then(|v| v.as_array())
        .ok_or_else(|| ApiError::new(400, "todos must be an array"))?;
    if arr.len() > 100 { return err(400, "at most 100 todos"); }
    let mut clean: Vec<Value> = Vec::new();
    for item in arr {
        let content = item.get("content").and_then(|v| v.as_str()).unwrap_or("").trim();
        if content.is_empty() { return err(400, "each todo needs non-empty content"); }
        let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("pending");
        if !["pending", "in_progress", "completed"].contains(&status) {
            return err(400, format!("invalid todo status: {}", status));
        }
        clean.push(json!({"content": content, "status": status}));
    }
    let p = todo_path();
    if let Some(parent) = p.parent() { let _ = fs::create_dir_all(parent); }
    fs::write(&p, serde_json::to_string_pretty(&json!(clean)).unwrap())
        .map_err(|e| ApiError::new(500, e.to_string()))?;
    Ok(json!({"ok": true, "todos": clean, "count": clean.len()}))
}
fn t_todo_read(_args: &Value) -> TResult<Value> {
    let todos = load_todos();
    Ok(json!({"todos": todos, "count": todos.len()}))
}

// ---------------- catalog profiles / search ----------------
const CORE_TOOL_NAMES: &[&str] = &[
    "bash", "read_file", "write_file", "edit_file", "list_dir", "search_files",
    "glob_files", "delete_path", "file_get", "file_put",
    "start_process", "read_process_output", "write_process", "kill_process", "list_processes",
    "sysinfo", "doctor", "tool_which", "process_list", "port_list", "disk_usage",
    "file_stat", "hash_file",
    "git_status", "git_diff", "git_log", "apply_patch",
    "todo_read", "todo_write", "skills_list", "skill_read",
    "web_fetch", "dns_lookup", "video_probe", "media_convert",
    "config_get", "plugins_list", "catalog_search",
];
fn tool_name_of(t: &Value) -> String {
    t.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string()
}
fn tool_group(name: &str) -> &'static str {
    if name.starts_with("git_") || name == "apply_patch" || name == "glob_files" || name == "diff_files" { return "code"; }
    if ["bash", "start_process", "read_process_output", "write_process", "kill_process",
        "list_processes", "exec"].contains(&name) { return "exec"; }
    if ["telegram_send", "mastodon_post", "web_fetch", "open_url", "dns_lookup",
        "whois_lookup", "ssl_cert_info", "video_probe", "video_thumbnail",
        "media_convert", "agent_run", "device_screenshot"].contains(&name) { return "connectors"; }
    if ["config_get", "config_set", "plugins_list", "plugin_reload", "skills_list",
        "skill_read", "todo_read", "todo_write", "catalog_search", "json_query"].contains(&name) { return "agent"; }
    if name.starts_with("chrome_") || name.starts_with("mac_") { return "desktop-stubs"; }
    "files-diagnostics"
}
fn catalog_filtered(profile: &str, groups: &[String]) -> Vec<Value> {
    let all = catalog_snapshot();
    if profile == "core" {
        return all.iter().filter(|t| CORE_TOOL_NAMES.contains(&tool_name_of(t).as_str())).cloned().collect();
    }
    if !groups.is_empty() {
        return all.iter().filter(|t| groups.iter().any(|g| g == tool_group(&tool_name_of(t)))).cloned().collect();
    }
    all.as_ref().clone()
}
fn catalog_snapshot() -> std::sync::Arc<Vec<Value>> {
    let cache = CATALOG_CACHE.get_or_init(|| Mutex::new((u64::MAX, std::sync::Arc::new(Vec::new()))));
    let epoch = CATALOG_EPOCH.load(std::sync::atomic::Ordering::SeqCst);
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if guard.0 != epoch {
        let built = build_catalog();
        *guard = (epoch, std::sync::Arc::new(built));
    }
    guard.1.clone()
}
fn catalog() -> Vec<Value> { catalog_snapshot().as_ref().clone() }
fn t_catalog_search(args: &Value) -> TResult<Value> {
    let q = arg_str(args, "query").unwrap_or("").to_lowercase();
    let group = arg_str(args, "group").unwrap_or("").to_lowercase();
    let limit = arg_u64(args, "limit", 20).clamp(1, 100) as usize;
    let mut out: Vec<Value> = Vec::new();
    let mut total = 0usize;
    for t in catalog() {
        let name = tool_name_of(&t);
        let desc = t.get("description").and_then(|v| v.as_str()).unwrap_or("");
        let g = tool_group(&name);
        if !group.is_empty() && g != group { continue; }
        if !q.is_empty() && !name.to_lowercase().contains(&q) && !desc.to_lowercase().contains(&q) { continue; }
        total += 1;
        if out.len() < limit {
            out.push(json!({"name": name, "description": desc, "group": g}));
        }
    }
    Ok(json!({"query": q, "group": group, "total": total, "tools": out,
              "note": "Full catalog search — use this to discover tools outside a reduced MCP profile (profile=core)."}))
}

// ---------------- skills (agent-readable instruction packs) ----------------
fn skill_dirs() -> Vec<PathBuf> {
    let root = cfg().skills_dir.clone();
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = fs::read_dir(&root) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && p.join("SKILL.md").is_file() { dirs.push(p); }
        }
    }
    dirs.sort();
    dirs
}
fn skill_meta(dir: &Path) -> (String, String, PathBuf) {
    let path = dir.join("SKILL.md");
    let content = fs::read_to_string(&path).unwrap_or_default();
    let mut name = dir.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    let mut desc = String::new();
    for line in content.lines().take(40) {
        let l = line.trim();
        if let Some(v) = l.strip_prefix("name:") {
            let v = v.trim().trim_matches('"').trim_matches('\'');
            if !v.is_empty() { name = v.to_string(); }
        } else if let Some(v) = l.strip_prefix("description:") {
            desc = v.trim().trim_matches('"').trim_matches('\'').to_string();
        } else if desc.is_empty() && l.starts_with("# ") {
            desc = l[2..].trim().to_string();
        }
    }
    (name, desc, path)
}
fn t_skills_list(_args: &Value) -> TResult<Value> {
    let mut out: Vec<Value> = Vec::new();
    if cfg().skills_enabled {
        for d in skill_dirs() {
            let (name, desc, path) = skill_meta(&d);
            out.push(json!({"name": name, "description": desc, "path": path.display().to_string()}));
        }
    }
    Ok(json!({"enabled": cfg().skills_enabled, "dir": cfg().skills_dir.display().to_string(),
              "skills": out, "count": out.len(),
              "note": "Skills are instruction packs (SKILL.md). Read one with skill_read, then follow it with the normal tools."}))
}
fn t_skill_read(args: &Value) -> TResult<Value> {
    if !cfg().skills_enabled { return err(403, "skills are disabled by config (skills_enabled=false)"); }
    let want = arg_str(args, "name").or_else(|| arg_str(args, "skill")).unwrap_or("");
    if want.is_empty() || want.contains('/') || want.contains('\\') || want == ".." {
        return err(400, "name required (no path separators)");
    }
    for d in skill_dirs() {
        let (name, desc, path) = skill_meta(&d);
        let dirname = d.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
        if name == want || dirname == want {
            let text = fs::read_to_string(&path).map_err(|e| ApiError::new(500, e.to_string()))?;
            let (content, trunc) = cap_text(&text, cfg().tool_output_cap);
            return Ok(json!({"name": name, "description": desc, "path": path.display().to_string(),
                             "content": content, "truncated": trunc}));
        }
    }
    err(404, format!("skill not found: {} (see skills_list)", want))
}

// ---------------- URLs / web fetch ----------------
fn validate_http_url(url: &str) -> TResult<()> {
    let (scheme, rest) = url.split_once("://").ok_or_else(|| ApiError::new(400, "url must be http:// or https://"))?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return err(400, "only http/https URLs are supported");
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return err(400, "url authority missing or userinfo not allowed");
    }
    if !authority.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c)) {
        return err(400, "url authority has invalid characters");
    }
    Ok(())
}
fn parse_authority(authority: &str, default_port: u16) -> TResult<(String, u16)> {
    if let Some(rest) = authority.strip_prefix('[') {
        match rest.split_once(']') {
            Some((host, after)) => {
                let port = if let Some(p) = after.strip_prefix(':') {
                    p.parse::<u16>().map_err(|_| ApiError::new(400, "bad port"))?
                } else { default_port };
                return Ok((host.to_string(), port));
            }
            None => return err(400, "bad ipv6 authority"),
        }
    }
    match authority.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
            Ok((h.to_string(), p.parse::<u16>().map_err(|_| ApiError::new(400, "bad port"))?))
        }
        _ => Ok((authority.to_string(), default_port)),
    }
}
fn hostport_from_target(target: &str, default_port: u16) -> TResult<(String, u16)> {
    let s = target.split("://").last().unwrap_or(target);
    let s = s.split('@').last().unwrap_or(s);
    let authority = s.split(['/', '?', '#']).next().unwrap_or("");
    parse_authority(authority, default_port)
}
fn fetch_http_native(url: &str, timeout: u64, max_bytes: usize, headers_only: bool)
    -> TResult<(u16, String, String)>
{
    use std::net::ToSocketAddrs;
    let mut current = url.to_string();
    for _hop in 0..=5 {
        let rest = current.strip_prefix("http://").ok_or_else(|| ApiError::new(501, "native fetch is http-only (install curl for https)"))?;
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], rest[i..].to_string()),
            None => (rest, "/".to_string()),
        };
        let (host, port) = parse_authority(authority, 80)?;
        let addrs: Vec<std::net::SocketAddr> = (host.as_str(), port).to_socket_addrs()
            .map_err(|e| ApiError::new(502, format!("DNS failed: {}", e)))?.collect();
        let addr = addrs.first().ok_or_else(|| ApiError::new(502, "DNS returned no addresses"))?;
        let mut stream = std::net::TcpStream::connect_timeout(addr, Duration::from_secs(timeout.max(1)))
            .map_err(|e| ApiError::new(502, format!("connect failed: {}", e)))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(timeout.max(1))));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(timeout.max(1))));
        let method = if headers_only { "HEAD" } else { "GET" };
        let req = format!("{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: arena-bridge\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
                          method, path, authority);
        stream.write_all(req.as_bytes()).map_err(|e| ApiError::new(502, e.to_string()))?;
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 16384];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => { buf.extend_from_slice(&chunk[..n]); if buf.len() > max_bytes { break; } }
                Err(_) => break,
            }
        }
        let split_at = buf.windows(4).position(|w| w == b"\r\n\r\n");
        let (headers, body_bytes) = match split_at {
            Some(i) => (String::from_utf8_lossy(&buf[..i]).to_string(),
                        if headers_only { Vec::new() } else { buf[i + 4..].to_vec() }),
            None => (String::from_utf8_lossy(&buf).to_string(), Vec::new()),
        };
        let status: u16 = headers.lines().next().and_then(|l| l.split_whitespace().nth(1))
            .and_then(|x| x.parse().ok()).unwrap_or(0);
        if (300..400).contains(&status) && !headers_only {
            let loc = headers.lines().find(|l| l.to_lowercase().starts_with("location:"))
                .map(|l| l.splitn(2, ':').nth(1).unwrap_or("").trim().to_string()).unwrap_or_default();
            if loc.starts_with("http://") { current = loc; continue; }
            if loc.starts_with("https://") {
                return err(501, "redirect to https:// needs curl (not installed)");
            }
        }
        return Ok((status, headers, String::from_utf8_lossy(&body_bytes).to_string()));
    }
    err(502, "too many redirects")
}
fn t_web_fetch(args: &Value) -> TResult<Value> {
    let url = arg_str(args, "url").unwrap_or("");
    validate_http_url(url)?;
    let timeout = arg_u64(args, "timeout_sec", 30).clamp(1, 120);
    let max_bytes = arg_u64(args, "max_bytes", 1_000_000).clamp(1000, 5_000_000) as usize;
    let headers_only = args.get("headers_only").and_then(|v| v.as_bool()).unwrap_or(false);
    let method_raw = arg_str(args, "method").unwrap_or("GET");
    let method = method_raw.trim().to_ascii_uppercase();
    if !["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"].contains(&method.as_str()) {
        return err(400, format!("unsupported method: {}", method_raw));
    }
    if headers_only && method != "GET" && method != "HEAD" {
        return err(400, "headers_only conflicts with method (use GET/HEAD)");
    }
    let body_arg = args.get("body").and_then(|v| v.as_str()).map(|s| s.to_string());
    if body_arg.as_ref().map(|b| b.len()).unwrap_or(0) > 100_000 {
        return err(413, "body too large for web_fetch (max 100000 chars)");
    }
    if headers_only && body_arg.is_some() { return err(400, "headers_only cannot be combined with body"); }
    let mut extra_headers: Vec<String> = Vec::new();
    if let Some(hobj) = args.get("headers").and_then(|v| v.as_object()) {
        for (k, v) in hobj {
            let val = v.as_str().unwrap_or("");
            if k.is_empty() || k.contains(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_')) || val.contains(['\r', '\n']) {
                return err(400, format!("invalid header: {}", k));
            }
            extra_headers.push(format!("{}: {}", k, val));
        }
    }
    let mut body_file: Option<PathBuf> = None;
    if let Some(bd) = &body_arg {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let bf = cfg_dir().join(format!(".webfetch-body-{}-{}.tmp", std::process::id(), n));
        fs::write(&bf, bd).map_err(|e| ApiError::new(500, e.to_string()))?;
        set_mode_600(&bf);
        body_file = Some(bf);
    }
    if let Some(curl) = which("curl") {
        let mut argv: Vec<String> = vec![curl, "-sS".into(), "-L".into(), "--max-redirs".into(), "5".into(),
            "--max-time".into(), timeout.to_string(), "-A".into(), format!("arena-bridge/{}", VERSION),
            "--max-filesize".into(), max_bytes.to_string()];
        if !headers_only && method != "GET" { argv.push("-X".into()); argv.push(method.clone()); }
        if let Some(bf) = &body_file { argv.push("--data-binary".into()); argv.push(format!("@{}", bf.display())); }
        for h in &extra_headers { argv.push("-H".into()); argv.push(h.clone()); }
        if headers_only {
            argv.push("-I".into());
        } else {
            argv.push("-w".into());
            argv.push("\n__ARENA_HTTP_CODE__:%{http_code}".into());
        }
        argv.push(url.to_string());
        let refs: Vec<&str> = argv.iter().map(|x| x.as_str()).collect();
        let cap = run_argv(&refs, timeout + 5);
        let mut text = cap.stdout.clone();
        let mut status: u16 = 0;
        if headers_only {
            for line in text.lines().rev() {
                if line.starts_with("HTTP/") {
                    status = line.split_whitespace().nth(1).and_then(|x| x.parse().ok()).unwrap_or(0);
                    break;
                }
            }
        } else if let Some(idx) = text.rfind("\n__ARENA_HTTP_CODE__:") {
            status = text[idx + "\n__ARENA_HTTP_CODE__:".len()..].trim().parse().unwrap_or(0);
            text = text[..idx].to_string();
        }
        let (body, trunc) = cap_text(&text, max_bytes);
        if let Some(bf) = &body_file { let _ = fs::remove_file(bf); }
        return Ok(json!({"ok": cap.code == Some(0), "url": url, "http_status": status,
                         "headers_only": headers_only, "method": method.as_str(), "via": "curl",
                         "text": if headers_only { String::new() } else { body.clone() },
                         "headers": if headers_only { body } else { String::new() },
                         "truncated": trunc, "exit_code": cap.code,
                         "error": cap_text(cap.stderr.trim(), 2000).0}));
    }
    if url.to_lowercase().starts_with("https://") {
        return err(501, "https fetch needs curl (not installed on this host)");
    }
    if (method != "GET" && method != "HEAD") || body_arg.is_some() {
        return err(501, "non-GET web_fetch needs curl (not installed on this host)");
    }
    let (status, headers, body) = fetch_http_native(url, timeout, max_bytes, headers_only)?;
    let (text, trunc) = cap_text(&body, max_bytes);
    Ok(json!({"ok": (200..300).contains(&status), "url": url, "http_status": status,
              "headers_only": headers_only, "method": method.as_str(), "via": "native-http",
              "text": text, "headers": headers, "truncated": trunc}))
}
fn t_open_url(args: &Value) -> TResult<Value> {
    let url = arg_str(args, "url").unwrap_or("");
    validate_http_url(url)?;
    let candidates: Vec<&str> = match std::env::consts::OS {
        "android" => vec!["termux-open-url", "xdg-open"],
        "macos" => vec!["open"],
        "windows" => vec!["cmd"],
        _ => vec!["xdg-open", "termux-open-url"],
    };
    for name in candidates {
        if let Some(path) = which(name) {
            let cap = if name == "cmd" {
                run_argv(&[&path, "/C", "start", "", url], 15)
            } else {
                run_argv(&[&path, url], 15)
            };
            return Ok(json!({"ok": cap.code == Some(0), "via": name, "url": url,
                             "exit_code": cap.code,
                             "detail": cap_text(cap.stderr.trim(), 1000).0}));
        }
    }
    err(501, "no URL opener found on this host (xdg-open/open/termux-open-url)")
}

// ---------------- OSINT basics ----------------
fn t_dns_lookup(args: &Value) -> TResult<Value> {
    use std::net::ToSocketAddrs;
    let host_raw = arg_str(args, "host").or_else(|| arg_str(args, "domain")).unwrap_or("");
    let host = host_raw.split("://").last().unwrap_or(host_raw).split('/').next().unwrap_or("").trim();
    if host.is_empty() { return err(400, "host required"); }
    match (host, 0u16).to_socket_addrs() {
        Ok(iter) => {
            let addrs: Vec<String> = iter.map(|a| a.ip().to_string()).collect::<std::collections::HashSet<_>>()
                .into_iter().collect();
            Ok(json!({"ok": !addrs.is_empty(), "host": host, "addresses": addrs}))
        }
        Err(e) => Ok(json!({"ok": false, "host": host, "addresses": [], "error": e.to_string()})),
    }
}
fn tcp_query_text(host: &str, port: u16, payload: &str, timeout: u64, cap: usize) -> TResult<String> {
    use std::net::ToSocketAddrs;
    let addrs: Vec<std::net::SocketAddr> = (host, port).to_socket_addrs()
        .map_err(|e| ApiError::new(502, format!("resolve {} failed: {}", host, e)))?.collect();
    let addr = addrs.first().ok_or_else(|| ApiError::new(502, "no addresses"))?;
    let mut stream = std::net::TcpStream::connect_timeout(addr, Duration::from_secs(timeout.max(1)))
        .map_err(|e| ApiError::new(502, format!("connect {}:{} failed: {}", host, port, e)))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(timeout.max(1))));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(timeout.max(1))));
    stream.write_all(payload.as_bytes()).map_err(|e| ApiError::new(502, e.to_string()))?;
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => { buf.extend_from_slice(&chunk[..n]); if buf.len() > cap { break; } }
            Err(_) => break,
        }
    }
    Ok(String::from_utf8_lossy(&buf).to_string())
}
fn t_whois_lookup(args: &Value) -> TResult<Value> {
    let target = arg_str(args, "target").or_else(|| arg_str(args, "query")).or_else(|| arg_str(args, "domain"))
        .unwrap_or("").trim();
    if target.is_empty() || target.len() > 253
        || !target.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c)) {
        return err(400, "target must be a domain or IP (letters/digits/._- only)");
    }
    let is_ip = target.parse::<std::net::IpAddr>().is_ok();
    let server = if is_ip { "whois.arin.net" } else { "whois.iana.org" };
    let text = tcp_query_text(server, 43, &format!("{}\r\n", target), 10, 200_000)?;
    let mut referral = String::new();
    let mut full = text.clone();
    for line in text.lines() {
        if line.to_lowercase().starts_with("referralserver:") {
            if let Some(rest) = line.splitn(2, ':').nth(1) {
                let r = rest.trim().strip_prefix("whois://").unwrap_or(rest.trim());
                let rhost = r.split(['/', ':']).next().unwrap_or("").to_string();
                if !rhost.is_empty() && rhost != server {
                    referral = rhost.clone();
                    if let Ok(more) = tcp_query_text(&rhost, 43, &format!("{}\r\n", target), 10, 200_000) {
                        full = format!("{}\n--- referral: {} ---\n{}", text, rhost, more);
                    }
                }
            }
            break;
        }
    }
    let (out, trunc) = cap_text(&full, cfg().tool_output_cap);
    Ok(json!({"ok": true, "target": target, "server": server, "referral": referral,
              "text": out, "truncated": trunc}))
}
fn t_ssl_cert_info(args: &Value) -> TResult<Value> {
    if which("openssl").is_none() { return err(501, "openssl not found on this host"); }
    let target = arg_str(args, "host").or_else(|| arg_str(args, "url")).or_else(|| arg_str(args, "target"))
        .unwrap_or("");
    if target.is_empty() { return err(400, "host required"); }
    let (host, port) = hostport_from_target(target, 443)?;
    let hp = format!("{}:{}", host, port);
    let mut cmd = Command::new("openssl");
    cmd.args(["s_client", "-connect", &hp, "-servername", &host, "-showcerts"]);
    let cap = run_capture_stdin(cmd, b"", 20);
    let combined = format!("{}\n{}", cap.stdout, cap.stderr);
    let mut lines: Vec<String> = Vec::new();
    for line in combined.lines() {
        let l = line.trim();
        if l.contains("subject=") || l.contains("issuer=") || l.contains("NotBefore")
            || l.contains("NotAfter") || l.contains("Verify return code")
            || l.starts_with("Protocol") || l.starts_with("Cipher") {
            lines.push(l.chars().take(300).collect());
            if lines.len() >= 30 { break; }
        }
    }
    Ok(json!({"ok": !lines.is_empty(), "host": host, "port": port,
              "exit_code": cap.code, "cert_lines": lines, "timed_out": cap.timed_out}))
}

// ---------------- media (ffmpeg) ----------------
fn t_video_probe(args: &Value) -> TResult<Value> {
    if which("ffprobe").is_none() { return err(501, "ffprobe not found (install ffmpeg)"); }
    let input = check_read_path(arg_str(args, "path").or_else(|| arg_str(args, "input")).unwrap_or(""))?;
    let inp = input.to_string_lossy().to_string();
    let cap = run_argv(&["ffprobe", "-v", "error", "-show_format", "-show_streams", "-of", "json", &inp], 60);
    let media: Value = serde_json::from_str(&cap.stdout).unwrap_or(Value::Null);
    Ok(json!({"ok": cap.code == Some(0), "input": inp, "exit_code": cap.code, "media": media,
              "detail": cap_text(cap.stderr.trim(), 2000).0}))
}
fn t_video_thumbnail(args: &Value) -> TResult<Value> {
    if which("ffmpeg").is_none() { return err(501, "ffmpeg not found (install ffmpeg)"); }
    let input = check_read_path(arg_str(args, "path").or_else(|| arg_str(args, "input")).unwrap_or(""))?;
    let output = check_write_path(arg_str(args, "output").unwrap_or(""))?;
    if let Some(parent) = output.parent() { let _ = fs::create_dir_all(parent); }
    let at = args.get("at_sec").and_then(|v| v.as_f64()).unwrap_or(1.0);
    let inp = input.to_string_lossy().to_string();
    let outp = output.to_string_lossy().to_string();
    let at_s = format!("{}", at);
    let cap = run_argv(&["ffmpeg", "-y", "-ss", &at_s, "-i", &inp, "-frames:v", "1", "-q:v", "2", &outp], 120);
    let size = fs::metadata(&output).map(|m| m.len()).unwrap_or(0);
    Ok(json!({"ok": cap.code == Some(0) && size > 0, "input": inp, "output": outp,
              "size": size, "exit_code": cap.code,
              "detail": cap_text(cap.stderr.trim(), 2000).0}))
}
fn t_media_convert(args: &Value) -> TResult<Value> {
    if which("ffmpeg").is_none() { return err(501, "ffmpeg not found (install ffmpeg)"); }
    let input = check_read_path(arg_str(args, "path").or_else(|| arg_str(args, "input")).unwrap_or(""))?;
    let output = check_write_path(arg_str(args, "output").unwrap_or(""))?;
    if let Some(parent) = output.parent() { let _ = fs::create_dir_all(parent); }
    let mut argv: Vec<String> = vec!["ffmpeg".into(), "-y".into(), "-i".into(),
                                     input.to_string_lossy().to_string()];
    if let Some(extra) = args.get("extra_args").and_then(|v| v.as_array()) {
        if extra.len() > 20 { return err(400, "at most 20 extra_args"); }
        for item in extra {
            let s = item.as_str().ok_or_else(|| ApiError::new(400, "extra_args must be strings"))?;
            if s.len() > 200 || s.contains('\n') { return err(400, "extra_args item too long/multiline"); }
            argv.push(s.to_string());
        }
    }
    argv.push(output.to_string_lossy().to_string());
    let timeout = arg_u64(args, "timeout_sec", 300).clamp(1, cfg().bash_max_timeout);
    let refs: Vec<&str> = argv.iter().map(|x| x.as_str()).collect();
    let cap = run_argv(&refs, timeout);
    let size = fs::metadata(&output).map(|m| m.len()).unwrap_or(0);
    Ok(json!({"ok": cap.code == Some(0) && size > 0, "input": input.display().to_string(),
              "output": output.display().to_string(), "size": size, "exit_code": cap.code,
              "timed_out": cap.timed_out, "duration_ms": cap.ms,
              "detail": cap_text(cap.stderr.trim(), 3000).0}))
}

// ---------------- social connectors (configured, confirm-gated) ----------------
fn curl_json_post(url: &str, bearer: Option<&str>, payload: &Value, timeout: u64) -> Capture {
    let mut argv: Vec<String> = vec!["curl".into(), "-sS".into(), "--max-time".into(),
        timeout.to_string(), "-H".into(), "Content-Type: application/json".into()];
    if let Some(tok) = bearer {
        argv.push("-H".into());
        argv.push(format!("Authorization: Bearer {}", tok));
    }
    argv.push("--data".into());
    argv.push("@-".into());
    argv.push(url.to_string());
    let refs: Vec<&str> = argv.iter().map(|x| x.as_str()).collect();
    let mut cmd = Command::new("curl");
    cmd.args(&refs[1..]);
    run_capture_stdin(cmd, serde_json::to_string(payload).unwrap_or_default().as_bytes(), timeout + 5)
}
fn t_telegram_send(args: &Value) -> TResult<Value> {
    let token = cfg().telegram_bot_token.clone();
    let chat_id = cfg().telegram_chat_id.clone();
    if token.is_empty() || chat_id.is_empty() {
        return Ok(json!({"ok": false, "configured": false,
                         "detail": "set telegram_bot_token + telegram_chat_id in config to enable"}));
    }
    if args.get("confirm").and_then(|v| v.as_bool()) != Some(true) {
        return err(403, "telegram_send requires confirm:true (external side effect)");
    }
    if which("curl").is_none() { return err(501, "curl not found on this host"); }
    let message = arg_str(args, "message").or_else(|| arg_str(args, "text")).unwrap_or("");
    if message.is_empty() { return err(400, "message required"); }
    let mut payload = json!({"chat_id": chat_id, "text": message});
    if let Some(pm) = arg_str(args, "parse_mode") {
        payload.as_object_mut().map(|m| m.insert("parse_mode".into(), json!(pm)));
    }
    let url = format!("https://api.telegram.org/bot{}/sendMessage", token);
    let cap = curl_json_post(&url, None, &payload, 20);
    let parsed: Value = serde_json::from_str(&cap.stdout).unwrap_or(Value::Null);
    let ok = parsed.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    Ok(json!({"ok": ok, "via": "telegram-bot-api", "response": parsed,
              "exit_code": cap.code, "detail": cap_text(cap.stderr.trim(), 1000).0}))
}
fn t_mastodon_post(args: &Value) -> TResult<Value> {
    let instance_raw = cfg().mastodon_instance.clone();
    let token = cfg().mastodon_access_token.clone();
    if instance_raw.is_empty() || token.is_empty() {
        return Ok(json!({"ok": false, "configured": false,
                         "detail": "set mastodon_instance + mastodon_access_token in config to enable"}));
    }
    if args.get("confirm").and_then(|v| v.as_bool()) != Some(true) {
        return err(403, "mastodon_post requires confirm:true (external side effect)");
    }
    if which("curl").is_none() { return err(501, "curl not found on this host"); }
    let message = arg_str(args, "message").or_else(|| arg_str(args, "text")).unwrap_or("");
    if message.is_empty() { return err(400, "message required"); }
    let instance = instance_raw.trim_end_matches('/')
        .strip_prefix("https://").unwrap_or(instance_raw.trim_end_matches('/'));
    if instance.is_empty() || instance.contains('/') || !instance.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c)) {
        return err(400, "mastodon_instance must be a bare host like mastodon.social");
    }
    let visibility = arg_str(args, "visibility").unwrap_or("public");
    if !["public", "unlisted", "private", "followers"].contains(&visibility) {
        return err(400, "visibility must be public|unlisted|private|followers");
    }
    let payload = json!({"status": message, "visibility": visibility});
    let url = format!("https://{}/api/v1/statuses", instance);
    let cap = curl_json_post(&url, Some(&token), &payload, 20);
    let parsed: Value = serde_json::from_str(&cap.stdout).unwrap_or(Value::Null);
    Ok(json!({"ok": cap.code == Some(0) && parsed.get("id").is_some(),
              "via": "mastodon-api", "instance": instance,
              "response": parsed, "exit_code": cap.code,
              "detail": cap_text(cap.stderr.trim(), 1000).0}))
}

// ---------------- sub-agent runner (allowlisted CLIs) ----------------
fn t_agent_run(args: &Value) -> TResult<Value> {
    let program = arg_str(args, "program").unwrap_or("").trim();
    if program.is_empty() { return err(400, "program required"); }
    let prog_name = Path::new(program).file_name().map(|x| x.to_string_lossy().to_string())
        .unwrap_or_else(|| program.to_string());
    let allowed = cfg().agent_commands.iter().any(|a| {
        a == program
            || Path::new(a).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default() == prog_name
    });
    if !allowed {
        return err(403, format!("program '{}' is not in agent_commands config allowlist", prog_name));
    }
    let prompt = arg_str(args, "prompt").ok_or_else(|| ApiError::new(400, "prompt required"))?;
    let mut argv: Vec<String> = Vec::new();
    let custom = args.get("argv").and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect::<Vec<String>>());
    if let Some(tpl) = custom {
        if tpl.is_empty() { return err(400, "argv must be non-empty"); }
        let mut replaced = false;
        for a in tpl {
            if a.contains("{prompt}") { replaced = true; argv.push(a.replace("{prompt}", prompt)); }
            else { argv.push(a); }
        }
        if !replaced { argv.push(prompt.to_string()); }
    } else {
        argv = match prog_name.as_str() {
            "claude" => vec![program.to_string(), "-p".into(), prompt.to_string()],
            "codex" => vec![program.to_string(), "exec".into(), prompt.to_string()],
            _ => return err(400, format!("no built-in argv template for '{}' (pass argv with {{prompt}})", prog_name)),
        };
    }
    if which(&argv[0]).is_none() {
        return err(501, format!("agent program not found on this host: {}", argv[0]));
    }
    let cwd = git_dir_arg(args)?;
    let timeout = arg_u64(args, "timeout_sec", 300).clamp(1, cfg().bash_max_timeout);
    let mut cmd = Command::new(&argv[0]);
    if argv.len() > 1 { cmd.args(&argv[1..]); }
    cmd.current_dir(&cwd);
    let cap = run_capture(cmd, timeout);
    let (o, ot) = cap_text(&cap.stdout, cfg().tool_output_cap);
    let (e, et) = cap_text(&cap.stderr, cfg().tool_output_cap);
    Ok(json!({"ok": cap.code == Some(0), "program": prog_name, "argv": argv,
              "cwd": cwd.display().to_string(), "exit_code": cap.code,
              "timed_out": cap.timed_out, "duration_ms": cap.ms,
              "stdout": o, "stderr": e, "stdout_truncated": ot, "stderr_truncated": et}))
}

// ---------------- v3.3 additions ----------------
fn t_file_read_range(args: &Value) -> TResult<Value> {
    use std::io::{Read, Seek, SeekFrom};
    let p = check_read_path(arg_str(args, "path").unwrap_or(""))?;
    if !p.is_file() { return err(404, format!("not a file: {}", p.display())); }
    let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    let offset = arg_u64(args, "offset", 0);
    let max_bytes = arg_u64(args, "max_bytes", 1_000_000).clamp(1, 5_000_000) as usize;
    if offset >= size {
        return Ok(json!({"path": p.display().to_string(), "size": size, "offset": offset,
                         "bytes_read": 0, "next_offset": null, "eof": true,
                         "content": "", "binary": false}));
    }
    let mut f = fs::File::open(&p).map_err(|e| ApiError::new(500, e.to_string()))?;
    f.seek(SeekFrom::Start(offset)).map_err(|e| ApiError::new(500, e.to_string()))?;
    let want = std::cmp::min(max_bytes as u64, size - offset);
    let mut buf: Vec<u8> = Vec::new();
    let n = f.take(want).read_to_end(&mut buf).map_err(|e| ApiError::new(500, e.to_string()))? as u64;
    let next = if offset + n < size { json!(offset + n) } else { Value::Null };
    match String::from_utf8(buf.clone()) {
        Ok(text) => Ok(json!({"path": p.display().to_string(), "size": size, "offset": offset,
                              "bytes_read": n, "next_offset": next, "eof": offset + n >= size,
                              "content": text, "binary": false})),
        Err(_) => Ok(json!({"path": p.display().to_string(), "size": size, "offset": offset,
                            "bytes_read": n, "next_offset": next, "eof": offset + n >= size,
                            "content_base64": b64(&buf), "binary": true})),
    }
}
fn json_walk<'a>(v: &'a Value, query: &str) -> Option<&'a Value> {
    let mut cur = v;
    if query.is_empty() || query == "$" { return Some(cur); }
    for seg in query.split('.') {
        if seg.is_empty() { continue; }
        let mut rest = seg;
        while let Some(stripped) = rest.strip_prefix('[') {
            let end = stripped.find(']')?;
            let idx: usize = stripped[..end].parse().ok()?;
            cur = cur.as_array()?.get(idx)?;
            rest = &stripped[end + 1..];
        }
        if !rest.is_empty() {
            let (key, mut tail) = match rest.find('[') {
                Some(i) => (&rest[..i], &rest[i..]),
                None => (rest, ""),
            };
            if !key.is_empty() { cur = cur.as_object()?.get(key)?; }
            while let Some(stripped) = tail.strip_prefix('[') {
                let end = stripped.find(']')?;
                let idx: usize = stripped[..end].parse().ok()?;
                cur = cur.as_array()?.get(idx)?;
                tail = &stripped[end + 1..];
            }
        }
    }
    Some(cur)
}
fn t_json_query(args: &Value) -> TResult<Value> {
    let query = arg_str(args, "query").unwrap_or("");
    if query.is_empty() { return err(400, "query required (dotted path, e.g. a.b[0].c)"); }
    let text: String = if let Some(p) = arg_str(args, "path") {
        let path = check_read_path(p)?;
        if !path.is_file() { return err(404, format!("not a file: {}", path.display())); }
        let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if size > cfg().file_read_max_mb * 1024 * 1024 { return err(413, "file too large for json_query (page through it with file_read_range)"); }
        fs::read_to_string(&path).map_err(|e| ApiError::new(400, format!("read/utf8: {}", e)))?
    } else if let Some(t) = args.get("text").and_then(|v| v.as_str()) {
        if t.len() > 1_000_000 { return err(413, "text too large for json_query"); }
        t.to_string()
    } else { return err(400, "provide path or text"); };
    let doc: Value = serde_json::from_str(&text).map_err(|e| ApiError::new(400, format!("invalid JSON: {}", e)))?;
    match json_walk(&doc, query) {
        Some(v) => Ok(json!({"found": true, "query": query, "value": v})),
        None => Ok(json!({"found": false, "query": query, "value": null})),
    }
}
fn t_diff_files(args: &Value) -> TResult<Value> {
    let pa = arg_str(args, "path_a").or_else(|| arg_str(args, "a")).unwrap_or("");
    let pb = arg_str(args, "path_b").or_else(|| arg_str(args, "b")).unwrap_or("");
    if pa.is_empty() || pb.is_empty() { return err(400, "path_a and path_b required"); }
    let ya = check_read_path(pa)?;
    let yb = check_read_path(pb)?;
    if !ya.is_file() { return err(404, format!("not a file: {}", ya.display())); }
    if !yb.is_file() { return err(404, format!("not a file: {}", yb.display())); }
    let ta = fs::read_to_string(&ya).map_err(|e| ApiError::new(400, format!("read {}: {}", ya.display(), e)))?;
    let tb = fs::read_to_string(&yb).map_err(|e| ApiError::new(400, format!("read {}: {}", yb.display(), e)))?;
    let la: Vec<&str> = ta.lines().collect();
    let lb: Vec<&str> = tb.lines().collect();
    let (na, nb) = (la.len(), lb.len());
    if (na as u64) * (nb as u64) > 4_000_000 { return err(413, "files too large to diff here (use git_diff)"); }
    let mut dp = vec![vec![0u32; nb + 1]; na + 1];
    for i in (0..na).rev() {
        for j in (0..nb).rev() {
            dp[i][j] = if la[i] == lb[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
        }
    }
    let mut out: Vec<String> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < na && j < nb {
        if la[i] == lb[j] { out.push(format!("  {}", la[i])); i += 1; j += 1; }
        else if dp[i + 1][j] >= dp[i][j + 1] { out.push(format!("- {}", la[i])); i += 1; }
        else { out.push(format!("+ {}", lb[j])); j += 1; }
    }
    while i < na { out.push(format!("- {}", la[i])); i += 1; }
    while j < nb { out.push(format!("+ {}", lb[j])); j += 1; }
    let (diff, trunc) = cap_text(&out.join("\n"), cfg().tool_output_cap);
    Ok(json!({"path_a": ya.display().to_string(), "path_b": yb.display().to_string(),
              "lines_a": na, "lines_b": nb, "changed": ta != tb,
              "diff": diff, "truncated": trunc}))
}
fn t_env_list(_args: &Value) -> TResult<Value> {
    let sensitive = |k: &str| {
        let u = k.to_ascii_uppercase();
        ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "API_KEY", "APIKEY", "PRIVATE", "CREDENTIAL", "AUTH"]
            .iter().any(|w| u.contains(w))
    };
    let mut vars = std::collections::BTreeMap::new();
    let mut redacted: Vec<String> = Vec::new();
    for (k, v) in std::env::vars() {
        if sensitive(&k) { vars.insert(k.clone(), "***".to_string()); redacted.push(k); }
        else { vars.insert(k, v); }
    }
    let count = vars.len();
    Ok(json!({"count": count, "vars": vars, "redacted": redacted}))
}
fn git_rev_ok(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && !s.contains("..")
        && s.chars().all(|c| c.is_ascii_alphanumeric() || "._/-^~{}".contains(c))
}
fn t_git_show(args: &Value) -> TResult<Value> {
    if which("git").is_none() { return err(501, "git not found on this host"); }
    let cwd = git_dir_arg(args)?;
    let rev = arg_str(args, "rev").unwrap_or("HEAD");
    if !git_rev_ok(rev) { return err(400, format!("invalid rev: {}", rev)); }
    let cap = run_git(&cwd, &["show", "--stat", "-p", rev], 30);
    let (out, trunc) = cap_text(&cap.stdout, cfg().tool_output_cap);
    Ok(json!({"ok": cap.code == Some(0), "rev": rev, "cwd": cwd.display().to_string(),
              "exit_code": cap.code, "output": out, "truncated": trunc,
              "detail": cap_text(cap.stderr.trim(), 2000).0}))
}
fn t_device_screenshot(args: &Value) -> TResult<Value> {
    let bin = match which("termux-screenshot") {
        Some(b) => b,
        None => return err(501, "termux-screenshot not found (install the Termux:API app + termux-api package)"),
    };
    let out_arg = arg_str(args, "output").or_else(|| arg_str(args, "path"));
    let p = match out_arg {
        Some(o) => check_write_path(o)?,
        None => cfg_dir().join("screenshot.png"),
    };
    if let Some(parent) = p.parent() { let _ = fs::create_dir_all(parent); }
    let out_s = p.display().to_string();
    let argv: Vec<&str> = vec![bin.as_str(), "-o", out_s.as_str()];
    let cap = run_argv(&argv, 30);
    if !p.is_file() {
        return Ok(json!({"ok": false, "via": "termux-screenshot", "exit_code": cap.code,
                         "error": cap_text(cap.stderr.trim(), 2000).0,
                         "detail": "screenshot file was not created (termux-screenshot -o unsupported on this build?)"}));
    }
    Ok(json!({"ok": true, "via": "termux-screenshot", "path": p.display().to_string(),
              "size": fs::metadata(&p).map(|m| m.len()).unwrap_or(0)}))
}
fn tool_annotations(name: &str) -> Value {
    match scope_of(name) {
        Some("read") => {
            let mut m = json!({"readOnlyHint": true, "idempotentHint": true});
            if name == "web_fetch" { m["openWorldHint"] = json!(true); }
            m
        }
        Some("write") => json!({"readOnlyHint": false, "destructiveHint": name == "delete_path"}),
        _ => {
            let mut m = json!({"readOnlyHint": false});
            if matches!(name, "bash" | "adb_shell" | "adb_connect" | "open_url" | "telegram_send"
                        | "mastodon_post" | "agent_run" | "device_screenshot") {
                m["openWorldHint"] = json!(true);
            }
            m
        }
    }
}
fn mcp_resources_list() -> Value {
    json!([
        {"uri": "arena-bridge://prompt", "name": "Agent prompt",
         "description": "The full agent briefing (same text as GET /prompt and the MCP initialize instructions).",
         "mimeType": "text/plain"},
        {"uri": "arena-bridge://config", "name": "Bridge configuration (redacted)",
         "description": "Effective settings from config_get; tokens and hashes are never included.",
         "mimeType": "application/json"},
        {"uri": "arena-bridge://catalogue", "name": "Tool catalogue summary",
         "description": "Every tool with its scope and group (names only; full schemas via tools/list).",
         "mimeType": "application/json"}
    ])
}
fn mcp_resource_contents(uri: &str) -> Option<Value> {
    match uri {
        "arena-bridge://prompt" => Some(json!([{"uri": uri, "mimeType": "text/plain", "text": prompt_text()}])),
        "arena-bridge://config" => {
            let v = t_config_get(&json!({})).ok()?;
            Some(json!([{"uri": uri, "mimeType": "application/json",
                         "text": serde_json::to_string_pretty(&v).unwrap_or_default()}]))
        }
        "arena-bridge://catalogue" => {
            let snap = catalog_snapshot();
            let tools: Vec<Value> = snap.iter().map(|t| {
                let n = tool_name_of(t);
                json!({"name": n, "scope": scope_of(&n).unwrap_or("plugin"), "group": tool_group(&n)})
            }).collect();
            let text = serde_json::to_string_pretty(&json!({"count": tools.len(), "tools": tools})).unwrap_or_default();
            Some(json!([{"uri": uri, "mimeType": "application/json", "text": text}]))
        }
        _ => None,
    }
}

fn builtin_scope_of(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "bash" | "start_process" | "read_process_output" | "write_process" | "kill_process"
        | "adb_connect" | "adb_shell" | "wake_lock" | "wake_unlock"
        | "config_set" | "plugin_reload" | "apply_patch" | "open_url" | "video_thumbnail"
        | "media_convert" | "telegram_send" | "mastodon_post" | "agent_run" | "device_screenshot" => "exec",
        "write_file" | "edit_file" | "delete_path" | "file_put" | "log_note" | "notify_user"
        | "todo_write" => "write",
        "read_file" | "list_dir" | "search_files" | "file_get" | "sysinfo" | "audit_log"
        | "audit_artifact" | "list_processes" | "adb_devices" | "telegram_inbox" | "telegram_status"
        | "config_get" | "doctor" | "tool_which" | "file_stat" | "disk_usage" | "file_tail"
        | "hash_file" | "process_list" | "port_list" | "plugins_list"
        | "glob_files" | "git_status" | "git_diff" | "git_log" | "todo_read"
        | "file_read_range" | "json_query" | "diff_files" | "env_list" | "git_show"
        | "skills_list" | "skill_read" | "catalog_search" | "web_fetch" | "dns_lookup"
        | "whois_lookup" | "ssl_cert_info" | "video_probe" => "read",
        "chrome_launch" | "chrome_profiles" | "chrome_attach" | "chrome_tabs" | "chrome_activate" | "chrome_open"
        | "chrome_navigate" | "chrome_snapshot" | "chrome_observe" | "chrome_fill_editor" | "chrome_wait_for"
        | "chrome_click" | "chrome_type" | "chrome_press" | "chrome_screenshot" | "chrome_evaluate" | "chrome_stop"
        | "mac_see" | "mac_click" | "mac_type" | "mac_key" | "mac_scroll" | "mac_move" | "mac_drag" | "mac_apps"
        | "mac_windows" | "mac_app_launch" | "mac_app_focus" | "mac_app_quit" | "mac_element" | "mac_set"
        | "mac_menu" | "mac_menu_click" | "mac_spaces" | "mac_space_switch" | "mac_wait" | "mac_permissions" => "exec",
        _ => return None,
    })
}
fn scope_of(tool: &str) -> Option<&'static str> {
    if let Some(s) = builtin_scope_of(tool) { return Some(s); }
    let p = plugin_by_name(tool)?;
    Some(match p.scope.as_str() { "read" => "read", "write" => "write", _ => "exec" })
}
fn dispatch(tool: &str, args: &Value, scope: &str) -> TResult<Value> {
    if cfg().disabled.contains(tool) { return err(403, format!("tool disabled by config: {}", tool)); }
    let need = scope_of(tool).ok_or_else(|| ApiError::new(404, format!("unknown tool: {}", tool)))?;
    if scope != "admin" && need != scope {
        return err(403, format!("tool {} needs scope '{}', token scope is '{}'", tool, need, scope));
    }
    if tool.starts_with("chrome_") { return err(501, "Chrome/CDP tools are unavailable on this Android/Termux host in bridge v3"); }
    if tool.starts_with("mac_") { return err(501, "macOS/Peekaboo tools are unavailable on this Android/Termux host in bridge v3"); }
    match tool {
        "bash" => t_bash(args),
        "read_file" => t_read_file(args),
        "write_file" => t_write_file(args),
        "edit_file" => t_edit_file(args),
        "list_dir" => t_list_dir(args),
        "search_files" => t_search_files(args),
        "delete_path" => t_delete_path(args),
        "file_get" => t_file_get(args),
        "file_put" => t_file_put(args),
        "sysinfo" => t_sysinfo(args),
        "audit_log" => t_audit_log(args),
        "log_note" => t_log_note(args),
        "audit_artifact" => t_audit_artifact(args),
        "start_process" => t_start_process(args),
        "read_process_output" => t_read_process_output(args),
        "write_process" => t_write_process(args),
        "kill_process" => t_kill_process(args),
        "list_processes" => t_list_processes(args),
        "adb_devices" => t_adb_devices(args),
        "adb_connect" => t_adb_connect(args),
        "adb_shell" => t_adb_shell(args),
        "wake_lock" => t_wake_lock(args),
        "wake_unlock" => t_wake_unlock(args),
        "notify_user" => t_notify_user(args),
        "telegram_inbox" | "telegram_status" => t_telegram(args),
        "config_get" => t_config_get(args),
        "config_set" => t_config_set(args),
        "doctor" => t_doctor(args),
        "tool_which" => t_tool_which(args),
        "file_stat" => t_file_stat(args),
        "disk_usage" => t_disk_usage(args),
        "file_tail" => t_file_tail(args),
        "hash_file" => t_hash_file(args),
        "process_list" => t_process_list(args),
        "port_list" => t_port_list(args),
        "plugins_list" => t_plugins_list(args),
        "plugin_reload" => t_plugin_reload(args),
        "glob_files" => t_glob_files(args),
        "git_status" => t_git_status(args),
        "git_diff" => t_git_diff(args),
        "git_log" => t_git_log(args),
        "apply_patch" => t_apply_patch(args),
        "todo_write" => t_todo_write(args),
        "todo_read" => t_todo_read(args),
        "catalog_search" => t_catalog_search(args),
        "skills_list" => t_skills_list(args),
        "skill_read" => t_skill_read(args),
        "web_fetch" => t_web_fetch(args),
        "open_url" => t_open_url(args),
        "dns_lookup" => t_dns_lookup(args),
        "whois_lookup" => t_whois_lookup(args),
        "ssl_cert_info" => t_ssl_cert_info(args),
        "video_probe" => t_video_probe(args),
        "video_thumbnail" => t_video_thumbnail(args),
        "media_convert" => t_media_convert(args),
        "telegram_send" => t_telegram_send(args),
        "mastodon_post" => t_mastodon_post(args),
        "agent_run" => t_agent_run(args),
        "file_read_range" => t_file_read_range(args),
        "json_query" => t_json_query(args),
        "diff_files" => t_diff_files(args),
        "env_list" => t_env_list(args),
        "git_show" => t_git_show(args),
        "device_screenshot" => t_device_screenshot(args),
        _ => match plugin_by_name(tool) {
            Some(p) => run_plugin(&p, args),
            None => err(404, format!("unknown tool: {}", tool)),
        },
    }
}
fn tool_obj(name: &str, desc: &str) -> Value {
    json!({"name": name, "description": desc,
           "inputSchema": {"type": "object", "properties": {}, "required": [], "additionalProperties": true}})
}
fn tool_obj_full(name: &str, desc: &str, props: Value, required: Value) -> Value {
    json!({"name": name, "description": desc,
           "inputSchema": {"type": "object", "properties": props, "required": required, "additionalProperties": true}})
}
fn build_catalog() -> Vec<Value> {
    let s = json!({"type": "string"}); let i = json!({"type": "integer"});
    let b = json!({"type": "boolean"}); let o = json!({"type": "object"});
    vec![
        tool_obj_full("bash", "Run a shell command. Returns stdout/stderr/exit_code (capped).",
            json!({"command": s, "cwd": s, "timeout_sec": i, "env": o}), json!(["command"])),
        tool_obj_full("read_file", "Read a text file (or image as base64).",
            json!({"path": s, "offset": i, "limit": i}), json!(["path"])),
        tool_obj_full("write_file", "Create/overwrite/append a text file.",
            json!({"path": s, "content": s, "append": b}), json!(["path", "content"])),
        tool_obj_full("edit_file", "Replace exactly one occurrence of old_text.",
            json!({"path": s, "old_text": s, "new_text": s}), json!(["path", "old_text", "new_text"])),
        tool_obj_full("list_dir", "List directory (top level, or recursive).",
            json!({"path": s, "recursive": b}), json!(["path"])),
        tool_obj_full("search_files", "Search text in files under a path.",
            json!({"path": s, "query": s, "regex": b, "glob": s, "max_results": i}), json!(["query"])),
        tool_obj_full("delete_path", "Move a file/dir to the bridge trash (reversible, never permanent).",
            json!({"path": s}), json!(["path"])),
        tool_obj_full("file_get", "Download a file as base64 (prefer GET /files for large files).",
            json!({"path": s}), json!(["path"])),
        tool_obj_full("file_put", "Upload a file from base64.",
            json!({"path": s, "data_base64": s}), json!(["path", "data_base64"])),
        tool_obj("sysinfo", "Host/Android/CPU/memory/disk/bridge snapshot."),
        tool_obj_full("audit_log", "Tail the redacted audit log.", json!({"limit": i, "tool": s}), json!([])),
        tool_obj_full("log_note", "Append a note to the audit log.", json!({"message": s}), json!(["message"])),
        tool_obj_full("audit_artifact", "Fetch a bridge-data file (e.g. process log) as base64.",
            json!({"path": s}), json!(["path"])),
        tool_obj_full("start_process", "Start a background process; returns session_id.",
            json!({"command": s, "cwd": s, "env": o}), json!(["command"])),
        tool_obj_full("read_process_output", "Wait for and read new process output (cursor-based).",
            json!({"session_id": s, "timeout_sec": i, "tail_lines": i, "drain": b}), json!(["session_id"])),
        tool_obj_full("write_process", "Write to a process's stdin.",
            json!({"session_id": s, "data": s}), json!(["session_id", "data"])),
        tool_obj_full("kill_process", "Terminate a background process (TERM, then KILL).",
            json!({"session_id": s}), json!(["session_id"])),
        tool_obj("list_processes", "List background process sessions."),
        tool_obj("adb_devices", "List ADB devices."),
        tool_obj_full("adb_connect", "adb connect host:port (never root/su).",
            json!({"target": s}), json!(["target"])),
        tool_obj_full("adb_shell", "Run an adb shell command (su/sudo/reboot/sysfs writes blocked).",
            json!({"command": s, "serial": s, "timeout_sec": i}), json!(["command"])),
        tool_obj("wake_lock", "termux-wake-lock (keeps Termux awake; use plugged in)."),
        tool_obj("wake_unlock", "Release the Termux wakelock."),
        tool_obj_full("notify_user", "Send a local notification if a backend exists.",
            json!({"message": s, "title": s}), json!(["message"])),
        tool_obj("telegram_inbox", "Telegram inbox (not configured on this host)."),
        tool_obj("telegram_status", "Telegram status (not configured on this host)."),
        tool_obj_full("config_get", "Effective settings (redacted) + config file values.",
            json!({"settings": o}), json!([])),
        tool_obj_full("config_set", "Update settings in the config file (restart required). Admin only.",
            json!({"settings": o}), json!(["settings"])),
        tool_obj_full("doctor", "Host/config/plugin/program health checks.",
            json!({"programs": {"type": "array", "items": s}}), json!([])),
        tool_obj_full("tool_which", "Resolve program names to paths on this host.",
            json!({"program": s, "programs": {"type": "array", "items": s}}), json!([])),
        tool_obj_full("file_stat", "Stat a path: size, type, mtime, mode.",
            json!({"path": s}), json!(["path"])),
        tool_obj_full("disk_usage", "Recursive size of a file/dir (no symlink following).",
            json!({"path": s, "max_entries": i}), json!(["path"])),
        tool_obj_full("file_tail", "Last N lines of a text file.",
            json!({"path": s, "lines": i}), json!(["path"])),
        tool_obj_full("hash_file", "SHA-256 of a file (streamed).",
            json!({"path": s, "algorithm": s}), json!(["path"])),
        tool_obj_full("process_list", "List host processes from /proc (pid, ppid, comm, cmdline).",
            json!({"limit": i, "filter": s}), json!([])),
        tool_obj_full("port_list", "List TCP/UDP ports from /proc/net with owning pid when visible.",
            json!({"limit": i, "listening_only": b}), json!([])),
        tool_obj("plugins_list", "List loaded plugins (manifest tools) and load errors."),
        tool_obj("plugin_reload", "Rescan the plugins directory and reload plugin tools. Admin only."),
        tool_obj_full("glob_files", "Find files by glob pattern (** supported) under a directory.",
            json!({"pattern": s, "path": s, "max_results": i}), json!(["pattern"])),
        tool_obj_full("git_status", "git status -b --porcelain in a directory (structured).",
            json!({"path": s}), json!([])),
        tool_obj_full("git_diff", "git diff (optionally --cached / --stat) in a directory.",
            json!({"path": s, "staged": b, "stat": b}), json!([])),
        tool_obj_full("git_log", "git log --oneline in a directory.",
            json!({"path": s, "limit": i}), json!([])),
        tool_obj_full("apply_patch", "Apply a unified diff (git apply --check first, then apply). Admin only.",
            json!({"patch": s, "path": s, "strip": i, "timeout_sec": i}), json!(["patch"])),
        tool_obj_full("todo_write", "Replace the agent todo list (persisted in the bridge data dir).",
            json!({"todos": {"type": "array", "items": o}}), json!(["todos"])),
        tool_obj("todo_read", "Read the persisted agent todo list."),
        tool_obj_full("catalog_search", "Search the full tool catalog by keyword/group (finds tools outside a reduced MCP profile).",
            json!({"query": s, "group": s, "limit": i}), json!([])),
        tool_obj("skills_list", "List available skills (SKILL.md instruction packs)."),
        tool_obj_full("skill_read", "Read one skill's instructions (SKILL.md).",
            json!({"name": s}), json!(["name"])),
        tool_obj_full("web_fetch", "Fetch an http(s) URL via curl (or native http). Headers-only mode available.",
            json!({"url": s, "method": s, "body": s, "headers": o, "timeout_sec": i, "max_bytes": i, "headers_only": b}), json!(["url"])),
        tool_obj_full("open_url", "Open a URL in the host browser/opener. Admin only.",
            json!({"url": s}), json!(["url"])),
        tool_obj_full("dns_lookup", "Resolve a hostname/IP (OSINT basic).",
            json!({"host": s}), json!(["host"])),
        tool_obj_full("whois_lookup", "WHOIS lookup for a domain/IP (port 43, one referral hop).",
            json!({"target": s}), json!(["target"])),
        tool_obj_full("ssl_cert_info", "TLS certificate summary via openssl s_client.",
            json!({"host": s}), json!(["host"])),
        tool_obj_full("video_probe", "ffprobe a media file (JSON format/streams).",
            json!({"path": s, "input": s}), json!(["path"])),
        tool_obj_full("video_thumbnail", "Extract a thumbnail frame with ffmpeg. Admin only.",
            json!({"path": s, "input": s, "output": s, "at_sec": {"type": "number"}}), json!(["output"])),
        tool_obj_full("media_convert", "Convert media with ffmpeg (extra_args passthrough). Admin only.",
            json!({"path": s, "input": s, "output": s, "extra_args": {"type": "array", "items": s}, "timeout_sec": i}), json!(["output"])),
        tool_obj_full("telegram_send", "Send a Telegram message via bot token in config (confirm:true required).",
            json!({"message": s, "text": s, "parse_mode": s, "confirm": b}), json!(["message"])),
        tool_obj_full("mastodon_post", "Post to Mastodon via configured instance+token (confirm:true required).",
            json!({"message": s, "text": s, "visibility": s, "confirm": b}), json!(["message"])),
        tool_obj_full("agent_run", "Run an allowlisted agent CLI (claude/codex templates or argv with {prompt}). Admin only.",
            json!({"program": s, "prompt": s, "argv": {"type": "array", "items": s}, "path": s, "timeout_sec": i}), json!(["program", "prompt"])),
        tool_obj_full("file_read_range", "Read a byte range of a file (offset+max_bytes; pages through huge files).",
            json!({"path": s, "offset": i, "max_bytes": i}), json!(["path"])),
        tool_obj_full("json_query", "Extract a dotted path (a.b[0].c) from a JSON file or text.",
            json!({"path": s, "text": s, "query": s}), json!(["query"])),
        tool_obj_full("diff_files", "Line-based diff between two text files (-/+ lines).",
            json!({"path_a": s, "path_b": s}), json!(["path_a", "path_b"])),
        tool_obj("env_list", "List host environment variables (secret-looking values redacted)."),
        tool_obj_full("git_show", "git show (stat + diff) for a rev in a directory.",
            json!({"path": s, "rev": s}), json!([])),
        tool_obj_full("device_screenshot", "Save a screenshot via termux-screenshot (Termux:API) when installed. Admin only.",
            json!({"output": s, "path": s}), json!([])),
        tool_obj("chrome_snapshot", "Browser control - unavailable on Android/Termux host in bridge v3."),
        tool_obj("mac_see", "macOS desktop control - unavailable on Android/Termux host in bridge v3."),
    ]
    .into_iter()
    .chain(["chrome_launch","chrome_profiles","chrome_attach","chrome_tabs","chrome_activate","chrome_open","chrome_navigate","chrome_observe","chrome_fill_editor","chrome_wait_for","chrome_click","chrome_type","chrome_press","chrome_screenshot","chrome_evaluate","chrome_stop"]
        .iter().map(|n| tool_obj(n, "Browser control - unavailable on Android/Termux host in bridge v3.")))
    .chain(["mac_click","mac_type","mac_key","mac_scroll","mac_move","mac_drag","mac_apps","mac_windows","mac_app_launch","mac_app_focus","mac_app_quit","mac_element","mac_set","mac_menu","mac_menu_click","mac_spaces","mac_space_switch","mac_wait","mac_permissions"]
        .iter().map(|n| tool_obj(n, "macOS desktop control - unavailable on Android/Termux host in bridge v3.")))
    .chain(plugin_catalog().into_iter())
    .collect()
}
fn health_obj() -> Value {
    let bpid = fs::read_to_string(cfg_dir().join("bridge.pid")).ok()
        .and_then(|s| s.trim().parse::<i32>().ok());
    let audit_count = fs::read_to_string(cfg_dir().join("audit-v2.jsonl"))
        .map(|t| t.lines().count()).unwrap_or(0);
    json!({"ok": true, "mode": "local-rewrite-rust", "device": "localhost", "version": VERSION,
           "uptime_sec": START.get().map(|t| t.elapsed().as_secs()).unwrap_or(0),
           "pending_approvals": 0, "bridge_pid": bpid, "port": cfg().port,
           "audit_count": audit_count, "tools_count": catalog_snapshot().len(),
           "plugins_loaded": plugin_count(), "plugins_enabled": cfg().plugins_enabled})
}
fn prompt_text() -> String {
    let mut s = format!("Arena Bridge v{} — a tiny, fast HTTP/MCP bridge that lets an AI agent operate THIS host: files, shell, background processes, settings, plugins, and ADB where the host provides it.\n\n", VERSION);
    s.push_str(r#"You are an agent connected to this bridge. Work through it; do not guess the host.

DISCOVERY (do this first, every new session)
1. GET /health            (no auth)  -> version, uptime, pid, audit count.
2. GET /tools             (auth)     -> the catalog: every tool name, description, input schema.
3. GET /prompt            (auth)     -> this text.
Call GET /config or the config_get tool for effective settings (tokens are never returned).

AUTH AND SCOPES
- Send the token ONLY as:  Authorization: Bearer <token>   (never in the URL/query/body/logs).
- Admin token: everything. Read-only token: tools whose scope is "read" only;
  write/exec tools return 403 for it — that is expected, do not retry as read.
- Never print, echo, store or transmit a raw token. Audit logs are redacted; keep them that way.

HOW TO CALL TOOLS
- POST /call   {"tool": "<name>", "args": {...}}        -> {"ok":true,"tool":...,"result":{...}}
- POST /exec   {"command": "...", "cwd": "...", "timeout_sec": 60}   (admin shortcut for bash)
- POST /mcp    JSON-RPC 2.0: initialize / ping / tools/list / tools/call
- Files:  GET /files?path=... (Range supported) · PUT /files?path=... · DELETE /files?path=... (moves to trash, reversible)
- Use the exact argument names from the /tools schemas. Extra args are usually ignored.

WORKING PATTERNS THAT MATTER
- Long commands: prefer start_process, then poll read_process_output (cursor-based;
  pass the previous output back / use tail_lines+timeout_sec). Do not start a huge
  blocking bash call and then abandon it; check list_processes first.
- Outputs are capped (tool_output_cap_chars; look for truncated flags). Read less,
  more precisely: read_file offset/limit, file_tail, search_files with glob+max_results.
- After every write_file/file_put, verify: read_file back, file_stat, or hash_file (sha256).
- Before assuming a program exists, check tool_which / doctor. Prefer doctor at session start.
- Prefer native tools over bash for file ops (read_file/write_file/edit_file/search_files).
- Native coding workflow: glob_files to find files, git_status/git_diff before editing,
  apply_patch for unified diffs, todo_write/todo_read to track multi-step work.
  Before unfamiliar work, skills_list + skill_read. Web/OSINT/media/social connectors
  (web_fetch, dns_lookup, whois_lookup, ssl_cert_info, video_*/media_convert,
  telegram_send/mastodon_post with confirm:true, agent_run for allowlisted agent CLIs)
  report honest not-configured/unavailable states — never invent results.
  catalog_search finds tools outside a reduced MCP profile (GET /tools?profile=core).
  More native tools: file_read_range (byte ranges through huge files), json_query
  (dotted paths in JSON), diff_files (line diff between two files), env_list
  (redacted environment), git_show, device_screenshot (Termux:API screenshot
  when installed). web_fetch supports method/body/headers (curl path).
  MCP resources: arena-bridge://prompt, arena-bridge://config (redacted),
  arena-bridge://catalogue. tools/list carries per-tool annotations
  (readOnlyHint/destructiveHint/openWorldHint) — respect them.

SAFETY — HARD RULES (the bridge enforces several; never try to circumvent them)
- No su / sudo / root / reboot / fastboot. No writes to /system, /vendor, /proc, /sys, /dev.
  CPU governor/thermal writes are locked by the OS — do not attempt workarounds.
- Credential paths (.ssh keys, token files, *_token*, config hashes) are blocked (403). Respect that.
- delete_path never deletes permanently: it moves to trash. Confirm destructive intent first.
- Writes are confined to allowed_write_roots when configured; a 403 there means "ask, don't bypass".
- plugins/tools you do not understand: read their description + plugins_list first; plugin
  manifests in the plugins dir are operator-installed code — treat unknown plugins as untrusted.

HOST HONESTY
- Some catalog tools are host-specific stubs (e.g. mac_* / chrome_* on Android/Termux) and
  return 501 "unavailable on this host". Report that honestly; never invent a result.
- sysinfo / doctor / port_list / process_list tell you what this host actually is.

ERRORS: 401 bad/missing token · 403 scope/policy/path · 404 unknown tool or path ·
413 too large · 429 rate/session limit · 501 tool unavailable on this host ·
502 plugin failed · 504 plugin timeout. Fix the cause; do not blindly retry.

SETTINGS: config_get shows effective settings. config_set (admin) writes the config file
and reports restart_required — say so plainly instead of claiming it already applied.
plugin_reload rescans the plugins directory live.

EXAMPLES
  curl -s $BRIDGE/health
  curl -s -H "Authorization: Bearer $TOKEN" $BRIDGE/tools | head -c 2000
  curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
    -d '{"tool":"bash","args":{"command":"uname -a && df -h | head -3"}}' $BRIDGE/call
  curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
    -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' $BRIDGE/mcp

Minimal Python client:
  import json, urllib.request
  def call(tool, args, base, tok):
      body = json.dumps({"tool": tool, "args": args}).encode()
      r = urllib.request.Request(base + "/call", data=body, method="POST",
          headers={"Authorization": f"Bearer {tok}", "Content-Type": "application/json"})
      return json.loads(urllib.request.urlopen(r, timeout=120).read())
"#);
    s
}

// ---------------- HTTP ----------------
fn header_get(req: &Request, name: &str) -> Option<String> {
    req.headers().iter()
        .find(|h| format!("{}", h.field).eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().to_string())
}
fn respond_json(req: Request, status: u16, obj: &Value) {
    let body = serde_json::to_string(obj).unwrap_or_else(|_| "{}".into());
    let code = StatusCode(status);
    let mut resp = Response::from_string(body).with_status_code(code)
        .with_header(Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]).unwrap());
    if let Some(c) = CONFIG.get() {
        if !c.cors_origin.is_empty() {
            if let Ok(h) = Header::from_bytes(&b"Access-Control-Allow-Origin"[..], c.cors_origin.as_bytes()) {
                resp = resp.with_header(h);
            }
        }
    }
    let _ = req.respond(resp);
}
fn respond_err(req: Request, status: u16, msg: &str) {
    respond_json(req, status, &json!({"ok": false, "error": msg.chars().take(1000).collect::<String>()}));
}
struct FileSlice { file: File, remaining: u64 }
impl Read for FileSlice {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 { return Ok(0); }
        let want = std::cmp::min(buf.len() as u64, self.remaining) as usize;
        let n = self.file.read(&mut buf[..want])?;
        self.remaining -= n as u64;
        Ok(n)
    }
}
fn handle(mut req: Request) {
    let method = format!("{}", req.method());
    let url = req.url().to_string();
    let (route, query) = match url.split_once('?') {
        Some((r, q)) => (r.to_string(), q.to_string()),
        None => (url.clone(), String::new()),
    };
    let ip = req.remote_addr().map(|a| a.ip().to_string()).unwrap_or_else(|| "unknown".into());
    if route == "/health" && (method == "GET" || method == "HEAD") {
        if method == "HEAD" {
            let resp = Response::from_data(Vec::<u8>::new()).with_header(
                Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]).unwrap());
            let _ = req.respond(resp);
        } else {
            respond_json(req, 200, &health_obj());
        }
        return;
    }
    if !check_rate(&ip) { return respond_err(req, 429, "rate limit exceeded"); }
    let auth_hdr = header_get(&req, "Authorization").unwrap_or_default();
    let scope = match auth_scope(&auth_hdr) {
        Some(s) => s,
        None => return respond_err(req, 401, "unauthorized: valid Bearer token required"),
    };
    let t0 = Instant::now();
    let ms = |t0: Instant| t0.elapsed().as_secs_f64() * 1000.0;
    match (method.as_str(), route.as_str()) {
        ("GET", "/") => respond_json(req, 200, &json!({"ok": true, "name": "arena-bridge-rust",
            "version": VERSION, "endpoints": ["/health", "/tools", "/prompt", "/config", "/call", "/exec", "/files", "/mcp"]})),
        ("GET", "/tools") => {
            let qs = parse_query(&query);
            let profile = qs.get("profile").cloned().unwrap_or_default();
            let groups: Vec<String> = qs.get("groups")
                .map(|g| g.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
                .unwrap_or_default();
            respond_json(req, 200, &json!({"version": VERSION, "profile": profile,
                                            "tools": catalog_filtered(&profile, &groups)}))
        }
        ("GET", "/prompt") => {
            let resp = Response::from_string(prompt_text())
                .with_header(Header::from_bytes(&b"Content-Type"[..], &b"text/plain; charset=utf-8"[..]).unwrap());
            let _ = req.respond(resp);
        }
        ("GET", "/config") => match t_config_get(&json!({})) {
            Ok(res) => respond_json(req, 200, &json!({"ok": true, "result": res})),
            Err(e) => respond_err(req, e.status, &e.msg),
        },
        ("POST", "/config") => {
            if scope != "admin" { return respond_err(req, 403, "POST /config requires admin scope"); }
            let body = match read_body(&mut req, cfg().max_call_mb) {
                Ok(b) => b, Err(e) => return respond_err(req, e.status, &e.msg),
            };
            let parsed: Value = match serde_json::from_slice(&body) {
                Ok(v) => v, Err(e) => return respond_err(req, 400, &format!("invalid JSON: {}", e)),
            };
            match t_config_set(&json!({"settings": parsed})) {
                Ok(res) => respond_json(req, 200, &json!({"ok": true, "result": res})),
                Err(e) => respond_err(req, e.status, &e.msg),
            }
        }
        ("GET", "/approvals") => respond_json(req, 200, &json!({"approvals": []})),
        ("GET", "/files") => {
            let qs = parse_query(&query);
            let p = match check_read_path(qs.get("path").map(|s| s.as_str()).unwrap_or("")) {
                Ok(p) => p, Err(e) => return respond_err(req, e.status, &e.msg),
            };
            if !p.is_file() { return respond_err(req, 404, "not a file"); }
            respond_file(req, &p);
        }
        ("PUT", "/files") => {
            if scope != "admin" { return respond_err(req, 403, "PUT /files requires admin scope"); }
            let qs = parse_query(&query);
            let p = match check_write_path(qs.get("path").map(|s| s.as_str()).unwrap_or("")) {
                Ok(p) => p, Err(e) => return respond_err(req, e.status, &e.msg),
            };
            if header_get(&req, "Transfer-Encoding").map(|v| v.to_lowercase()).unwrap_or_default() == "chunked" {
                return respond_err(req, 411, "chunked uploads not supported; send Content-Length");
            }
            let n: u64 = header_get(&req, "Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
            if n > cfg().max_upload_mb * 1024 * 1024 { return respond_err(req, 413, "upload too large"); }
            if let Some(parent) = p.parent() { let _ = fs::create_dir_all(parent); }
            let tmp = p.with_extension("part-tmp");
            let reader = req.as_reader();
            let mut out = match File::create(&tmp) { Ok(f) => f, Err(e) => return respond_err(req, 500, &e.to_string()) };
            let mut got: u64 = 0; let mut buf = vec![0u8; 1024 * 1024];
            let mut read_err: Option<String> = None;
            while got < n {
                let want = std::cmp::min(buf.len() as u64, n - got) as usize;
                match reader.read(&mut buf[..want]) {
                    Ok(0) => break,
                    Ok(k) => {
                        if let Err(e) = out.write_all(&buf[..k]) { read_err = Some(e.to_string()); break; }
                        got += k as u64;
                    }
                    Err(e) => { read_err = Some(e.to_string()); break; }
                }
            }
            drop(out);
            if let Some(e) = read_err { let _ = fs::remove_file(&tmp); return respond_err(req, 500, &e); }
            if fs::rename(&tmp, &p).is_err() { let _ = fs::remove_file(&tmp); return respond_err(req, 500, "rename failed"); }
            audit("file_put", &json!({"path": p.display().to_string(), "bytes": got}), true, ms(t0), None);
            respond_json(req, 200, &json!({"ok": true, "path": p.display().to_string(), "bytes": got}));
        }
        ("DELETE", "/files") => {
            if scope != "admin" { return respond_err(req, 403, "DELETE /files requires admin scope"); }
            let qs = parse_query(&query);
            let pth = qs.get("path").map(|s| s.as_str()).unwrap_or("").to_string();
            match (|| -> TResult<PathBuf> {
                let ap = check_write_path(&pth)?;
                if !ap.exists() { return err(404, "not found"); }
                move_to_trash(&ap)
            })() {
                Ok(dest) => {
                    audit("delete_path", &json!({"path": pth, "trashed_to": dest.display().to_string()}), true, ms(t0), None);
                    respond_json(req, 200, &json!({"ok": true, "path": pth, "trashed_to": dest.display().to_string()}))
                }
                Err(e) => respond_err(req, e.status, &e.msg),
            }
        }
        ("GET", "/mcp") => respond_err(req, 405, "MCP streamable HTTP is POST-only on this bridge (no SSE stream)"),
        ("POST", "/call") | ("POST", "/exec") | ("POST", "/mcp") => {
            let route2 = route.clone();
            let body = match read_body(&mut req, cfg().max_call_mb) {
                Ok(b) => b, Err(e) => return respond_err(req, e.status, &e.msg),
            };
            let parsed: Value = match serde_json::from_slice(&body) {
                Ok(v) => v, Err(e) => return respond_err(req, 400, &format!("invalid JSON: {}", e)),
            };
            match route2.as_str() {
                "/mcp" => {
                    let qs = parse_query(&query);
                    let profile = qs.get("profile").cloned().unwrap_or_default();
                    let groups: Vec<String> = qs.get("groups")
                        .map(|g| g.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
                        .unwrap_or_default();
                    handle_mcp(req, parsed, &scope, &profile, &groups)
                }
                "/exec" => {
                    if scope != "admin" { return respond_err(req, 403, "exec requires admin scope"); }
                    match t_bash(&parsed) {
                        Ok(res) => {
                            audit("exec", &json!({"command": parsed.get("command"), "cwd": parsed.get("cwd")}), true, ms(t0), None);
                            respond_json(req, 200, &json!({"ok": true, "result": res}))
                        }
                        Err(e) => respond_err(req, e.status, &e.msg),
                    }
                }
                _ => {
                    let tool = parsed.get("tool").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let args = parsed.get("args").cloned().unwrap_or_else(|| json!({}));
                    if !args.is_object() { return respond_err(req, 400, "args must be an object"); }
                    match dispatch(&tool, &args, &scope) {
                        Ok(res) => {
                            audit(&tool, &args, true, ms(t0), None);
                            respond_json(req, 200, &json!({"ok": true, "tool": tool, "result": res}))
                        }
                        Err(e) => {
                            audit(&tool, &args, false, ms(t0), Some(e.msg.clone()));
                            respond_err(req, e.status, &e.msg)
                        }
                    }
                }
            }
        }
        _ => respond_err(req, 404, "unknown route"),
    }
}
fn parse_query(q: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for part in q.split('&') {
        if part.is_empty() { continue; }
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        m.insert(url_decode(k), url_decode(v));
    }
    m
}
fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes(); let mut out: Vec<u8> = Vec::new(); let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' { out.push(b' '); i += 1; }
        else if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) { out.push(v); i += 3; } else { out.push(bytes[i]); i += 1; }
        } else { out.push(bytes[i]); i += 1; }
    }
    String::from_utf8_lossy(&out).to_string()
}
fn read_body(req: &mut Request, max_mb: u64) -> TResult<Vec<u8>> {
    let n: u64 = header_get(req, "Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if n > max_mb * 1024 * 1024 { return err(413, "request body too large"); }
    let mut buf = Vec::new();
    req.as_reader().take(n).read_to_end(&mut buf).map_err(|e| ApiError::new(500, e.to_string()))?;
    Ok(buf)
}
fn respond_file(req: Request, path: &Path) {
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let (mut start, mut end, mut status) = (0u64, size.saturating_sub(1), 200u16);
    if let Some(rng) = header_get(&req, "Range") {
        if let Some(spec) = rng.strip_prefix("bytes=") {
            let (a, b) = spec.split_once('-').unwrap_or((spec, ""));
            if !a.is_empty() { start = a.parse().unwrap_or(0); }
            if !b.is_empty() { end = b.parse().unwrap_or(end); }
            if end >= size { end = size.saturating_sub(1); }
            status = 206;
        }
    }
    let length = if size == 0 { 0 } else { end + 1 - start.min(end + 1) };
    let mut file = match File::open(path) { Ok(f) => f, Err(_) => return respond_err(req, 500, "open failed") };
    if file.seek(SeekFrom::Start(start)).is_err() { return respond_err(req, 500, "seek failed"); }
    let slice = FileSlice { file, remaining: length };
    let mut headers = vec![
        Header::from_bytes(&b"Content-Type"[..], &b"application/octet-stream"[..]).unwrap(),
        Header::from_bytes(&b"Accept-Ranges"[..], &b"bytes"[..]).unwrap(),
        Header::from_bytes(&b"Content-Disposition"[..], &b"attachment"[..]).unwrap(),
    ];
    if status == 206 {
        headers.push(Header::from_bytes(&b"Content-Range"[..],
            format!("bytes {}-{}/{}", start, end, size).as_bytes()).unwrap());
    }
    let resp = Response::new(StatusCode(status), headers, Box::new(slice) as Box<dyn Read + Send>, Some(length as usize), None);
    let _ = req.respond(resp);
}
fn handle_mcp(req: Request, body: Value, scope: &str, profile: &str, groups: &[String]) {
    let method = body.get("method").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let mid = body.get("id").cloned().unwrap_or(Value::Null);
    let params = body.get("params").cloned().unwrap_or_else(|| json!({}));
    if method.starts_with("notifications/") {
        let resp = Response::from_data(Vec::<u8>::new()).with_status_code(StatusCode(202));
        let _ = req.respond(resp); return;
    }
    let reply = |req: Request, result: Value| {
        respond_json(req, 200, &json!({"jsonrpc": "2.0", "id": mid, "result": result}));
    };
    match method.as_str() {
        "initialize" => {
            let pv = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("2025-03-26");
            reply(req, json!({"protocolVersion": pv, "capabilities": {"tools": {}, "resources": {}},
                              "serverInfo": {"name": "arena-bridge-rust", "version": VERSION},
                              "instructions": prompt_text()}))
        }
        "ping" => reply(req, json!({})),
        "prompts/list" => reply(req, json!({"prompts": []})),
        "resources/list" => reply(req, json!({"resources": mcp_resources_list()})),
        "resources/read" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("").to_string();
            match mcp_resource_contents(&uri) {
                Some(contents) => reply(req, json!({"contents": contents})),
                None => respond_json(req, 200, &json!({"jsonrpc": "2.0", "id": mid,
                    "error": {"code": -32602, "message": format!("unknown resource: {}", uri)}})),
            }
        }
        "resources/templates/list" => reply(req, json!({"resourceTemplates": []})),
        "logging/setLevel" => reply(req, json!({})),
        "tools/list" => {
            let p2 = params.get("profile").and_then(|v| v.as_str()).unwrap_or(profile);
            let g2: Vec<String> = params.get("groups").and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_else(|| groups.to_vec());
            let mut tools = catalog_filtered(p2, &g2);
            for t in tools.iter_mut() {
                let nm = tool_name_of(t);
                if let Some(o) = t.as_object_mut() { o.insert("annotations".to_string(), tool_annotations(&nm)); }
            }
            reply(req, json!({"tools": tools}))
        }
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match dispatch(&name, &args, scope) {
                Ok(res) => reply(req, json!({"content": [{"type": "text",
                    "text": serde_json::to_string(&res).unwrap_or_default()}], "isError": false})),
                Err(e) => reply(req, json!({"content": [{"type": "text", "text": e.msg}], "isError": true})),
            }
        }
        _ => respond_json(req, 200, &json!({"jsonrpc": "2.0", "id": mid,
            "error": {"code": -32601, "message": format!("method not found: {}", method)}})),
    }
}

// ---------------- main ----------------
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut cfg_path = home_dir().join(".arena-bridge-v2").join("config.json");
    let mut host_override: Option<String> = None;
    let mut port_override: u16 = 0;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => { i += 1; if i < args.len() { cfg_path = PathBuf::from(&args[i]); } }
            "--host" => { i += 1; if i < args.len() { host_override = Some(args[i].clone()); } }
            "--port" => { i += 1; if i < args.len() { port_override = args[i].parse().unwrap_or(0); } }
            "--hash-token" => {
                i += 1;
                if i < args.len() { println!("{}", sha_hex(&args[i])); }
                return;
            }
            "--make-readonly-token" => { std::process::exit(make_readonly_token(&cfg_path)); }
            _ => {}
        }
        i += 1;
    }
    let _ = START.set(Instant::now());
    let config = load_config(&cfg_path, host_override.as_deref(), port_override);
    let host = config.host.clone(); let port = config.port;
    let _ = CONFIG.set(config);
    let _ = CFG_PATH.set(cfg_path.clone());
    // audit writer thread
    let (tx, rx) = mpsc::channel::<String>();
    let _ = AUDIT_TX.set(tx);
    std::thread::spawn(move || audit_writer(rx));
    let cdir = cfg_dir();
    let _ = fs::create_dir_all(&cdir);
    if cfg().raw.get("write_pidfile").and_then(|v| v.as_bool()).unwrap_or(true) {
        let _ = fs::write(cdir.join("bridge.pid"), format!("{}", std::process::id()));
    }
    let state = json!({"pid": std::process::id(), "port": port, "host": host, "version": VERSION,
                       "started": chrono_like_ts()});
    let _ = fs::write(cdir.join("state.json"), serde_json::to_string_pretty(&state).unwrap());
    audit("server_start", &json!({"port": port, "host": host}), true, 0.0, None);
    if cfg().plugins_enabled { let _ = load_plugins(); }
    let server = match Server::http((host.as_str(), port)) {
        Ok(s) => s,
        Err(e) => { eprintln!("{}", json!({"event":"listen_failed","error":e.to_string()})); std::process::exit(1); }
    };
    println!("{}", json!({"event":"started","version":VERSION,"host":host,"port":port,"pid":std::process::id()}));
    for request in server.incoming_requests() {
        std::thread::spawn(move || handle(request));
    }
}
