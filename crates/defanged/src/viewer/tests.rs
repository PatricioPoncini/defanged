//! UI tests without a window. Shell scripts play the worker.

use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;

/// Ready, then opened with three pages.
const OPENED: &str = r"printf '\001\002\003\000\000\000'; ";

/// Waits for a 13-byte request, then sends the given page as one white pixel.
fn answer(page: u32) -> String {
    format!(
        r"/bin/dd bs=1 count=13 <&1 >/dev/null 2>&1; printf '\003\00{page}\000\000\000\001\000\000\000\001\000\000\000\377\377\377\377'; "
    )
}

fn viewer(script: &str) -> Harness<'static, Viewer> {
    let script = script.to_owned();
    let ctx = egui::Context::default();
    let viewer = Viewer::new(&ctx, move || {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &script]);
        command
    });
    let mut harness = Harness::builder()
        .with_size([800.0, 600.0])
        .with_context_setup(install_fonts)
        .build_ui_state(|ui, viewer: &mut Viewer| viewer.show(ui), viewer);
    harness.state_mut().limits.render = Duration::from_millis(500);
    harness
}

/// Opens this source file, which the scripts ignore.
fn open(harness: &mut Harness<'_, Viewer>) {
    let ctx = harness.ctx.clone();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/viewer/tests.rs");
    harness.state_mut().open(&ctx, path.into());
}

fn wait_until(harness: &mut Harness<'_, Viewer>, done: impl Fn(&Harness<'_, Viewer>) -> bool) {
    let start = Instant::now();
    while !done(harness) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        std::thread::sleep(Duration::from_millis(5));
        harness.step();
    }
}

fn shows(harness: &Harness<'_, Viewer>, text: &str) -> bool {
    harness.query_by_label_contains(text).is_some()
}

fn shown_page(harness: &Harness<'_, Viewer>) -> Option<u32> {
    let document = harness.state().document.as_ref()?;
    Some(document.shown.as_ref()?.request.page.get())
}

#[test]
fn starts_empty_and_shows_the_notice() {
    let mut harness = viewer("exit 1");
    harness.step();
    assert!(shows(&harness, "Drop a PDF or image here"));
    assert!(shows(&harness, "does not check whether they are safe"));
    assert!(harness.query_by_label("Next").is_none());
}

#[test]
fn moves_between_pages() {
    let pages = [0, 1, 2, 1].map(answer).concat();
    let mut harness = viewer(&format!("{OPENED}{pages}exec /bin/sleep 60"));
    open(&mut harness);
    wait_until(&mut harness, |harness| shown_page(harness) == Some(0));
    assert!(shows(&harness, "of 3"));

    harness.get_by_label("Next").click();
    wait_until(&mut harness, |harness| shown_page(harness) == Some(1));
    harness.key_press(Key::ArrowRight);
    wait_until(&mut harness, |harness| shown_page(harness) == Some(2));
    // There is no page 4.
    harness.key_press(Key::ArrowRight);
    harness.step();
    assert_eq!(harness.state().document.as_ref().unwrap().page, 2);
    harness.get_by_label("Previous").click();
    wait_until(&mut harness, |harness| shown_page(harness) == Some(1));
}

#[test]
fn jumps_to_the_nearest_page() {
    let mut harness = viewer(&format!("{OPENED}exec /bin/sleep 60"));
    open(&mut harness);
    wait_until(&mut harness, |harness| shows(harness, "of 3"));
    let document = harness.state_mut().document.as_mut().unwrap();
    for (target, expected) in [(1, "2"), (99, "3"), (0, "1")] {
        document.go_to(target);
        assert_eq!(document.page_field, expected);
    }
}

#[test]
fn zooms_with_the_keyboard() {
    let mut harness = viewer(&format!("{OPENED}exec /bin/sleep 60"));
    open(&mut harness);
    wait_until(&mut harness, |harness| shows(harness, "of 3"));
    let zoom = |harness: &Harness<'_, Viewer>| harness.state().document.as_ref().unwrap().zoom;
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Plus);
    harness.step();
    assert!(zoom(&harness) > 1.0);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Num0);
    harness.step();
    assert!((zoom(&harness) - 1.0).abs() < f32::EPSILON);
}

/// The interface keeps drawing frames while the worker does nothing.
#[test]
fn stays_responsive_while_a_worker_hangs() {
    let mut harness = viewer(&format!("{OPENED}exec /bin/sleep 60"));
    open(&mut harness);
    let mut slowest = Duration::ZERO;
    wait_until(&mut harness, |harness| shows(harness, "of 3"));
    while !shows(&harness, "took too long") {
        let start = Instant::now();
        harness.step();
        slowest = slowest.max(start.elapsed());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(slowest < Duration::from_millis(250), "{slowest:?}");
}

#[test]
fn explains_failures_without_paths() {
    for (script, message) in [
        ("exit 1", "stopped while handling"),
        (r"printf '\377'", "It may be malicious"),
        (r"printf '\001\004\004'", "protected with a password"),
        (r"printf '\004\001'", "could not isolate the file"),
    ] {
        let mut harness = viewer(script);
        open(&mut harness);
        wait_until(&mut harness, |harness| shows(harness, message));
        assert!(shows(&harness, "tests.rs"));
        assert!(!shows(&harness, env!("CARGO_MANIFEST_DIR")));
        assert!(harness.state().document.is_none());
    }
}

#[test]
fn opens_another_file_after_a_failure() {
    let mut harness = viewer("exit 1");
    open(&mut harness);
    wait_until(&mut harness, |harness| harness.state().problem.is_some());

    let working = format!("{OPENED}{}exec /bin/sleep 60", answer(0));
    harness.state_mut().worker = Box::new(move || {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &working]);
        command
    });
    open(&mut harness);
    wait_until(&mut harness, |harness| shown_page(harness) == Some(0));
    assert!(harness.state().problem.is_none());
}

/// Typing a number and pressing Enter goes to that page.
#[test]
fn goes_to_the_page_typed_by_the_user() {
    let mut harness = viewer(&format!("{OPENED}exec /bin/sleep 60"));
    open(&mut harness);
    wait_until(&mut harness, |harness| shows(harness, "of 3"));
    let field = egui::accesskit::Role::TextInput;
    harness.get_by_role(field).click();
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.step();
    harness.get_by_role(field).type_text("3");
    harness.step();
    harness.key_press(Key::Enter);
    harness.step();
    harness.step();
    assert_eq!(harness.state().document.as_ref().unwrap().page, 2);
}
