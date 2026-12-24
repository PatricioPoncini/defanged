//! Message encoding and decoding.

use std::io::{self, Read, Write};

use crate::types::{Dimensions, FailureCode, InvalidValue, PageCount, PageIndex, RgbaImage};

const TAG_READY: u8 = 0x01;
const TAG_OPENED: u8 = 0x02;
const TAG_PAGE: u8 = 0x03;
const TAG_FAILED: u8 = 0x04;
const TAG_RENDER: u8 = 0x81;

/// Why a message could not be decoded. The peer must not be trusted afterwards.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DecodeError {
    /// The message type is unknown or not valid in this direction.
    #[error("unknown message tag {0:#04x}")]
    UnknownTag(u8),
    /// The failure code is unknown.
    #[error("unknown failure code {0:#04x}")]
    UnknownFailureCode(u8),
    /// A field is outside the protocol limits.
    #[error(transparent)]
    InvalidValue(#[from] InvalidValue),
    /// The stream ended in the middle of a message.
    #[error("message is truncated")]
    Truncated,
    /// Reading from the stream failed.
    #[error("could not read message")]
    Io(#[source] io::Error),
}

/// Message from the worker to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerEvent {
    /// The sandbox is fully active. Always the first message on success.
    Ready,
    /// The document was opened.
    Opened(PageCount),
    /// A requested page was rendered.
    Page {
        /// The page that was rendered.
        index: PageIndex,
        /// Its pixels.
        image: RgbaImage,
    },
    /// The worker could not complete the operation.
    Failed(FailureCode),
}

impl WorkerEvent {
    /// Reads one event, or `None` if the stream ended between messages.
    ///
    /// Reads no bytes past the end of the event.
    ///
    /// # Errors
    ///
    /// Returns a [`DecodeError`] if the event is invalid, truncated or could
    /// not be read. The stream must not be used afterwards.
    pub fn read_from(reader: &mut impl Read) -> Result<Option<Self>, DecodeError> {
        let Some(tag) = read_tag(reader)? else {
            return Ok(None);
        };
        Ok(Some(match tag {
            TAG_READY => Self::Ready,
            TAG_OPENED => Self::Opened(PageCount::new(read_u32(reader)?)?),
            TAG_PAGE => {
                let index = PageIndex::new(read_u32(reader)?)?;
                let dimensions = read_dimensions(reader)?;
                let image = RgbaImage::new(dimensions, read_pixels(reader, dimensions)?)?;
                Self::Page { index, image }
            }
            TAG_FAILED => {
                let [code] = read_array(reader)?;
                Self::Failed(
                    FailureCode::from_byte(code).ok_or(DecodeError::UnknownFailureCode(code))?,
                )
            }
            other => return Err(DecodeError::UnknownTag(other)),
        }))
    }

    /// Writes the event. Does not flush.
    ///
    /// # Errors
    ///
    /// Returns any error reported by `writer`.
    pub fn write_to(&self, writer: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Ready => writer.write_all(&[TAG_READY]),
            Self::Opened(count) => {
                writer.write_all(&[TAG_OPENED])?;
                write_u32(writer, count.get())
            }
            Self::Page { index, image } => {
                writer.write_all(&[TAG_PAGE])?;
                write_u32(writer, index.get())?;
                write_dimensions(writer, image.dimensions())?;
                writer.write_all(image.pixels())
            }
            Self::Failed(code) => writer.write_all(&[TAG_FAILED, code.to_byte()]),
        }
    }
}

/// Request from the UI to render a page. The only message the worker accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderRequest {
    /// The page to render.
    pub page: PageIndex,
    /// The rendered page must fit within this size.
    pub bounds: Dimensions,
}

impl RenderRequest {
    /// Reads one request, or `None` if the stream ended between messages.
    ///
    /// Reads no bytes past the end of the request.
    ///
    /// # Errors
    ///
    /// Returns a [`DecodeError`] if the request is invalid, truncated or could
    /// not be read. The stream must not be used afterwards.
    pub fn read_from(reader: &mut impl Read) -> Result<Option<Self>, DecodeError> {
        match read_tag(reader)? {
            None => Ok(None),
            Some(TAG_RENDER) => Ok(Some(Self {
                page: PageIndex::new(read_u32(reader)?)?,
                bounds: read_dimensions(reader)?,
            })),
            Some(other) => Err(DecodeError::UnknownTag(other)),
        }
    }

    /// Writes the request. Does not flush.
    ///
    /// # Errors
    ///
    /// Returns any error reported by `writer`.
    pub fn write_to(&self, writer: &mut impl Write) -> io::Result<()> {
        writer.write_all(&[TAG_RENDER])?;
        write_u32(writer, self.page.get())?;
        write_dimensions(writer, self.bounds)
    }
}

/// Reads a tag, treating the end of the stream as a clean close.
fn read_tag(reader: &mut impl Read) -> Result<Option<u8>, DecodeError> {
    match read_array(reader) {
        Ok([tag]) => Ok(Some(tag)),
        // A one-byte read can only be truncated if there was nothing to read.
        Err(DecodeError::Truncated) => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_array<const N: usize>(reader: &mut impl Read) -> Result<[u8; N], DecodeError> {
    let mut bytes = [0; N];
    reader
        .read_exact(&mut bytes)
        .map_err(|error| match error.kind() {
            io::ErrorKind::UnexpectedEof => DecodeError::Truncated,
            _ => DecodeError::Io(error),
        })?;
    Ok(bytes)
}

fn read_u32(reader: &mut impl Read) -> Result<u32, DecodeError> {
    read_array(reader).map(u32::from_le_bytes)
}

fn read_dimensions(reader: &mut impl Read) -> Result<Dimensions, DecodeError> {
    let width = read_u32(reader)?;
    let height = read_u32(reader)?;
    Ok(Dimensions::new(width, height)?)
}

fn read_pixels(reader: &mut impl Read, dimensions: Dimensions) -> Result<Vec<u8>, DecodeError> {
    let expected = u64::try_from(dimensions.byte_len()).map_err(|_| InvalidValue::Dimensions)?;
    let pixels = read_up_to(reader, expected).map_err(DecodeError::Io)?;
    if pixels.len() == dimensions.byte_len() {
        Ok(pixels)
    } else {
        Err(DecodeError::Truncated)
    }
}

/// Reads until `limit` bytes or the end of the stream. The buffer is not
/// reserved up front, so a peer that claims a large image and sends little data
/// costs little memory.
fn read_up_to(reader: &mut impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn write_u32(writer: &mut impl Write, value: u32) -> io::Result<()> {
    writer.write_all(&value.to_le_bytes())
}

fn write_dimensions(writer: &mut impl Write, dimensions: Dimensions) -> io::Result<()> {
    write_u32(writer, dimensions.width())?;
    write_u32(writer, dimensions.height())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_follows_received_data_not_the_claimed_size() {
        let data = [0; 100];
        let bytes = read_up_to(&mut data.as_slice(), 128 * 1024 * 1024).unwrap();
        assert_eq!(bytes.len(), data.len());
        assert!(bytes.capacity() <= 4096, "reserved {}", bytes.capacity());
    }
}
