//! Validated values. If one of these exists, it is within the protocol limits.

use std::fmt;

/// Maximum number of pages in a document.
pub const MAX_PAGES: u32 = 10_000;
/// Maximum width or height of a rendered page, in pixels.
pub const MAX_SIDE: u32 = 16_384;
/// Maximum number of pixels in a rendered page. At 4 bytes each, this is 128 MiB.
pub const MAX_PIXELS: u32 = 32 * 1024 * 1024;

const BYTES_PER_PIXEL: u32 = 4;

/// A value outside the protocol limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InvalidValue {
    /// The page count is zero or above [`MAX_PAGES`].
    #[error("page count is out of range")]
    PageCount,
    /// The page index is not below [`MAX_PAGES`].
    #[error("page index is out of range")]
    PageIndex,
    /// A side is zero or above [`MAX_SIDE`], or the area is above [`MAX_PIXELS`].
    #[error("image dimensions are out of range")]
    Dimensions,
    /// The pixel buffer does not match the image dimensions.
    #[error("pixel data does not match the image dimensions")]
    PixelLength,
}

/// Number of pages in a document, from 1 to [`MAX_PAGES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageCount(u32);

impl PageCount {
    /// Validates a page count.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidValue::PageCount`] if it is zero or above [`MAX_PAGES`].
    pub fn new(count: u32) -> Result<Self, InvalidValue> {
        if (1..=MAX_PAGES).contains(&count) {
            Ok(Self(count))
        } else {
            Err(InvalidValue::PageCount)
        }
    }

    /// Returns the count.
    #[must_use]
    pub fn get(self) -> u32 {
        self.0
    }

    /// Returns whether `page` exists in a document with this many pages.
    #[must_use]
    pub fn contains(self, page: PageIndex) -> bool {
        page.0 < self.0
    }
}

/// Zero-based page number, below [`MAX_PAGES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageIndex(u32);

impl PageIndex {
    /// Validates a page index.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidValue::PageIndex`] if it is not below [`MAX_PAGES`].
    pub fn new(index: u32) -> Result<Self, InvalidValue> {
        if index < MAX_PAGES {
            Ok(Self(index))
        } else {
            Err(InvalidValue::PageIndex)
        }
    }

    /// Returns the index.
    #[must_use]
    pub fn get(self) -> u32 {
        self.0
    }
}

/// Image size in pixels, within [`MAX_SIDE`] and [`MAX_PIXELS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dimensions {
    width: u32,
    height: u32,
    byte_len: usize,
}

impl Dimensions {
    /// Validates an image size.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidValue::Dimensions`] if a side is zero or above
    /// [`MAX_SIDE`], or if the area is above [`MAX_PIXELS`].
    pub fn new(width: u32, height: u32) -> Result<Self, InvalidValue> {
        let sides = 1..=MAX_SIDE;
        if !sides.contains(&width) || !sides.contains(&height) {
            return Err(InvalidValue::Dimensions);
        }
        let byte_len = width
            .checked_mul(height)
            .filter(|pixels| *pixels <= MAX_PIXELS)
            .and_then(|pixels| pixels.checked_mul(BYTES_PER_PIXEL))
            .and_then(|bytes| usize::try_from(bytes).ok())
            .ok_or(InvalidValue::Dimensions)?;
        Ok(Self {
            width,
            height,
            byte_len,
        })
    }

    /// Returns the width in pixels.
    #[must_use]
    pub fn width(self) -> u32 {
        self.width
    }

    /// Returns the height in pixels.
    #[must_use]
    pub fn height(self) -> u32 {
        self.height
    }

    /// Returns the size in bytes of an RGBA image with these dimensions.
    #[must_use]
    pub fn byte_len(self) -> usize {
        self.byte_len
    }

    /// Returns whether both sides fit within `bounds`.
    #[must_use]
    pub fn fits_within(self, bounds: Self) -> bool {
        self.width <= bounds.width && self.height <= bounds.height
    }
}

/// An RGBA image, 8 bits per channel with straight (not premultiplied) alpha,
/// whose buffer matches its dimensions.
#[derive(Clone, PartialEq, Eq)]
pub struct RgbaImage {
    dimensions: Dimensions,
    pixels: Vec<u8>,
}

impl RgbaImage {
    /// Pairs pixel data with its dimensions.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidValue::PixelLength`] if the buffer has the wrong size.
    pub fn new(dimensions: Dimensions, pixels: Vec<u8>) -> Result<Self, InvalidValue> {
        if pixels.len() == dimensions.byte_len() {
            Ok(Self { dimensions, pixels })
        } else {
            Err(InvalidValue::PixelLength)
        }
    }

    /// Returns the image size.
    #[must_use]
    pub fn dimensions(&self) -> Dimensions {
        self.dimensions
    }

    /// Returns the pixels, row by row from the top left.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

/// Omits the pixels, which are document content and must not reach logs.
impl fmt::Debug for RgbaImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RgbaImage")
            .field("dimensions", &self.dimensions)
            .finish_non_exhaustive()
    }
}

/// Why the worker could not do its job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureCode {
    /// The sandbox could not be fully activated. The file was not read.
    SandboxUnavailable,
    /// The file format is not supported.
    UnsupportedFormat,
    /// The file is damaged or invalid.
    MalformedDocument,
    /// The file needs a password.
    PasswordRequired,
    /// The file exceeds a size or complexity limit.
    LimitExceeded,
    /// Any other failure inside the worker.
    Internal,
}

impl FailureCode {
    pub(crate) fn to_byte(self) -> u8 {
        match self {
            Self::SandboxUnavailable => 1,
            Self::UnsupportedFormat => 2,
            Self::MalformedDocument => 3,
            Self::PasswordRequired => 4,
            Self::LimitExceeded => 5,
            Self::Internal => 6,
        }
    }

    pub(crate) fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            1 => Self::SandboxUnavailable,
            2 => Self::UnsupportedFormat,
            3 => Self::MalformedDocument,
            4 => Self::PasswordRequired,
            5 => Self::LimitExceeded,
            6 => Self::Internal,
            _ => return None,
        })
    }
}
