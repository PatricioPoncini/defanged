//! PDFs opened by the real worker inside the sandbox.

use std::process::Command;

use defanged_ipc::{FailureCode, MAX_PAGES, RgbaImage, WorkerEvent};

use crate::common::{WORKER, Worker};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

/// Builds a PDF from numbered objects. Object 1 must be the catalog.
fn pdf(objects: &[String], trailer: &str) -> Vec<u8> {
    let mut data = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(data.len());
        data.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).bytes());
    }
    let table = data.len();
    data.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        data.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    data.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R {trailer} >>\nstartxref\n{table}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    data
}

fn stream(content: &str) -> String {
    format!(
        "<< /Length {} >>\nstream\n{content}\nendstream",
        content.len()
    )
}

/// Two 200x100 pages. Page 1 has a red left half and page 2 a green one.
fn two_pages(catalog: &str, page: &str, extra: &[&str]) -> Vec<u8> {
    let page_with = |content: u32| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents {content} 0 R {page} >>"
        )
    };
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"),
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".into(),
        page_with(5),
        page_with(6),
        stream("1 0 0 rg 0 0 100 100 re f"),
        stream("0 1 0 rg 0 0 100 100 re f"),
    ];
    objects.extend(extra.iter().map(ToString::to_string));
    pdf(&objects, "")
}

fn open(data: &[u8], pages: u32) -> Worker {
    let mut worker = Worker::start(Command::new(WORKER), data);
    assert_eq!(worker.event(), Some(WorkerEvent::Ready));
    match worker.event() {
        Some(WorkerEvent::Opened(count)) => assert_eq!(count.get(), pages),
        other => panic!("not opened: {other:?}"),
    }
    worker
}

fn assert_fails(data: &[u8], code: FailureCode) {
    let mut worker = Worker::start(Command::new(WORKER), data);
    assert_eq!(worker.event(), Some(WorkerEvent::Ready));
    assert_eq!(worker.event(), Some(WorkerEvent::Failed(code)));
}

/// Checks the image size and the colors of its left and right halves, allowing
/// for antialiasing in tiny images.
fn assert_halves(image: &RgbaImage, size: (u32, u32), left: [u8; 4], right: [u8; 4]) {
    let (width, height) = (image.dimensions().width(), image.dimensions().height());
    assert_eq!((width, height), size);
    for (x, expected) in [(width / 4, left), (width * 3 / 4, right)] {
        let offset = usize::try_from((height / 2 * width + x) * 4).unwrap();
        let actual = &image.pixels()[offset..offset + 4];
        let close = actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2);
        assert!(close, "{actual:?} instead of {expected:?}");
    }
}

#[test]
fn renders_any_page_in_any_order() {
    let mut worker = open(&two_pages("", "", &[]), 2);
    assert_halves(&worker.render_page(1, 200, 100), (200, 100), GREEN, WHITE);
    assert_halves(&worker.render_page(0, 200, 100), (200, 100), RED, WHITE);
    assert_halves(&worker.render_page(1, 200, 100), (200, 100), GREEN, WHITE);
    let (status, _) = worker.finish();
    assert!(status.success(), "{status:?}");
}

#[test]
fn zooms_to_fill_the_requested_size() {
    let mut worker = open(&two_pages("", "", &[]), 2);
    assert_halves(&worker.render_page(0, 50, 50), (50, 25), RED, WHITE);
    assert_halves(&worker.render_page(0, 3000, 9000), (3000, 1500), RED, WHITE);
    assert_halves(&worker.render_page(0, 3, 1), (2, 1), RED, WHITE);
}

#[test]
fn applies_page_rotation() {
    let mut worker = open(&two_pages("", "/Rotate 180", &[]), 2);
    assert_halves(&worker.render_page(0, 200, 200), (200, 100), WHITE, RED);
}

#[test]
fn accepts_data_before_the_header() {
    let mut data = b"junk\n".to_vec();
    data.extend(two_pages("", "", &[]));
    open(&data, 2);
}

/// Scripts, launch actions, links, forms and attachments must not run or stop
/// the page from rendering. On Linux any attempt to act would kill the worker.
#[test]
fn ignores_active_content() {
    let actions = [
        "<< /S /JavaScript /JS (app.alert\\(1\\); this.submitForm\\('http://127.0.0.1/'\\);) >>",
        "<< /S /Launch /F (/usr/bin/true) /Win << /F (cmd.exe) >> >>",
        "<< /S /URI /URI (http://127.0.0.1/) >>",
        "<< /S /SubmitForm /F (http://127.0.0.1/) >>",
        "<< /S /GoToR /F (/etc/passwd) /D [0 /Fit] >>",
    ];
    for action in actions {
        let attachment = stream("attached");
        let link = "<< /Type /Annot /Subtype /Link /Rect [0 0 200 100] /A 7 0 R >>";
        let field = "<< /Type /Annot /Subtype /Widget /FT /Btn /T (b) /Rect [0 0 1 1] \
                     /AA << /E 7 0 R /PO 7 0 R /PV 7 0 R >> >>";
        let file = "<< /Type /Filespec /F (run.sh) /EF << /F 10 0 R >> >>";
        let data = two_pages(
            "/OpenAction 7 0 R /AA << /WC 7 0 R >> /AcroForm << /Fields [9 0 R] >> \
             /Names << /JavaScript << /Names [(a) 7 0 R] >> \
             /EmbeddedFiles << /Names [(run.sh) 11 0 R] >> >>",
            "/AA << /O 7 0 R /C 7 0 R >> /Annots [8 0 R 9 0 R]",
            &[action, link, field, &attachment, file],
        );
        let mut worker = open(&data, 2);
        assert_halves(&worker.render_page(0, 200, 100), (200, 100), RED, WHITE);
        assert_halves(&worker.render_page(1, 200, 100), (200, 100), GREEN, WHITE);
        let (status, _) = worker.finish();
        assert!(status.success(), "{action}: {status:?}");
    }
}

/// Text uses the built-in fonts, because the sandbox hides the system ones.
#[test]
fn draws_text_without_system_fonts() {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources \
         << /Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>"
            .into(),
        stream("BT /F 40 Tf 10 30 Td (Defanged) Tj ET"),
    ];
    let image = open(&pdf(&objects, ""), 1).render_page(0, 200, 100);
    let dark = image.pixels().chunks(4).filter(|p| p[0] < 64).count();
    assert!((500..10_000).contains(&dark), "{dark} dark pixels");
}

#[test]
fn asks_for_a_password() {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >>".into(),
        // The user key matches no password, so the empty one fails too.
        format!(
            "<< /Filter /Standard /V 1 /R 2 /P -4 /O <{0}> /U <{0}> >>",
            "5a".repeat(32)
        ),
    ];
    let id = "/Encrypt 4 0 R /ID [<00112233445566778899aabbccddeeff> <00112233445566778899aabbccddeeff>]";
    assert_fails(&pdf(&objects, id), FailureCode::PasswordRequired);
}

#[test]
fn rejects_damaged_files() {
    assert_fails(b"%PDF-1.7\n", FailureCode::MalformedDocument);
    let no_pages = [
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [] /Count 0 >>".into(),
    ];
    assert_fails(&pdf(&no_pages, ""), FailureCode::MalformedDocument);
}

#[test]
fn limits_the_number_of_pages() {
    let with_pages = |count: u32| {
        // Repeated references count once, so each page needs its own object.
        let kids: String = (0..count)
            .map(|page| format!("{} 0 R ", page + 3))
            .collect();
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            format!("<< /Type /Pages /Kids [{kids}] /Count {count} >>"),
        ];
        let page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >>";
        objects.extend((0..count).map(|_| page.to_string()));
        pdf(&objects, "")
    };
    open(&with_pages(MAX_PAGES), MAX_PAGES);
    assert_fails(&with_pages(MAX_PAGES + 1), FailureCode::LimitExceeded);
}
