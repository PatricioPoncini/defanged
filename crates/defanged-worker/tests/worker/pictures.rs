//! Images opened by the real worker inside the sandbox.

use std::io::Cursor;
use std::process::Command;

use crate::common::{WORKER, Worker, unnamed_file};
use defanged_ipc::{FailureCode, RgbaImage, WorkerEvent};
use image::codecs::gif::GifEncoder;
use image::{DynamicImage, Frame, ImageFormat, Rgba};

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn start(data: &[u8]) -> Worker {
    let mut worker = Worker::start(Command::new(WORKER), data);
    assert_eq!(worker.event(), Some(WorkerEvent::Ready));
    worker
}

fn open(data: &[u8]) -> Worker {
    let mut worker = start(data);
    match worker.event() {
        Some(WorkerEvent::Opened(pages)) => assert_eq!(pages.get(), 1),
        other => panic!("not opened: {other:?}"),
    }
    worker
}

fn assert_fails(data: &[u8], code: FailureCode) {
    let mut worker = start(data);
    assert_eq!(worker.event(), Some(WorkerEvent::Failed(code)));
    let (status, _) = worker.finish();
    assert_eq!(status.code(), Some(1));
}

/// Red and green on top, blue and white below.
fn quadrants(width: u32, height: u32) -> image::RgbaImage {
    image::RgbaImage::from_fn(width, height, |x, y| {
        Rgba(match (x < width / 2, y < height / 2) {
            (true, true) => RED,
            (false, true) => GREEN,
            (true, false) => BLUE,
            (false, false) => WHITE,
        })
    })
}

fn encode(image: image::RgbaImage, format: ImageFormat) -> Vec<u8> {
    let mut image = DynamicImage::from(image);
    if format == ImageFormat::Jpeg {
        image = image.into_rgb8().into();
    }
    let mut data = Cursor::new(Vec::new());
    image.write_to(&mut data, format).unwrap();
    data.into_inner()
}

/// Checks the center of each quadrant, allowing for JPEG loss.
fn assert_quadrants(image: &RgbaImage, expected: [[u8; 4]; 4]) {
    let (width, height) = (image.dimensions().width(), image.dimensions().height());
    let centers = [(1, 1), (3, 1), (1, 3), (3, 3)];
    for ((x, y), expected) in centers.into_iter().zip(expected) {
        let offset = usize::try_from((height * y / 4 * width + width * x / 4) * 4).unwrap();
        let actual = &image.pixels()[offset..offset + 4];
        let close = actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 8);
        assert!(
            close,
            "quadrant {x},{y}: {actual:?} instead of {expected:?}"
        );
    }
}

fn assert_renders(format: ImageFormat) {
    let mut worker = open(&encode(quadrants(64, 32), format));
    let full = worker.render(1000, 1000);
    assert_eq!(
        (full.dimensions().width(), full.dimensions().height()),
        (64, 32)
    );
    assert_quadrants(&full, [RED, GREEN, BLUE, WHITE]);

    let small = worker.render(16, 16);
    assert_eq!(
        (small.dimensions().width(), small.dimensions().height()),
        (16, 8)
    );
    assert_quadrants(&small, [RED, GREEN, BLUE, WHITE]);

    let (status, _) = worker.finish();
    assert!(status.success(), "{status:?}");
}

#[test]
fn renders_png() {
    assert_renders(ImageFormat::Png);
}

#[test]
fn renders_jpeg() {
    assert_renders(ImageFormat::Jpeg);
}

#[test]
fn renders_gif() {
    assert_renders(ImageFormat::Gif);
}

#[test]
fn renders_webp() {
    assert_renders(ImageFormat::WebP);
}

#[test]
fn shows_the_first_frame_of_an_animation() {
    let mut data = Vec::new();
    let blank = image::RgbaImage::from_pixel(64, 32, Rgba(WHITE));
    GifEncoder::new(&mut data)
        .encode_frames([Frame::new(quadrants(64, 32)), Frame::new(blank)])
        .unwrap();
    let image = open(&data).render(100, 100);
    assert_quadrants(&image, [RED, GREEN, BLUE, WHITE]);
}

#[test]
fn keeps_transparency() {
    let clear = image::RgbaImage::from_pixel(4, 4, Rgba([10, 20, 30, 0]));
    let image = open(&encode(clear, ImageFormat::Png)).render(100, 100);
    assert_eq!(image.pixels()[..4], [10, 20, 30, 0]);
}

/// Photos from phones are often stored sideways, with a note to rotate them.
#[test]
fn applies_the_rotation_in_the_metadata() {
    let jpeg = encode(quadrants(64, 32), ImageFormat::Jpeg);
    // EXIF segment with one tag: orientation (0x0112) = 6, rotate 90 degrees.
    let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0".to_vec();
    exif.extend([0; 4]);
    let length = u16::try_from(exif.len() + 2).unwrap();
    let mut data = jpeg[..2].to_vec();
    data.extend([0xff, 0xe1]);
    data.extend(length.to_be_bytes());
    data.extend(exif);
    data.extend(&jpeg[2..]);

    let image = open(&data).render(100, 100);
    assert_eq!(
        (image.dimensions().width(), image.dimensions().height()),
        (32, 64)
    );
    assert_quadrants(&image, [BLUE, RED, WHITE, GREEN]);
}

#[test]
fn rejects_unsupported_files() {
    for data in [b"".as_slice(), b"plain text", b"%PDX-1.7\n", b"BM\0\0\0\0"] {
        assert_fails(data, FailureCode::UnsupportedFormat);
    }
}

#[test]
fn rejects_truncated_files() {
    for format in [ImageFormat::Png, ImageFormat::Gif, ImageFormat::WebP] {
        let data = encode(quadrants(64, 32), format);
        assert_fails(&data[..data.len() / 2], FailureCode::MalformedDocument);
    }
}

/// PNG header for an image of any size, with no pixel data.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut chunk = b"IHDR".to_vec();
    chunk.extend(width.to_be_bytes());
    chunk.extend(height.to_be_bytes());
    chunk.extend([8, 6, 0, 0, 0]);
    let mut crc = u32::MAX;
    for byte in &chunk {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 * (crc & 1));
        }
    }
    let mut data = b"\x89PNG\r\n\x1a\n\0\0\0\x0d".to_vec();
    data.extend(chunk);
    data.extend((!crc).to_be_bytes());
    data.extend(b"\0\0\0\0IDAT\x35\xaf\x06\x1e");
    data
}

#[test]
fn rejects_images_that_expand_past_the_limits() {
    for (width, height) in [(8193, 8192), (65_536, 1), (0x7fff_ffff, 0x7fff_ffff)] {
        assert_fails(&png_header(width, height), FailureCode::LimitExceeded);
    }
    // The same file within the limits fails for lack of data instead.
    assert_fails(&png_header(8192, 8192), FailureCode::MalformedDocument);
}

#[test]
fn rejects_documents_over_the_size_limit() {
    // A sparse file, so it takes no disk space.
    let document = unnamed_file();
    document.set_len(512 * 1024 * 1024 + 1).unwrap();
    let mut worker = Worker::start_with_file(Command::new(WORKER), document);
    assert_eq!(worker.event(), Some(WorkerEvent::Ready));
    assert_eq!(
        worker.event(),
        Some(WorkerEvent::Failed(FailureCode::LimitExceeded))
    );
}

#[test]
fn stops_when_asked_for_a_page_that_does_not_exist() {
    let mut worker = open(&encode(quadrants(8, 8), ImageFormat::Png));
    worker.request(1, 10, 10);
    assert_eq!(worker.event(), None);
    let (status, _) = worker.finish();
    assert_eq!(status.code(), Some(1));
}
