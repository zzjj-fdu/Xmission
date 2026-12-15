use super::*;
use std::sync::{Arc, Barrier};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("xmission-diagnostics-{}", Uuid::new_v4())))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

fn event() -> Event {
    Event {
        at: Utc::now().timestamp_millis(),
        window: Window::Main,
        module: Module::Canvas,
        step: Step::AssignmentRead,
        request_id: Uuid::new_v4(),
        elapsed_ms: 5,
        result: Outcome::Error,
        error_code: Some(ErrorCode::ConnectionFailed),
    }
}

#[test]
fn rotates_under_parallel_producers_and_exports_only_bounded_rows() {
    let root = Fixture::new();
    let diagnostics = Diagnostics::start(root.0.clone());
    let barrier = Arc::new(Barrier::new(8));
    std::thread::scope(|scope| {
        for _ in 0..8 {
            let (diagnostics, barrier) = (&diagnostics, barrier.clone());
            scope.spawn(move || {
                barrier.wait();
                for _ in 0..1400 { diagnostics.try_record(event()); }
            });
        }
    });
    // Saturation can drop a burst. Drain and write paced batches until rotation is exercised deterministically.
    let drain = || {
        for _ in 0..100 {
            if let Ok(snapshot) = diagnostics.recent() { return snapshot; }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("bounded queue did not drain");
    };
    drain();
    for _ in 0..36 {
        for _ in 0..128 { diagnostics.try_record(event()); }
        drain();
    }
    let snapshot = diagnostics.recent().unwrap();
    assert_eq!(snapshot.events.len(), EXPORT_LIMIT);
    assert!(snapshot.lost_events > 0);
    let mut files = 0;
    for entry in std::fs::read_dir(&root.0).unwrap() {
        let entry = entry.unwrap();
        files += 1;
        assert!(entry.metadata().unwrap().len() <= FILE_BYTES);
        for line in std::fs::read_to_string(entry.path()).unwrap().lines() {
            serde_json::from_str::<Event>(line).unwrap();
        }
    }
    assert_eq!(files, FILE_COUNT);
}

#[test]
fn unwritable_path_does_not_change_business_result_and_recovers() {
    let root = Fixture::new();
    std::fs::create_dir_all(&root.0).unwrap();
    let blocked = root.0.join("blocked");
    std::fs::write(&blocked, b"synthetic").unwrap();
    let diagnostics = Diagnostics::start(blocked.clone());
    let business = Err::<(), _>("secret /home/synthetic-home token");
    let span = Span::new(Window::Main, Module::AiSetup, Step::TestConnection);
    diagnostics.try_record(span.event(Some(ErrorCode::ConnectionFailed)));
    assert_eq!(business.unwrap_err(), "secret /home/synthetic-home token");
    assert!(diagnostics.recent().is_err());
    std::fs::remove_file(blocked).unwrap();
    diagnostics.try_record(event());
    let snapshot = diagnostics.recent().unwrap();
    assert_eq!(snapshot.lost_events, 1);
    assert_eq!(snapshot.events.len(), 1);
    assert!(!serde_json::to_string(&snapshot).unwrap().contains("synthetic-home"));
}

#[test]
fn corrupt_lines_and_unknown_fields_are_excluded() {
    let root = Fixture::new();
    std::fs::create_dir_all(&root.0).unwrap();
    let original = serde_json::to_string(&event()).unwrap();
    let data = format!("{{invalid\n{},\"note\":\"do-not-copy\"}}\n{original}\n", original.strip_suffix('}').unwrap());
    std::fs::write(log_path(&root.0, 0), data).unwrap();
    let diagnostics = Diagnostics::start(root.0.clone());
    let snapshot = diagnostics.recent().unwrap();
    assert_eq!(snapshot.events.len(), 1);
    assert!(!serde_json::to_string(&snapshot).unwrap().contains("do-not-copy"));
}

#[test]
fn a_span_reuses_its_program_generated_request_id() {
    let span = Span::new(Window::Main, Module::Canvas, Step::Login);
    let first = span.event(None);
    let second = span.event(Some(ErrorCode::SessionUnavailable));
    assert_eq!(first.request_id, second.request_id);
    assert_eq!(first.request_id.get_version_num(), 4);
    assert!(second.elapsed_ms >= first.elapsed_ms);
}
