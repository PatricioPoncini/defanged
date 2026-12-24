//! The real worker, run by the real supervisor.

use std::process::Command;
use std::time::{Duration, Instant};

use defanged_ipc::{Dimensions, PageIndex, RenderRequest};
use defanged_supervisor::{Limits, Session, Update};

use crate::common::WORKER;

fn wait(session: &Session) -> Update {
    let start = Instant::now();
    loop {
        if let Some(update) = session.poll() {
            return update;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "no update");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn opens_and_renders_a_document() {
    let path = std::env::temp_dir().join(format!("defanged-supervised-{}.png", std::process::id()));
    image::RgbaImage::from_pixel(30, 20, image::Rgba([1, 2, 3, 255]))
        .save(&path)
        .unwrap();
    let session =
        Session::open(Command::new(WORKER), path.clone(), Limits::default(), || {}).unwrap();
    let opened = wait(&session);
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(opened, Update::Opened(pages) if pages.get() == 1));

    session.render(RenderRequest {
        page: PageIndex::new(0).unwrap(),
        bounds: Dimensions::new(100, 100).unwrap(),
    });
    match wait(&session) {
        Update::Page { image, .. } => assert_eq!(image.pixels()[..4], [1, 2, 3, 255]),
        other => panic!("expected a page, got {other:?}"),
    }
}
