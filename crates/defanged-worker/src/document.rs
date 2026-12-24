//! Format detection and the operations common to all documents.

use defanged_ipc::{Dimensions, FailureCode, PageCount, PageIndex, RgbaImage};
use image::ImageFormat;

use crate::pdf::PdfDocument;
use crate::picture::Picture;

/// PDF readers accept unrelated data before the header, up to this many bytes.
const PDF_HEADER_RANGE: usize = 1024;

pub(crate) enum Document {
    Pdf(PdfDocument),
    Picture(Picture),
}

impl Document {
    /// Opens a document. The format comes from its content, never its name.
    pub(crate) fn open(data: Vec<u8>) -> Result<Self, FailureCode> {
        match image::guess_format(&data) {
            Ok(
                format @ (ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::Gif
                | ImageFormat::WebP),
            ) => Picture::open(&data, format).map(Self::Picture),
            _ if has_pdf_header(&data) => PdfDocument::open(data).map(Self::Pdf),
            _ => Err(FailureCode::UnsupportedFormat),
        }
    }

    pub(crate) fn page_count(&self) -> Result<PageCount, FailureCode> {
        match self {
            Self::Pdf(pdf) => pdf.page_count(),
            Self::Picture(_) => PageCount::new(1).map_err(|_| FailureCode::Internal),
        }
    }

    /// Renders a page within `bounds`. PDF pages fill them, because they can be
    /// drawn at any size. Images are never enlarged.
    pub(crate) fn render(
        &self,
        page: PageIndex,
        bounds: Dimensions,
    ) -> Result<RgbaImage, FailureCode> {
        match self {
            Self::Pdf(pdf) => pdf.render(page, bounds),
            Self::Picture(picture) => picture.render(bounds),
        }
    }
}

fn has_pdf_header(data: &[u8]) -> bool {
    data.windows(5)
        .take(PDF_HEADER_RANGE)
        .any(|bytes| bytes == b"%PDF-")
}
