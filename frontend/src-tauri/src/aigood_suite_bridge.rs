//! Local, opt-in handoff. Never export the settings store, DB path or model cache.
use crate::{
    audio::recording_commands,
    database::repositories::{meeting::MeetingsRepository, summary::SummaryProcessesRepository},
    diarization,
    state::AppState,
};
use chrono::{DateTime, SecondsFormat, Utc};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use std::{
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use url::Url;
use uuid::Uuid;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BRO_ID: &str = "com.blackielf.codex-account-manager-next";
const DEFAULT_PROMPT: &str = "请基于本次会议完整转写与纪要提炼可执行行动清单，并按需整理交付文档。";
static STATUS_WRITER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn suite_dir() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("AIGOOD_SUITE_DIR") {
        return Ok(path.into());
    }
    dirs::home_dir()
        .map(|home| home.join("Library/Application Support/AiGoodSuite"))
        .ok_or_else(|| "无法定位 AiGoodSuite 数据目录。".into())
}

// Pin each directory before opening the next. A swapped symlink must never redirect a write.
#[cfg(unix)]
pub(crate) fn open_dir(path: &Path, create: bool) -> io::Result<std::os::fd::OwnedFd> {
    use rustix::fs::{mkdirat, open, openat, Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut fd = open("/", flags, Mode::empty())?;
    if !path.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Only resolve the two system aliases for the descriptor walk. Swift compares
    // the original environment path byte for byte with the handoff URL.
    #[cfg(target_os = "macos")]
    if path.starts_with("/tmp") || path.starts_with("/var") {
        fd = openat(&fd, "private", flags, Mode::empty())?;
    }
    for part in path.components().skip(1) {
        let Component::Normal(name) = part else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        fd = match openat(&fd, name, flags, Mode::empty()) {
            Err(rustix::io::Errno::NOENT) if create => {
                match mkdirat(&fd, name, Mode::RWXU) {
                    Ok(()) | Err(rustix::io::Errno::EXIST) => (),
                    Err(e) => return Err(e.into()),
                }
                openat(&fd, name, flags, Mode::empty())?
            }
            other => other?,
        };
    }
    Ok(fd)
}

fn directory(base: &Path, components: &[&str]) -> io::Result<PathBuf> {
    if !base.is_absolute()
        || base.file_name().is_none()
        || base.components().any(|c| c == Component::ParentDir)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "联动目录路径无效",
        ));
    }
    let mut dir = base.to_path_buf();
    for part in components {
        if !safe_component(part) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "交接目录名称无效",
            ));
        }
        dir.push(part);
    }
    #[cfg(unix)]
    open_dir(&dir, true)?;
    #[cfg(not(unix))]
    {
        fs::create_dir_all(&dir)?;
        if dir.ancestors().any(Path::is_symlink) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    Ok(dir)
}

fn safe_component(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "拒绝写入链接或特殊文件",
        ));
    }
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let tmp = format!(".tmp.{}.{}", std::process::id(), Uuid::new_v4().simple());
    #[cfg(unix)]
    {
        use rustix::fs::{openat, renameat, unlinkat, AtFlags, Mode, OFlags};
        let dir = open_dir(parent, false)?;
        let target = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let mut file = fs::File::from(openat(
            &dir,
            tmp.as_str(),
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?);
        let result = file
            .write_all(bytes)
            .and_then(|_| file.sync_all())
            .and_then(|_| renameat(&dir, tmp.as_str(), &dir, target).map_err(io::Error::from));
        if result.is_err() {
            let _ = unlinkat(&dir, tmp.as_str(), AtFlags::empty());
        }
        result?;
    }
    #[cfg(not(unix))]
    {
        let mut file = tempfile::Builder::new().prefix(&tmp).tempfile_in(parent)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
    }
    Ok(())
}

fn write_json(path: &Path, value: &Value) -> io::Result<()> {
    atomic_write(path, &serde_json::to_vec_pretty(value)?)
}

// Apply the same filter to all free text, including titles, names and the user prompt.
fn redact(text: &str) -> String {
    static SECRETS: Lazy<Vec<Regex>> = Lazy::new(|| {
        [
        r"(?is)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z)",
        r#"(?im)(?:(?-u:\b)(?:authorization|(?:set-)?cookie|(?:x[-_])?api[-_ ]?key|(?:access|refresh|id|oauth|auth|session)[-_ ]?token|token|password|passwd|secret|client[-_ ]?secret|sessionid)(?-u:\b)|密钥|令牌|密码|口令)["']?\s*(?:[:=：]|是|为|%3[dD]|\s)\s*[^\r\n]*"#,
        r"(?i)\b(?:bearer|basic)\s+\S+|(?:https?|ftp)://[^/\s]*@\S+",
        r"(?i)[\w.!#$%&'*+/=?^_\x60{|}~-]+@[\w.-]+",
        r"(?i)(?:sk[-_]|gh[pousr]_|github_pat_|xox[baprs]-|AKIA|AIza|ya29\.|eyJ|glpat-|t-[a-z0-9]{6}|u-[a-z0-9]{6})[a-z0-9_.+/=-]{5,}",
        r"[A-Za-z0-9_+/=-]{32,}",
    ].into_iter().map(|s| Regex::new(s).expect("redaction pattern")).collect()
    });
    SECRETS.iter().fold(text.replace('\0', ""), |s, re| {
        re.replace_all(&s, "[已隐藏]").into_owned()
    })
}

fn safe_meeting_id(id: &str) -> bool {
    !id.trim().is_empty()
        && id.len() <= 120
        && id != "."
        && id != ".."
        && !id.contains(['/', '\\', '@', '\u{fffd}'])
        && !id.chars().any(char::is_control)
        && (id
            .strip_prefix("meeting-")
            .is_some_and(|s| Uuid::parse_str(s).is_ok())
            || Uuid::parse_str(id).is_ok()
            || redact(id) == id)
}

fn iso(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Secs, true)
}

async fn recent_meetings(pool: &SqlitePool) -> Result<Vec<Value>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT m.id, m.title, m.updated_at,
         EXISTS (SELECT 1 FROM transcripts t WHERE t.meeting_id=m.id AND trim(t.transcript)<>'') AS has_transcript,
         s.result FROM meetings m LEFT JOIN summary_processes s ON s.meeting_id=m.id
         ORDER BY julianday(m.updated_at) DESC, m.rowid DESC LIMIT 5"
    ).fetch_all(pool).await?;
    let mut recent = Vec::new();
    for row in rows {
        let id: &str = row.try_get("id")?;
        if !safe_meeting_id(id) {
            continue;
        }
        let result: Option<&str> = row.try_get("result")?;
        recent.push(json!({
            "id":id, "title":redact(row.try_get("title")?),
            "updatedAt":iso(row.try_get("updated_at")?),
            "hasTranscript":row.try_get::<bool, _>("has_transcript")?,
            "hasSummary":!crate::agent_handoff::extract_summary_markdown(result).is_empty(),
        }));
    }
    Ok(recent)
}

fn snapshot(recording: bool, recent: Vec<Value>) -> Value {
    // 3.x assigns the meeting ID only once the transcript is committed.
    json!({
        "schemaVersion":1, "app":"AiGoodMeeting", "version":VERSION, "bundleId":"com.meetily.ai",
        "updatedAt":iso(Utc::now()), "isRecording":recording, "activeMeetingId":null,
        "recentMeetings":recent,
    })
}

pub(crate) fn refresh<R: Runtime>(app: &AppHandle<R>) {
    let pool = app
        .try_state::<AppState>()
        .map(|state| state.db_manager.pool().clone());
    tauri::async_runtime::spawn(async move {
        let _writer = STATUS_WRITER.lock().await;
        let recent = match pool {
            Some(pool) => recent_meetings(&pool).await.unwrap_or_else(|_| {
                log::warn!("无法读取最近会议，联动仅显示录音状态");
                Vec::new()
            }),
            None => Vec::new(),
        };
        let value = snapshot(recording_commands::is_recording().await, recent);
        let result = tauri::async_runtime::spawn_blocking(move || {
            let base = suite_dir()?;
            directory(&base, &["status"])
                .and_then(|dir| write_json(&dir.join("aigoodmeeting-status.json"), &value))
                .map_err(|e| e.to_string())
        })
        .await;
        if !matches!(result, Ok(Ok(()))) {
            log::warn!("无法更新 AiGoodSuite 状态，录音与保存不受影响");
        }
    });
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(crate) enum Route {
    Open,
    Record,
    Meeting { id: String },
}

fn parse_route(raw: &str) -> Option<Route> {
    if raw.len() > 16_384 || raw.chars().any(char::is_control) {
        return None;
    }
    match raw {
        "aigoodmeeting://open" => Some(Route::Open),
        "aigoodmeeting://record/start" => Some(Route::Record),
        _ => {
            let encoded = raw.strip_prefix("aigoodmeeting://meeting?id=")?;
            if encoded.contains(['&', '#', '?'])
                || encoded.split('%').skip(1).any(|s| {
                    s.get(..2)
                        .is_none_or(|v| !v.bytes().all(|b| b.is_ascii_hexdigit()))
                })
            {
                return None;
            }
            let url = Url::parse(raw).ok()?;
            let id = url.query_pairs().next()?.1.into_owned();
            safe_meeting_id(&id).then_some(Route::Meeting { id })
        }
    }
}

fn link(base: &str, key: &str, value: &str) -> String {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair(key, value)
        .finish()
        .replace('+', "%20");
    format!("{base}?{query}")
}

// Keep the last navigation while WebKit is loading. The frontend subscribes before draining.
#[derive(Default)]
pub(crate) struct PendingRoute(Mutex<Option<Route>>);

pub(crate) fn receive<R: Runtime>(app: &AppHandle<R>, raw: &str) {
    let Some(route) = parse_route(raw) else {
        return;
    };
    crate::tray::focus_main_window(app);
    if let Ok(mut slot) = app.state::<PendingRoute>().0.lock() {
        *slot = Some(route);
    }
    let _ = app.emit("aigoodmeeting-link", ());
}

#[tauri::command]
pub(crate) fn take_aigoodmeeting_link(state: tauri::State<'_, PendingRoute>) -> Option<Route> {
    state.0.lock().ok()?.take()
}

struct MeetingContext {
    id: String,
    title: String,
    date: String,
    transcript: String,
    summary: String,
    actions: String,
}

async fn meeting_context(
    pool: &SqlitePool,
    data: &Path,
    id: &str,
) -> Result<MeetingContext, String> {
    if !safe_meeting_id(id) {
        return Err("会议编号无效。".into());
    }
    let meeting = MeetingsRepository::get_meeting(pool, id)
        .await
        .map_err(|_| "无法读取会议，请检查会议是否仍然存在。")?
        .ok_or("找不到这场会议。")?;
    let speakers = diarization::load_speaker_transcript(data, id)?;
    let raw = meeting
        .transcripts
        .iter()
        .filter_map(|segment| {
            let text = segment.text.trim();
            if text.is_empty() {
                return None;
            }
            let time = crate::agent_handoff::format_mmss(segment.audio_start_time);
            Some(if time.is_empty() {
                text.to_owned()
            } else {
                format!("[{time}] {text}")
            })
        })
        .collect::<Vec<_>>()
        .join("\n");
    let transcript = match speakers.as_ref() {
        Some(s) if !s.segments.is_empty() => {
            let corrected = diarization::summary_text(s);
            if raw.is_empty() {
                corrected
            } else {
                format!("{corrected}\n\n## 原始转写\n\n{raw}")
            }
        }
        _ => raw,
    };
    let process = SummaryProcessesRepository::get_summary_data(pool, id)
        .await
        .map_err(|_| "读取纪要失败，请稍后再试。")?;
    let result = process.as_ref().and_then(|p| p.result.as_deref());
    let mut summary = crate::agent_handoff::extract_summary_markdown(result);
    if transcript.is_empty() && summary.is_empty() {
        return Err("会议还没有转写或纪要，请等待保存完成。".into());
    }
    if let (Some(s), Some(value)) = (
        &speakers,
        result.and_then(|v| serde_json::from_str::<Value>(v).ok()),
    ) {
        if !summary.is_empty()
            && value["speaker_transcript_updated_at"].as_str() != Some(&s.updated_at)
        {
            summary.insert_str(0, "说话人已更新，发言归属请以校对稿为准。\n\n");
        }
    }
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action_items FROM transcripts WHERE meeting_id=? AND trim(action_items)<>'' ORDER BY audio_start_time, rowid"
    ).bind(id).fetch_all(pool).await.map_err(|_| "读取会议行动项失败。")?;
    Ok(MeetingContext {
        id: id.to_owned(),
        title: meeting.title,
        date: meeting.created_at,
        transcript,
        summary,
        actions: actions.join("\n"),
    })
}

fn write_packet(
    base: &Path,
    meeting: &MeetingContext,
    prompt: Option<&str>,
) -> Result<PathBuf, String> {
    if !safe_meeting_id(&meeting.id) {
        return Err("会议编号无效。".into());
    }
    let handoff_id = format!("handoff-{}", Uuid::new_v4());
    let dir = directory(base, &["handoff", "inbox", &handoff_id])
        .map_err(|_| "无法创建安全的交接目录，请检查联动目录与写入权限。")?;
    let context = dir.join("meeting-context.md");
    let manifest = dir.join("manifest.json");
    let latest = dir
        .parent()
        .and_then(Path::parent)
        .ok_or("交接目录无效。")?
        .join("latest.json");
    let title = redact(&meeting.title);
    let date = DateTime::parse_from_rfc3339(&meeting.date).map_err(|_| "会议日期无效。")?;
    let transcript = redact(&meeting.transcript);
    let summary = redact(&meeting.summary);
    let actions = redact(&meeting.actions);
    let markdown = format!(
        "# {title}\n\n会议时间 {}\n\n## 完整转写\n\n{}\n\n## 会议纪要\n\n{}\n\n## 行动项\n\n{}\n",
        iso(date.to_utc()),
        if transcript.is_empty() {
            "暂无转写"
        } else {
            &transcript
        },
        if summary.is_empty() {
            "尚未生成纪要"
        } else {
            &summary
        },
        if actions.is_empty() {
            "请从转写与纪要中核对行动项和负责人，未明确的事项标注待确认。"
        } else {
            &actions
        }
    );
    let value = json!({
        "schemaVersion":1, "handoffId":handoff_id, "sourceApp":"AiGoodMeeting",
        "sourceVersion":VERSION, "createdAt":iso(Utc::now()), "meetingId":meeting.id,
        "meetingTitle":title, "meetingDate":iso(date.to_utc()),
        "transcriptChars":transcript.chars().count(), "hasSummary":!summary.is_empty(),
        "contextMarkdownPath":context.to_str().ok_or("交接路径无法编码。")?,
        "suggestedPrompt":redact(prompt.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(DEFAULT_PROMPT)),
        "deepLinkBack":link("aigoodmeeting://meeting", "id", &meeting.id),
    });
    atomic_write(&context, markdown.as_bytes())
        .and_then(|()| write_json(&manifest, &value))
        .and_then(|()| write_json(&latest, &value))
        .map_err(|_| "无法写入交接包，请检查可用空间与目录权限。")?;
    Ok(manifest)
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LinkStatus {
    installed: bool,
    supports_handoff: bool,
    #[serde(skip)]
    app: Option<PathBuf>,
}

#[cfg(target_os = "macos")]
fn detect_bro() -> LinkStatus {
    use std::process::Command;
    let mut status = LinkStatus {
        installed: false,
        supports_handoff: false,
        app: None,
    };
    let candidates = [
        Some(PathBuf::from("/Applications/AiGoodBro.app")),
        dirs::home_dir().map(|p| p.join("Applications/AiGoodBro.app")),
    ];
    for app in candidates.into_iter().flatten() {
        let plist = app.join("Contents/Info.plist");
        if !plist.is_file() {
            continue;
        }
        let Ok(output) = Command::new("/usr/bin/plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(plist)
            .output()
        else {
            continue;
        };
        let Ok(info) = serde_json::from_slice::<Value>(&output.stdout) else {
            continue;
        };
        if info["CFBundleIdentifier"] != BRO_ID {
            continue;
        }
        status.installed = true;
        if info["CFBundleURLTypes"].as_array().is_some_and(|types| {
            types.iter().any(|ty| {
                ty["CFBundleURLSchemes"]
                    .as_array()
                    .is_some_and(|list| list.iter().any(|v| v == "aigoodbro-next"))
            })
        }) {
            status.supports_handoff = true;
            status.app = Some(app);
            break;
        }
    }
    status
}

#[cfg(not(target_os = "macos"))]
fn detect_bro() -> LinkStatus {
    LinkStatus {
        installed: false,
        supports_handoff: false,
        app: None,
    }
}

fn launch(status: &LinkStatus, url: &str) -> bool {
    let Some(app) = &status.app else {
        return false;
    };
    std::process::Command::new("/usr/bin/open")
        .arg("-a")
        .arg(app)
        .arg(url)
        .status()
        .is_ok_and(|s| s.success())
}

#[tauri::command]
pub(crate) async fn get_aigoodbro_link_status() -> Result<LinkStatus, String> {
    tauri::async_runtime::spawn_blocking(detect_bro)
        .await
        .map_err(|_| "无法检查 AiGoodBro。".into())
}

#[tauri::command]
pub(crate) async fn open_aigoodbro() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        if launch(&detect_bro(), "aigoodbro-next://open") {
            Ok(())
        } else {
            Err("请先安装或更新到支持联动的 AiGoodBro 4.0。".to_owned())
        }
    })
    .await
    .map_err(|_| "无法打开 AiGoodBro。")?
}

fn deliver(manifest: &Path, status: &LinkStatus) -> Result<Value, String> {
    let path = manifest.to_str().ok_or("交接路径无法编码。")?;
    let too_large = fs::metadata(manifest).is_ok_and(|m| m.len() > 256 * 1024)
        || fs::metadata(manifest.with_file_name("meeting-context.md"))
            .is_ok_and(|m| m.len() > 8 * 1024 * 1024);
    let launched = !too_large
        && launch(
            status,
            &link("aigoodbro-next://meeting-handoff", "manifest", path),
        );
    let message = if launched {
        "已请求打开 AiGoodBro，请在其中核对交接内容。"
    } else if too_large {
        "会议内容超过 AiGoodBro 的预览大小限制，完整交接包已保存在本机。"
    } else if !status.installed {
        "未安装 AiGoodBro，交接包已保存在本机。"
    } else {
        "无法打开联动页面，请检查 AiGoodBro 版本。交接包已保存在本机。"
    };
    Ok(
        json!({"launched":launched, "installed":status.installed, "message":message,
        "manifestPath":path, "directory":manifest.parent().ok_or("交接路径无效。")?}),
    )
}

#[tauri::command]
pub(crate) async fn handoff_meeting_to_aigoodbro<R: Runtime>(
    app: AppHandle<R>,
    meeting_id: String,
    custom_prompt: Option<String>,
) -> Result<Value, String> {
    let state = app.try_state::<AppState>().ok_or("请先完成应用初始化。")?;
    let data = app
        .path()
        .app_data_dir()
        .map_err(|_| "无法定位说话人校对稿。")?;
    let meeting = meeting_context(state.db_manager.pool(), &data, &meeting_id).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let manifest = write_packet(&suite_dir()?, &meeting, custom_prompt.as_deref())?;
        deliver(&manifest, &detect_bro())
    })
    .await
    .map_err(|_| "无法完成本地交接，请稍后再试。")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample() -> MeetingContext {
        MeetingContext {
            id: "meeting-123".into(),
            title: "内部周会 visitor@example.invalid".into(),
            date: "2026-12-22T19:00:00+08:00".into(),
            transcript: "周琪：周五验收\nCookie: session=never-share".into(),
            summary: "请复核\nAuthorization: Bearer confidential".into(),
            actions: "复核版本\n密码：不应输出".into(),
        }
    }

    #[test]
    fn only_supported_links_and_unambiguous_ids() {
        assert_eq!(parse_route("aigoodmeeting://open"), Some(Route::Open));
        assert_eq!(
            parse_route("aigoodmeeting://record/start"),
            Some(Route::Record)
        );
        for id in [
            "meeting-123",
            "会议 + 预览",
            "A&B",
            "meeting-52fda922-5299-4964-a64c-763e4150e53d",
        ] {
            assert_eq!(
                parse_route(&link("aigoodmeeting://meeting", "id", id)),
                Some(Route::Meeting { id: id.into() })
            );
        }
        for invalid in [
            "open?x",
            "open#x",
            "record/stop",
            "record/start?id=x",
            "meeting",
            "user@meeting?id=1",
            "meeting:8?id=1",
            "meeting?id=",
            "meeting?id=%00",
            "meeting?id=abc\nxyz",
            "meeting?id=%FF",
            "meeting?id=1&id=2",
            "meeting?id=..%2Fsecret",
            "meeting?id=x#hash",
            "meeting?id=x%2",
            "meeting?id=%5Ctmp",
        ] {
            assert!(
                parse_route(&format!("aigoodmeeting://{invalid}")).is_none(),
                "{invalid}"
            );
        }
        assert!(parse_route("https://meeting?id=x").is_none());
    }

    #[test]
    fn snapshot_has_only_recent_metadata_and_no_credentials() {
        let status = snapshot(true, vec![]);
        assert_eq!(status["schemaVersion"], 1);
        assert_eq!(status["version"], "4.0.0");
        assert_eq!(status["isRecording"], true);
        assert!(status["activeMeetingId"].is_null());
        assert_eq!(status["bundleId"], "com.meetily.ai");
        let input =
            "api_key=one\naccess_token: two\n密码是三\nBearer four\nabc@example.org\nCookie: five\n本次API_KEY=六\n刷新refresh_token为七";
        let clean = redact(input);
        for secret in ["one", "two", "三", "four", "@", "five", "六", "七"] {
            assert!(!clean.contains(secret));
        }
    }

    #[test]
    fn writes_are_atomic_private_and_do_not_leave_temporary_files() {
        let tmp = tempdir().unwrap();
        let dir = directory(tmp.path(), &["status"]).unwrap();
        let path = dir.join("aigoodmeeting-status.json");
        write_json(&path, &snapshot(false, vec![])).unwrap();
        std::thread::scope(|scope| {
            for recording in [false, true] {
                let dest = &path;
                scope.spawn(move || {
                    for _ in 0..8 {
                        write_json(dest, &snapshot(recording, vec![])).unwrap();
                        let status: Value =
                            serde_json::from_slice(&fs::read(dest).unwrap()).unwrap();
                        assert!(status["isRecording"].is_boolean());
                    }
                });
            }
        });
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    fn isolated_handoff_is_redacted_and_missing_bro_is_nonfatal() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("共享 + 测试");
        let manifest =
            write_packet(&root, &sample(), Some("核对\nclient_secret=no-export")).unwrap();
        assert!(manifest.starts_with(root.join("handoff/inbox")));
        let payload = fs::read(&manifest).unwrap();
        assert_eq!(payload, fs::read(root.join("handoff/latest.json")).unwrap());
        let data: Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(
            data["handoffId"],
            manifest
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
        );
        assert!(safe_component(data["handoffId"].as_str().unwrap()));
        assert_eq!(data["sourceVersion"], VERSION);
        assert_eq!(data["meetingDate"], "2026-12-22T11:00:00Z");
        assert_eq!(
            data["deepLinkBack"],
            "aigoodmeeting://meeting?id=meeting-123"
        );
        assert_eq!(data["hasSummary"], true);
        let context = fs::read_to_string(data["contextMarkdownPath"].as_str().unwrap()).unwrap();
        for field in ["周琪", "周五验收", "请复核", "复核版本"] {
            assert!(context.contains(field));
        }
        let combined = format!("{data} {context}");
        for forbidden in [
            "visitor@",
            "never-share",
            "confidential",
            "不应输出",
            "no-export",
        ] {
            assert!(!combined.contains(forbidden), "{forbidden}");
        }
        let result = deliver(
            &manifest,
            &LinkStatus {
                installed: false,
                supports_handoff: false,
                app: None,
            },
        )
        .unwrap();
        assert_eq!(result["launched"], false);
        assert!(result["message"].as_str().unwrap().contains("未安装"));
        assert_eq!(
            result["directory"],
            manifest.parent().unwrap().to_str().unwrap()
        );
        let url = link(
            "aigoodbro-next://meeting-handoff",
            "manifest",
            manifest.to_str().unwrap(),
        );
        assert!(url.contains("%2F") && url.contains("%20") && url.contains("%2B"));
        assert_eq!(
            Url::parse(&url).unwrap().query_pairs().next().unwrap().1,
            manifest.to_str().unwrap()
        );
    }

    #[test]
    fn rejects_path_traversal_and_symlinks_before_writing() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("suite");
        assert!(directory(Path::new("relative"), &[]).is_err());
        assert!(directory(&root.join("../other"), &[]).is_err());
        for name in ["..", ".", "/bad", "a/b", "a\\b", "x y", ""] {
            assert!(directory(&root, &[name]).is_err());
        }
        #[cfg(unix)]
        {
            let dest = tmp.path().join("other");
            fs::create_dir(&dest).unwrap();
            let root = directory(&root, &[]).unwrap();
            std::os::unix::fs::symlink(&dest, root.join("handoff")).unwrap();
            assert!(write_packet(&root, &sample(), None).is_err());
            assert!(directory(&root.join("handoff/child"), &[]).is_err());
            let file = root.join("status.json");
            std::os::unix::fs::symlink(dest.join("file"), &file).unwrap();
            assert!(atomic_write(&file, b"bad").is_err());
            assert_eq!(fs::read_dir(dest).unwrap().count(), 0);
        }
    }

    #[tokio::test]
    async fn migrated_database_produces_ordered_snapshot_and_corrected_transcript() {
        let tmp = tempdir().unwrap();
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        for n in 1..=6 {
            let date = format!("2026-12-0{n}T00:00:00Z");
            sqlx::query("INSERT INTO meetings(id,title,created_at,updated_at) VALUES (?,?,?,?)")
                .bind(format!("m{n}"))
                .bind("会议 member@example.invalid")
                .bind(&date)
                .bind(&date)
                .execute(&pool)
                .await
                .unwrap();
        }
        sqlx::raw_sql("INSERT INTO transcripts(id,meeting_id,transcript,timestamp,audio_start_time,action_items)
            VALUES ('t2','m6','原文第二句','00:03',3,'周五复核'),('t1','m6','原文第一句','00:01',1,NULL);
            INSERT INTO summary_processes(meeting_id,status,created_at,updated_at,result)
            VALUES ('m6','completed','2026-12-06T00:00:00Z','2026-12-06T00:00:00Z',
            '{\"markdown\":\"核对进度\",\"english_cache\":{\"source\":\"private-cache\"}}');")
            .execute(&pool).await.unwrap();
        let recent = recent_meetings(&pool).await.unwrap();
        assert_eq!(recent.len(), 5);
        assert_eq!(recent[0]["id"], "m6");
        assert_eq!(recent[4]["id"], "m2");
        assert_eq!(recent[0]["hasTranscript"], true);
        assert_eq!(recent[0]["hasSummary"], true);
        assert_eq!(recent[1]["hasTranscript"], false);
        let status = snapshot(false, recent);
        for forbidden in ["@", "原文", "核对进度", "private-cache", "周五复核"] {
            assert!(!status.to_string().contains(forbidden));
        }
        let data = tmp.path().canonicalize().unwrap();
        fs::create_dir(data.join("diarization")).unwrap();
        let speakers = json!({"schema_version":1,"model":"local","speakers":["speaker_1"],
            "names":{"speaker_1":"小林"},"warnings":[],"updated_at":"2026-12-07T00:00:00Z",
            "segments":[{"start":0.3,"end":3.5,"speaker":"speaker_1","text":"校对稿"}]});
        let speaker_file = data.join("diarization/m6.json");
        write_json(&speaker_file, &speakers).unwrap();
        let meeting = meeting_context(&pool, &data, "m6").await.unwrap();
        assert!(meeting.transcript.contains("小林: 校对稿"));
        assert!(
            meeting.transcript.find("第一句").unwrap() < meeting.transcript.find("第二句").unwrap()
        );
        assert!(meeting.summary.contains("核对进度") && !meeting.summary.contains("private-cache"));
        assert_eq!(meeting.actions, "周五复核");
        assert!(meeting_context(&pool, &data, "m1").await.is_err());
        assert!(meeting_context(&pool, &data, "missing").await.is_err());
        fs::write(speaker_file, b"invalid").unwrap();
        assert!(meeting_context(&pool, &data, "m6").await.is_err());
    }
}
