//! A worker that hangs, crashes or lies must never block or fool the UI.
//!
//! Shell scripts play the hostile worker. Their standard output is the socket.
#![expect(
    clippy::unwrap_used,
    reason = "a panic in a test is a failure, and helpers fall outside clippy's test detection"
)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use defanged_ipc::{Dimensions, FailureCode, PageIndex, RenderRequest};
use defanged_supervisor::{Limits, Problem, Session, Update};

const LIMIT: Duration = Duration::from_millis(500);
/// Ready, then opened with two pages.
const OPENED: &str = r"printf '\001\002\002\000\000\000'; ";
/// Header of page 0, 1x1. Its four bytes of pixels must follow.
const PAGE_HEADER: &str = r"printf '\003\000\000\000\000\001\000\000\000\001\000\000\000'; ";

struct Document(PathBuf);

impl Document {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "defanged-supervisor-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, "decoy").unwrap();
        Self(path)
    }
}

impl Drop for Document {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn open(script: &str, document: &Document) -> Session {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    let limits = Limits {
        // Generous, because it includes starting a shell on a busy machine.
        start: Duration::from_secs(5),
        open: LIMIT,
        render: LIMIT,
    };
    Session::open(command, document.0.clone(), limits, || {}).unwrap()
}

fn wait(session: &Session) -> Update {
    let start = Instant::now();
    loop {
        if let Some(update) = session.poll() {
            return update;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no update");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn request(page: u32, side: u32) -> RenderRequest {
    RenderRequest {
        page: PageIndex::new(page).unwrap(),
        bounds: Dimensions::new(side, side).unwrap(),
    }
}

/// Expects a problem before the document opens.
fn assert_not_opened(script: &str, problem: Problem) {
    let document = Document::new();
    assert_eq!(wait(&open(script, &document)), Update::Failed(problem));
}

/// Expects a problem after asking for page 0 within 10x10. Scripts that answer
/// must stay alive, or the request may find the worker already gone.
fn assert_not_rendered(script: &str, problem: Problem) {
    let document = Document::new();
    let session = open(&format!("{OPENED}{script}"), &document);
    assert!(matches!(wait(&session), Update::Opened(pages) if pages.get() == 2));
    session.render(request(0, 10));
    assert_eq!(wait(&session), Update::Failed(problem));
}

#[test]
fn delivers_a_valid_page() {
    let document = Document::new();
    let script = format!("{OPENED}{PAGE_HEADER}printf 'abcd'; exec /bin/sleep 60");
    let session = open(&script, &document);
    assert!(matches!(wait(&session), Update::Opened(_)));
    session.render(request(0, 10));
    match wait(&session) {
        Update::Page { request: r, image } => {
            assert_eq!(r, request(0, 10));
            assert_eq!(image.pixels(), b"abcd");
        }
        other => panic!("expected a page, got {other:?}"),
    }
}

#[test]
fn handles_workers_that_crash() {
    assert_not_opened("exit 1", Problem::Crashed);
    assert_not_opened("kill -9 $$", Problem::Crashed);
    assert_not_opened(r"printf '\001'", Problem::Crashed);
    assert_not_rendered("exit 0", Problem::Crashed);
    assert_not_rendered(PAGE_HEADER, Problem::Crashed);
}

#[test]
fn handles_workers_that_hang() {
    assert_not_opened(r"printf '\001'; exec /bin/sleep 60", Problem::TimedOut);
    assert_not_rendered("exec /bin/sleep 60", Problem::TimedOut);
}

/// Each byte arrives in time, but the whole message does not.
#[test]
fn limits_the_time_for_a_whole_message() {
    let header = r"printf '\003\000\000\000\000\012\000\000\000\012\000\000\000'; ";
    let drip = "while :; do printf x; /bin/sleep 0.05; done";
    let start = Instant::now();
    assert_not_rendered(&format!("{header}{drip}"), Problem::TimedOut);
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn rejects_invalid_messages() {
    // Unknown message, first message other than ready, and an endless flood.
    assert_not_opened(r"printf '\377'", Problem::BrokeProtocol);
    assert_not_opened(r"printf '\002\001\000\000\000'", Problem::BrokeProtocol);
    assert_not_opened(
        "while :; do printf xxxxxxxxxxxxxxxx; done",
        Problem::BrokeProtocol,
    );
    // Zero pages.
    assert_not_opened(r"printf '\001\002\000\000\000\000'", Problem::BrokeProtocol);
}

#[test]
fn rejects_pages_that_were_not_requested() {
    // Page 1 instead of 0.
    let other_page =
        r"printf '\003\001\000\000\000\001\000\000\000\001\000\000\000abcd'; exec /bin/sleep 60";
    assert_not_rendered(other_page, Problem::BrokeProtocol);
    // 11x1, which does not fit within 10x10.
    let too_wide = format!(
        r"printf '\003\000\000\000\000\013\000\000\000\001\000\000\000{}'; exec /bin/sleep 60",
        "x".repeat(44)
    );
    assert_not_rendered(&too_wide, Problem::BrokeProtocol);
    // Above the protocol limits.
    let huge = r"printf '\003\000\000\000\000\377\377\377\377\377\377\377\377'; exec /bin/sleep 60";
    assert_not_rendered(huge, Problem::BrokeProtocol);
}

#[test]
fn passes_on_failures_reported_by_the_worker() {
    let password = Problem::Reported(FailureCode::PasswordRequired);
    assert_not_opened(r"printf '\001\004\004'", password);
    assert_not_rendered(r"printf '\004\004'; exec /bin/sleep 60", password);
}

#[test]
fn reports_workers_that_do_not_exist() {
    let document = Document::new();
    let command = Command::new("/nonexistent/defanged-worker");
    let session = Session::open(command, document.0.clone(), Limits::default(), || {}).unwrap();
    assert_eq!(wait(&session), Update::Failed(Problem::NotStarted));
}

#[test]
fn only_opens_regular_files() {
    for path in ["/", "/dev/zero", "/nonexistent/file"] {
        let command = Command::new("/bin/sh");
        let session = Session::open(command, path.into(), Limits::default(), || {}).unwrap();
        assert_eq!(
            wait(&session),
            Update::Failed(Problem::Unreadable),
            "{path}"
        );
    }
}

/// Only the last of several waiting requests matters.
#[test]
fn skips_outdated_requests() {
    let document = Document::new();
    // Answers page 0, then page 1. Each answer follows one 13-byte request.
    let answer = |page: u32| {
        format!(
            r"/bin/dd bs=1 count=13 <&1 >/dev/null 2>&1; printf '\003\00{page}\000\000\000\001\000\000\000\001\000\000\000abcd'; "
        )
    };
    let script = format!(
        "{OPENED}/bin/sleep 0.2; {}{}exec /bin/sleep 60",
        answer(0),
        answer(1)
    );
    let session = open(&script, &document);
    assert!(matches!(wait(&session), Update::Opened(_)));
    session.render(request(0, 10));
    std::thread::sleep(Duration::from_millis(50));
    session.render(request(0, 20));
    session.render(request(1, 30));
    for expected in [request(0, 10), request(1, 30)] {
        match wait(&session) {
            Update::Page { request, .. } => assert_eq!(request, expected),
            other => panic!("expected a page, got {other:?}"),
        }
    }
}

/// Drops the session after `use_session`, and expects the worker to be gone
/// well before any time limit would kill it.
fn assert_killed_on_drop(limits: Limits, use_session: impl Fn(&Session)) {
    let document = Document::new();
    let pid_file = Document::new();
    let script = format!(
        "echo $$ > '{}'; {OPENED}exec /bin/sleep 60",
        pid_file.0.display()
    );
    let mut command = Command::new("/bin/sh");
    command.args(["-c", &script]);
    let session = Session::open(command, document.0.clone(), limits, || {}).unwrap();
    assert!(matches!(wait(&session), Update::Opened(_)));
    use_session(&session);

    let pid = std::fs::read_to_string(&pid_file.0).unwrap();
    let alive = || {
        let mut kill = Command::new("/bin/kill");
        kill.args(["-0", pid.trim()])
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(alive());
    drop(session);
    let start = Instant::now();
    while alive() {
        assert!(start.elapsed() < Duration::from_secs(5), "still running");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn kills_an_idle_worker_when_the_session_ends() {
    assert_killed_on_drop(Limits::default(), |_| {});
}

#[test]
fn kills_a_busy_worker_when_the_session_ends() {
    let limits = Limits {
        render: Duration::from_secs(60),
        ..Limits::default()
    };
    assert_killed_on_drop(limits, |session| {
        session.render(request(0, 10));
        // Let the supervisor start waiting for the answer.
        std::thread::sleep(Duration::from_millis(100));
    });
}

/// Environment variables often hold credentials.
#[test]
fn hides_the_environment_from_the_worker() {
    let document = Document::new();
    let mut command = Command::new("/bin/sh");
    let script = format!("[ -z \"$DECOY_TOKEN\" ] || exit 1; {OPENED}exec /bin/sleep 60");
    command.args(["-c", &script]).env("DECOY_TOKEN", "secret");
    let session = Session::open(command, document.0.clone(), Limits::default(), || {}).unwrap();
    assert!(matches!(wait(&session), Update::Opened(_)));
}
