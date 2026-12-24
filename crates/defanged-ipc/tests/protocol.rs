//! Protocol tests: round trips, limits and hostile input.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    reason = "a panic in a test is a failure, and helpers fall outside clippy's test detection"
)]

use std::io::{self, Read};

use defanged_ipc::{
    DecodeError, Dimensions, FailureCode, InvalidValue, MAX_PAGES, MAX_PIXELS, MAX_SIDE, PageCount,
    PageIndex, RenderRequest, RgbaImage, WorkerEvent,
};
use proptest::prelude::*;

/// Page header with raw, unvalidated fields.
fn page_header(index: u32, width: u32, height: u32) -> Vec<u8> {
    let mut bytes = vec![0x03];
    for field in [index, width, height] {
        bytes.extend(field.to_le_bytes());
    }
    bytes
}

/// Serves `data`, then panics if asked for more.
struct NothingAfter<'a>(&'a [u8]);

impl Read for NothingAfter<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        assert!(!self.0.is_empty(), "read past the invalid header");
        self.0.read(buf)
    }
}

#[test]
fn encoding_is_stable() {
    let mut bytes = Vec::new();
    let image = RgbaImage::new(Dimensions::new(1, 2).unwrap(), (0..8).collect()).unwrap();
    for event in [
        WorkerEvent::Ready,
        WorkerEvent::Opened(PageCount::new(258).unwrap()),
        WorkerEvent::Page {
            index: PageIndex::new(3).unwrap(),
            image,
        },
        WorkerEvent::Failed(FailureCode::PasswordRequired),
    ] {
        event.write_to(&mut bytes).unwrap();
    }
    #[rustfmt::skip]
    let expected = [
        0x01,
        0x02, 2, 1, 0, 0,
        0x03, 3, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7,
        0x04, 4,
    ];
    assert_eq!(bytes, expected);
}

#[test]
fn accepts_values_at_the_limits() {
    assert!(PageCount::new(MAX_PAGES).is_ok());
    assert!(PageIndex::new(MAX_PAGES - 1).is_ok());
    assert!(Dimensions::new(MAX_SIDE, MAX_PIXELS / MAX_SIDE).is_ok());
}

#[test]
fn rejects_values_past_the_limits() {
    for count in [0, MAX_PAGES + 1, u32::MAX] {
        assert_eq!(PageCount::new(count), Err(InvalidValue::PageCount));
    }
    for index in [MAX_PAGES, u32::MAX] {
        assert_eq!(PageIndex::new(index), Err(InvalidValue::PageIndex));
    }
    for (width, height) in [
        (0, 1),
        (1, 0),
        (MAX_SIDE + 1, 1),
        (1, MAX_SIDE + 1),
        (MAX_SIDE, MAX_PIXELS / MAX_SIDE + 1),
        (0x8000_0000, 2),
        (u32::MAX, u32::MAX),
    ] {
        assert_eq!(
            Dimensions::new(width, height),
            Err(InvalidValue::Dimensions)
        );
    }
}

#[test]
fn page_count_bounds_page_indexes() {
    let count = PageCount::new(2).unwrap();
    assert!(count.contains(PageIndex::new(1).unwrap()));
    assert!(!count.contains(PageIndex::new(2).unwrap()));
}

#[test]
fn rejects_oversized_pages_without_reading_pixels() {
    for (width, height) in [(u32::MAX, u32::MAX), (MAX_SIDE, MAX_SIDE), (0, 5)] {
        let header = page_header(0, width, height);
        assert!(matches!(
            WorkerEvent::read_from(&mut NothingAfter(&header)),
            Err(DecodeError::InvalidValue(InvalidValue::Dimensions))
        ));
    }
}

#[test]
fn rejects_unknown_tags_and_codes() {
    assert!(matches!(
        WorkerEvent::read_from(&mut [0xff].as_slice()),
        Err(DecodeError::UnknownTag(0xff))
    ));
    assert!(matches!(
        WorkerEvent::read_from(&mut [0x04, 0].as_slice()),
        Err(DecodeError::UnknownFailureCode(0))
    ));
}

#[test]
fn rejects_messages_sent_in_the_wrong_direction() {
    assert!(matches!(
        RenderRequest::read_from(&mut [0x01].as_slice()),
        Err(DecodeError::UnknownTag(0x01))
    ));
    assert!(matches!(
        WorkerEvent::read_from(&mut [0x81].as_slice()),
        Err(DecodeError::UnknownTag(0x81))
    ));
}

#[test]
fn reports_read_errors() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("broken"))
        }
    }
    assert!(matches!(
        WorkerEvent::read_from(&mut Broken),
        Err(DecodeError::Io(_))
    ));
}

#[test]
fn debug_output_omits_pixels() {
    let image = RgbaImage::new(Dimensions::new(1, 1).unwrap(), vec![213; 4]).unwrap();
    assert!(!format!("{image:?}").contains("213"));
}

fn dimensions(max_side: u32) -> impl Strategy<Value = Dimensions> {
    (1..=max_side, 1..=max_side).prop_map(|(w, h)| Dimensions::new(w, h).unwrap())
}

fn page_index() -> impl Strategy<Value = PageIndex> {
    (0..MAX_PAGES).prop_map(|index| PageIndex::new(index).unwrap())
}

fn event() -> impl Strategy<Value = WorkerEvent> {
    let image = dimensions(24).prop_flat_map(|size| {
        prop::collection::vec(any::<u8>(), size.byte_len())
            .prop_map(move |pixels| RgbaImage::new(size, pixels).unwrap())
    });
    prop_oneof![
        Just(WorkerEvent::Ready),
        (1..=MAX_PAGES).prop_map(|n| WorkerEvent::Opened(PageCount::new(n).unwrap())),
        (page_index(), image).prop_map(|(index, image)| WorkerEvent::Page { index, image }),
        prop::sample::select(vec![
            FailureCode::SandboxUnavailable,
            FailureCode::UnsupportedFormat,
            FailureCode::MalformedDocument,
            FailureCode::PasswordRequired,
            FailureCode::LimitExceeded,
            FailureCode::Internal,
        ])
        .prop_map(WorkerEvent::Failed),
    ]
}

fn request() -> impl Strategy<Value = RenderRequest> {
    (page_index(), dimensions(MAX_PIXELS.isqrt()))
        .prop_map(|(page, bounds)| RenderRequest { page, bounds })
}

proptest! {
    #[test]
    fn event_streams_round_trip(events in prop::collection::vec(event(), 0..5)) {
        let mut bytes = Vec::new();
        for event in &events {
            event.write_to(&mut bytes).unwrap();
        }
        let mut reader = bytes.as_slice();
        let mut decoded = Vec::new();
        while let Some(event) = WorkerEvent::read_from(&mut reader).unwrap() {
            decoded.push(event);
        }
        prop_assert_eq!(decoded, events);
    }

    #[test]
    fn requests_round_trip(request in request()) {
        let mut bytes = Vec::new();
        request.write_to(&mut bytes).unwrap();
        let mut reader = bytes.as_slice();
        prop_assert_eq!(RenderRequest::read_from(&mut reader).unwrap(), Some(request));
        prop_assert!(reader.is_empty());
    }

    #[test]
    fn truncated_events_are_rejected(event in event(), cut in any::<prop::sample::Index>()) {
        let mut bytes = Vec::new();
        event.write_to(&mut bytes).unwrap();
        bytes.truncate(cut.index(bytes.len()));
        let result = WorkerEvent::read_from(&mut bytes.as_slice());
        if bytes.is_empty() {
            prop_assert!(matches!(result, Ok(None)));
        } else {
            prop_assert!(matches!(result, Err(DecodeError::Truncated)));
        }
    }

    #[test]
    fn arbitrary_dimensions_never_exceed_the_limits(width: u32, height: u32) {
        if let Ok(size) = Dimensions::new(width, height) {
            let pixels = u64::from(width) * u64::from(height);
            prop_assert!(pixels <= u64::from(MAX_PIXELS));
            prop_assert_eq!(u64::try_from(size.byte_len()).unwrap(), pixels * 4);
        }
    }
}
