//! PDF documents.
//!
//! hayro only draws pages. It has no support for scripts, links, form actions
//! or attachments, so they do nothing.

use defanged_ipc::{Dimensions, FailureCode, PageCount, PageIndex, RgbaImage};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

/// Added to the target size in pixels so that rounding never loses a pixel.
const ROUNDING_MARGIN: f32 = 0.01;

pub(crate) struct PdfDocument(Pdf);

impl PdfDocument {
    pub(crate) fn open(data: Vec<u8>) -> Result<Self, FailureCode> {
        Pdf::new(data).map(Self).map_err(|error| match error {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
                FailureCode::PasswordRequired
            }
            LoadPdfError::Decryption(DecryptionError::UnsupportedAlgorithm) => {
                FailureCode::UnsupportedFormat
            }
            _ => FailureCode::MalformedDocument,
        })
    }

    pub(crate) fn page_count(&self) -> Result<PageCount, FailureCode> {
        let pages = self.0.pages().len();
        if pages == 0 {
            return Err(FailureCode::MalformedDocument);
        }
        u32::try_from(pages)
            .ok()
            .and_then(|pages| PageCount::new(pages).ok())
            .ok_or(FailureCode::LimitExceeded)
    }

    /// Renders a page on a white background, as large as `bounds` allow.
    pub(crate) fn render(
        &self,
        page: PageIndex,
        bounds: Dimensions,
    ) -> Result<RgbaImage, FailureCode> {
        let page = usize::try_from(page.get())
            .ok()
            .and_then(|index| self.0.pages().get(index))
            .ok_or(FailureCode::Internal)?;
        let (page_width, page_height) = page.render_dimensions();
        let (width, height) = fill((page_width, page_height), bounds)?;
        let settings = PixmapSettings {
            x_scale: (f32::from(width) + ROUNDING_MARGIN) / page_width,
            y_scale: (f32::from(height) + ROUNDING_MARGIN) / page_height,
            bg_color: WHITE,
        };
        // The cache is not kept between pages because it never shrinks.
        let pixmap = hayro::render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &settings,
        );
        // The page is opaque, so premultiplied and straight alpha are the same.
        Dimensions::new(pixmap.width().into(), pixmap.height().into())
            .ok()
            .filter(|size| size.fits_within(bounds))
            .and_then(|size| RgbaImage::new(size, pixmap.data_as_u8_slice().to_vec()).ok())
            .ok_or(FailureCode::Internal)
    }
}

/// Scales a page size to fill `bounds`, keeping its proportions.
fn fill((width, height): (f32, f32), bounds: Dimensions) -> Result<(u16, u16), FailureCode> {
    let valid = |side: f32| side.is_finite() && side > 0.0;
    if !valid(width) || !valid(height) {
        return Err(FailureCode::MalformedDocument);
    }
    let side = |side: u32| u16::try_from(side).map_err(|_| FailureCode::Internal);
    let (max_width, max_height) = (side(bounds.width())?, side(bounds.height())?);
    let scale = (f32::from(max_width) / width).min(f32::from(max_height) / height);
    Ok((
        to_pixels(width * scale, max_width),
        to_pixels(height * scale, max_height),
    ))
}

/// Rounds a length to whole pixels, from 1 to `limit`.
#[expect(
    clippy::as_conversions,
    reason = "floats have no `TryFrom`, and this cast saturates and maps NaN to 0"
)]
fn to_pixels(length: f32, limit: u16) -> u16 {
    (length.round() as u16).clamp(1, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill_within(page: (f32, f32), bounds: (u32, u32)) -> Result<(u16, u16), FailureCode> {
        fill(page, Dimensions::new(bounds.0, bounds.1).unwrap())
    }

    #[test]
    fn fill_keeps_proportions() {
        assert_eq!(fill_within((200.0, 100.0), (100, 100)), Ok((100, 50)));
        assert_eq!(fill_within((200.0, 100.0), (4000, 1000)), Ok((2000, 1000)));
        assert_eq!(fill_within((612.0, 792.0), (1224, 9999)), Ok((1224, 1584)));
    }

    #[test]
    fn fill_handles_extreme_pages() {
        assert_eq!(fill_within((1e9, 1.0), (100, 100)), Ok((100, 1)));
        assert_eq!(fill_within((1e-9, 1e-9), (100, 100)), Ok((100, 100)));
        for side in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(
                fill_within((side, 1.0), (100, 100)),
                Err(FailureCode::MalformedDocument)
            );
        }
    }
}
