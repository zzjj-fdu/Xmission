//! Local, bounded diagnostics for the original product. No message or metadata fields.
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{atomic::{AtomicUsize, Ordering}, mpsc::{self, Receiver, SyncSender}, Arc, OnceLock},
    time::{Duration, Instant},
};
use uuid::Uuid;

const FILE_BYTES: u64 = 128 * 1024;
const FILE_COUNT: usize = 4;
const QUEUE_DEPTH: usize = 256;
const EXPORT_LIMIT: usize = 512;
static SINK: OnceLock<Diagnostics> = OnceLock::new();

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Window { Main, Widget, Bubble, Pet, Campus, Background, Other }

impl Window {
    pub(crate) fn from_label(label: &str) -> Self {
        match label {
            "main" => Self::Main,
            "widget" => Self::Widget,
            "bubble" => Self::Bubble,
            "pet" | "companion" | "companion-notice" | "companion-panel" | "companion-input" |
            "companion-toy" | "companion-coursework" => Self::Pet,
            "fudan-campus" | "fudan-login" | "original-fudan-login" => Self::Campus,
            label if label.starts_with("fudan-login-") => Self::Campus,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Module { Canvas, Sync, Pet, AiSetup, Schedule, Application }

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Step {
    Startup, Database, WindowCreation, FrontendRuntime, FrontendUnhandled,
    Login, LoginVerify, LoginCancel, Disconnect, SessionStatus, Catalog,
    CourseSync, Timetable, AssignmentList, AssignmentRead, AttachmentList,
    AttachmentDownload, AttachmentUpload, SubmissionPreview, Submit, Receipt, OpenOfficial,
    ReadConfig, SaveConfig, TestConnection, ListModels,
    RankToday, PlanWeek, SuggestSlot, SavePlan, RetireAutomaticSlots,
    SyncPull, SyncApply, PetStart, PetRender, PetReminder, FileDrop, AssignmentMatch, CancelSubmission,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ErrorCode {
    Interrupted, DatabaseUnavailable, WindowUnavailable, RenderFailed, UnhandledRejection,
    InvalidRequest, ValidationFailed, SessionUnavailable, AccessDenied, NetworkTimeout,
    ConnectionFailed, UpstreamRejected, UpstreamUnavailable, RateLimited, InvalidResponse,
    StorageFailed, SubmissionUncertain, OperationFailed,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome { Started, Ok, Error }

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Event {
    at: i64,
    window: Window,
    module: Module,
    step: Step,
    request_id: Uuid,
    elapsed_ms: u32,
    result: Outcome,
    error_code: Option<ErrorCode>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    schema: u8,
    product: &'static str,
    lost_events: usize,
    events: Vec<Event>,
}

enum Work { Record(Event), Recent(SyncSender<io::Result<Snapshot>>) }

struct Diagnostics {
    sender: SyncSender<Work>,
    lost: Arc<AtomicUsize>,
}
impl Diagnostics {
    fn start(folder: PathBuf) -> Self {
        let (sender, receiver) = mpsc::sync_channel(QUEUE_DEPTH);
        let lost = Arc::new(AtomicUsize::new(0));
        let worker_lost = lost.clone();
        // A failed thread start disconnects the channel. All producers remain non-blocking.
        let _ = std::thread::Builder::new().name("xmission-diagnostics".into())
            .spawn(move || worker(folder, receiver, worker_lost));
        Self { sender, lost }
    }
    fn try_record(&self, event: Event) {
        if self.sender.try_send(Work::Record(event)).is_err() {
            self.lost.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn recent(&self) -> io::Result<Snapshot> {
        let (send, receive) = mpsc::sync_channel(1);
        self.sender.try_send(Work::Recent(send)).map_err(|_| io::Error::other("busy"))?;
        receive.recv_timeout(Duration::from_secs(2)).map_err(|_| io::Error::other("busy"))?
    }
}
pub(crate) fn init(data_dir: &Path) {
    SINK.get_or_init(|| Diagnostics::start(data_dir.join("diagnostics")));
}
pub(crate) fn recent() -> Result<Snapshot, &'static str> {
    SINK.get().ok_or("运行诊断尚未就绪")?.recent()
        .map_err(|_| "暂时无法读取运行诊断，请稍后重试")
}
fn send(event: Event) {
    if let Some(sink) = SINK.get() { sink.try_record(event); }
}

#[must_use]
pub(crate) struct Span {
    window: Window,
    module: Module,
    step: Step,
    request_id: Uuid,
    started: Instant,
    closed: bool,
}
impl Span {
    fn new(window: Window, module: Module, step: Step) -> Self {
        Self { window, module, step, request_id: Uuid::new_v4(), started: Instant::now(), closed: false }
    }
    pub(crate) fn begin(window: Window, module: Module, step: Step) -> Self {
        let span = Self::new(window, module, step);
        let mut event = span.event(None);
        event.result = Outcome::Started;
        send(event);
        span
    }
    pub(crate) fn checkpoint(&self, step: Step, error: Option<ErrorCode>) {
        let mut event = self.event(error);
        event.step = step;
        send(event);
    }
    pub(crate) fn finish(mut self, error: Option<ErrorCode>) {
        self.closed = true;
        send(self.event(error));
    }
    pub(crate) fn measure<T, E>(self, result: Result<T, E>, error: ErrorCode) -> Result<T, E> {
        self.finish(result.is_err().then_some(error));
        result
    }
    fn event(&self, error: Option<ErrorCode>) -> Event {
        Event {
            at: Utc::now().timestamp_millis(), window: self.window, module: self.module, step: self.step,
            request_id: self.request_id, elapsed_ms: self.started.elapsed().as_millis().min(u32::MAX as u128) as u32,
            result: if error.is_some() { Outcome::Error } else { Outcome::Ok }, error_code: error,
        }
    }
}
impl Drop for Span {
    fn drop(&mut self) {
        if !self.closed { send(self.event(Some(ErrorCode::Interrupted))); }
    }
}

fn worker(folder: PathBuf, receiver: Receiver<Work>, lost: Arc<AtomicUsize>) {
    while let Ok(work) = receiver.recv() {
        match work {
            Work::Record(event) => {
                if append(&folder, &event).is_err() { lost.fetch_add(1, Ordering::Relaxed); }
            }
            Work::Recent(reply) => {
                let _ = reply.try_send(read(&folder, lost.load(Ordering::Relaxed)));
            }
        }
    }
}
fn log_path(folder: &Path, index: usize) -> PathBuf {
    folder.join(format!("events-{index}.jsonl"))
}
fn existing_size(path: &Path) -> io::Result<u64> {
    match fs::symlink_metadata(path) {
        Ok(data) if data.is_file() => Ok(data.len()),
        Ok(_) => Err(io::Error::other("invalid diagnostics file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}
fn remove_if_exists(path: PathBuf) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}
fn rotate(folder: &Path) -> io::Result<()> {
    remove_if_exists(log_path(folder, FILE_COUNT - 1))?;
    for index in (0..FILE_COUNT - 1).rev() {
        match fs::rename(log_path(folder, index), log_path(folder, index + 1)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
fn append(folder: &Path, event: &Event) -> io::Result<()> {
    let mut row = serde_json::to_vec(event)?;
    row.push(b'\n');
    fs::create_dir_all(folder)?;
    if !fs::symlink_metadata(folder)?.is_dir() { return Err(io::Error::other("invalid diagnostics directory")); }
    let active = log_path(folder, 0);
    if existing_size(&active)?.saturating_add(row.len() as u64) > FILE_BYTES { rotate(folder)?; }
    OpenOptions::new().create(true).append(true).open(active)?.write_all(&row)
}
fn read(folder: &Path, lost_events: usize) -> io::Result<Snapshot> {
    match fs::symlink_metadata(folder) {
        Ok(data) if !data.is_dir() => return Err(io::Error::other("invalid diagnostics directory")),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut events = VecDeque::with_capacity(EXPORT_LIMIT);
    for index in (0..FILE_COUNT).rev() {
        let path = log_path(folder, index);
        if existing_size(&path)? == 0 { continue; }
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for line in BufReader::new(file.take(FILE_BYTES)).split(b'\n') {
            let Ok(bytes) = line else { continue };
            let Ok(event) = serde_json::from_slice::<Event>(&bytes) else { continue };
            if event.request_id.get_version_num() != 4 || chrono::DateTime::from_timestamp_millis(event.at).is_none() { continue; }
            if events.len() == EXPORT_LIMIT { events.pop_front(); }
            events.push_back(event);
        }
    }
    Ok(Snapshot { schema: 1, product: "xmission-original", lost_events, events: events.into() })
}
#[cfg(test)]
mod tests;
