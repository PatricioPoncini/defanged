//! PNG, JPEG, GIF and WebP documents. Animations show their first frame.

use std::io::Cursor;

use defanged_ipc::{Dimensions, FailureCode, RgbaImage};
use image::error::ImageError;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, imageops};

/// Maximum width or height of the original image.
const MAX_SOURCE_SIDE: u32 = 65_535;
/// Maximum pixels in the original image. At 4 bytes each, this is 256 MiB.
const MAX_SOURCE_PIXELS: u64 = 64 * 1024 * 1024;
/// Maximum memory a decoder may use, including 16-bit images.
const MAX_DECODER_BYTES: u64 = 512 * 1024 * 1024;

/// A decoded image, already rotated as its metadata asks.
pub(crate) struct Picture(image::RgbaImage);

impl Picture {
    pub(crate) fn open(data: &[u8]) -> Result<Self, FailureCode> {
        let format = image::guess_format(data).map_err(|_| FailureCode::UnsupportedFormat)?;
        if !matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
        ) {
            return Err(FailureCode::UnsupportedFormat);
        }

        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_SOURCE_SIDE);
        limits.max_image_height = Some(MAX_SOURCE_SIDE);
        limits.max_alloc = Some(MAX_DECODER_BYTES);
        let mut reader = ImageReader::with_format(Cursor::new(data), format);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().map_err(|error| failure(&error))?;

        // The size comes from the header, before any pixel is decoded.
        let (width, height) = decoder.dimensions();
        let pixels = u64::from(width).saturating_mul(u64::from(height));
        if pixels > MAX_SOURCE_PIXELS || decoder.total_bytes() > MAX_DECODER_BYTES {
            return Err(FailureCode::LimitExceeded);
        }

        // Damaged metadata is no reason to reject the image.
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let mut image = DynamicImage::from_decoder(decoder).map_err(|error| failure(&error))?;
        image.apply_orientation(orientation);
        Ok(Self(image.into_rgba8()))
    }

    /// Renders the image at its own size, or smaller if it exceeds `bounds`.
    pub(crate) fn render(&self, bounds: Dimensions) -> Result<RgbaImage, FailureCode> {
        let (width, height) = fit(self.0.dimensions(), bounds);
        let pixels = if (width, height) == self.0.dimensions() {
            self.0.as_raw().clone()
        } else {
            imageops::thumbnail(&self.0, width, height).into_raw()
        };
        Dimensions::new(width, height)
            .and_then(|size| RgbaImage::new(size, pixels))
            .map_err(|_| FailureCode::Internal)
    }
}

fn failure(error: &ImageError) -> FailureCode {
    match error {
        ImageError::Limits(_) => FailureCode::LimitExceeded,
        ImageError::Unsupported(_) => FailureCode::UnsupportedFormat,
        _ => FailureCode::MalformedDocument,
    }
}

/// Shrinks a size to fit within `bounds`, keeping its proportions.
fn fit((width, height): (u32, u32), bounds: Dimensions) -> (u32, u32) {
    if width <= bounds.width() && height <= bounds.height() {
        return (width, height);
    }
    // Returns `side` scaled by `numerator / denominator`, from 1 to `limit`.
    let scale = |side: u32, numerator: u32, denominator: u32, limit: u32| {
        u64::from(side)
            .saturating_mul(u64::from(numerator))
            .checked_div(u64::from(denominator))
            .and_then(|scaled| u32::try_from(scaled).ok())
            .unwrap_or(limit)
            .clamp(1, limit)
    };
    let wider_than_bounds = u64::from(width).saturating_mul(u64::from(bounds.height()))
        >= u64::from(height).saturating_mul(u64::from(bounds.width()));
    if wider_than_bounds {
        let height = scale(height, bounds.width(), width, bounds.height());
        (bounds.width(), height)
    } else {
        let width = scale(width, bounds.height(), height, bounds.width());
        (width, bounds.height())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit_within(size: (u32, u32), bounds: (u32, u32)) -> (u32, u32) {
        fit(size, Dimensions::new(bounds.0, bounds.1).unwrap())
    }

    #[test]
    fn fit_keeps_proportions_and_never_enlarges() {
        assert_eq!(fit_within((10, 20), (100, 100)), (10, 20));
        assert_eq!(fit_within((100, 100), (100, 100)), (100, 100));
        assert_eq!(fit_within((400, 200), (100, 100)), (100, 50));
        assert_eq!(fit_within((200, 400), (100, 100)), (50, 100));
        assert_eq!(fit_within((400, 200), (300, 50)), (100, 50));
    }

    #[test]
    fn fit_never_returns_an_empty_side() {
        assert_eq!(fit_within((65_535, 1), (100, 100)), (100, 1));
        assert_eq!(fit_within((1, 65_535), (100, 100)), (1, 100));
    }
}
