// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Framing of the messages after the handshake.
//!
//! Each message is one frame: its length in bytes as 32 bit little endian,
//! followed by the message as UTF-8 JSON. The reader checks the length before
//! it reads the content, so it never buffers more than the limit.
//!
//! [`FrameReader`] reads frames cancel-safe, for use in `tokio::select!`
//! while the same connection also writes.

use std::{fmt, io};

use netmorph_i18n::tr;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

/// Largest message the service accepts from a client: 1 MiB.
pub const MAX_CLIENT_MESSAGE: usize = 1 << 20;

/// Largest message a client accepts from the service: 16 MiB.
pub const MAX_SERVICE_MESSAGE: usize = 16 << 20;

/// Why a frame could not be read.
#[derive(Debug)]
pub enum FrameError {
    /// The stream failed.
    Io(io::Error),
    /// The stream ended inside a frame.
    Truncated,
    /// The announced length exceeds the limit of the reader.
    TooLarge {
        /// Announced length.
        len: usize,
        /// Limit of the reader.
        max: usize,
    },
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Truncated => f.write_str(tr!("connection.the-connection-ended-inside-a")),
            Self::TooLarge { len, max } => {
                f.write_str(&tr!("connection.message-of-bytes-exceeds-the", len, max))
            }
        }
    }
}

impl std::error::Error for FrameError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Truncated | Self::TooLarge { .. } => None,
        }
    }
}

impl From<io::Error> for FrameError {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            Self::Truncated
        } else {
            Self::Io(error)
        }
    }
}

/// Reads one frame of at most `max` bytes.
///
/// Returns `None` if the stream ends cleanly before a new frame.
pub async fn read_frame<R>(reader: &mut R, max: usize) -> Result<Option<Vec<u8>>, FrameError>
where
    R: AsyncRead + Unpin + ?Sized,
{
    let mut header = [0; 4];
    let mut filled = 0;
    while filled < header.len() {
        match reader.read(&mut header[filled..]).await? {
            0 if filled == 0 => return Ok(None),
            0 => return Err(FrameError::Truncated),
            n => filled += n,
        }
    }
    let len = usize::try_from(u32::from_le_bytes(header)).unwrap_or(usize::MAX);
    if len > max {
        return Err(FrameError::TooLarge { len, max });
    }
    let mut content = vec![0; len];
    reader.read_exact(&mut content).await?;
    Ok(Some(content))
}

/// Reads frames through a buffer of its own, so that a read can be dropped
/// at any await point without losing data.
#[derive(Debug)]
pub struct FrameReader {
    max: usize,
    buffer: Vec<u8>,
}

/// Bytes read from the stream at once.
const CHUNK: usize = 8 * 1024;

impl FrameReader {
    /// A reader for frames of at most `max` bytes.
    pub fn new(max: usize) -> Self {
        Self {
            max,
            buffer: Vec::new(),
        }
    }

    /// Reads the next frame. Returns `None` if the stream ends cleanly
    /// between frames.
    ///
    /// Cancel-safe: if the future is dropped before it completes, no data is
    /// lost and the next call goes on where this one stopped. After an error
    /// the reader must not be used again.
    pub async fn read<R>(&mut self, reader: &mut R) -> Result<Option<Vec<u8>>, FrameError>
    where
        R: AsyncRead + Unpin + ?Sized,
    {
        loop {
            if let Some(frame) = self.take_frame()? {
                return Ok(Some(frame));
            }
            let mut chunk = [0; CHUNK];
            // The only await point. `read` itself is cancel-safe, and the
            // bytes go into the buffer before the next await.
            let n = reader.read(&mut chunk).await?;
            if n == 0 {
                return if self.buffer.is_empty() {
                    Ok(None)
                } else {
                    Err(FrameError::Truncated)
                };
            }
            self.buffer.extend_from_slice(&chunk[..n]);
        }
    }

    fn take_frame(&mut self) -> Result<Option<Vec<u8>>, FrameError> {
        let Some(header) = self.buffer.first_chunk::<4>() else {
            return Ok(None);
        };
        let len = usize::try_from(u32::from_le_bytes(*header)).unwrap_or(usize::MAX);
        if len > self.max {
            return Err(FrameError::TooLarge { len, max: self.max });
        }
        if self.buffer.len() < 4 + len {
            return Ok(None);
        }
        let content = self.buffer[4..4 + len].to_vec();
        self.buffer.drain(..4 + len);
        Ok(Some(content))
    }
}

/// Writes one frame and flushes the stream.
pub async fn write_frame<W>(writer: &mut W, content: &[u8]) -> io::Result<()>
where
    W: AsyncWrite + Unpin + ?Sized,
{
    let len = u32::try_from(content.len()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            tr!("connection.message-too-large"),
        )
    })?;
    let mut frame = Vec::with_capacity(4 + content.len());
    frame.extend_from_slice(&len.to_le_bytes());
    frame.extend_from_slice(content);
    writer.write_all(&frame).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_round_trip_and_end_cleanly() {
        let (mut a, mut b) = tokio::io::duplex(64);
        write_frame(&mut a, b"{}").await.unwrap();
        write_frame(&mut a, b"[1,2]").await.unwrap();
        drop(a);
        assert_eq!(read_frame(&mut b, 16).await.unwrap().unwrap(), b"{}");
        assert_eq!(read_frame(&mut b, 16).await.unwrap().unwrap(), b"[1,2]");
        assert!(read_frame(&mut b, 16).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn buffered_reader_splits_and_joins_frames() {
        let mut out = Vec::new();
        write_frame(&mut out, b"{}").await.unwrap();
        write_frame(&mut out, b"[1,2]").await.unwrap();
        let mut reader = FrameReader::new(16);
        let mut input: &[u8] = &out;
        assert_eq!(reader.read(&mut input).await.unwrap().unwrap(), b"{}");
        assert_eq!(reader.read(&mut input).await.unwrap().unwrap(), b"[1,2]");
        assert!(reader.read(&mut input).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn buffered_reader_survives_a_dropped_read() {
        let (mut a, mut b) = tokio::io::duplex(64);
        let mut reader = FrameReader::new(16);
        tokio::io::AsyncWriteExt::write_all(&mut a, b"\x05\x00\x00\x00ab")
            .await
            .unwrap();
        // The frame is incomplete, so the read waits and is dropped.
        let attempt =
            tokio::time::timeout(std::time::Duration::from_millis(10), reader.read(&mut b)).await;
        assert!(attempt.is_err());
        tokio::io::AsyncWriteExt::write_all(&mut a, b"cde")
            .await
            .unwrap();
        assert_eq!(reader.read(&mut b).await.unwrap().unwrap(), b"abcde");
    }

    #[tokio::test]
    async fn buffered_reader_refuses_large_and_truncated_frames() {
        let mut large: &[u8] = &17u32.to_le_bytes();
        assert!(matches!(
            FrameReader::new(16).read(&mut large).await,
            Err(FrameError::TooLarge { len: 17, max: 16 })
        ));
        let mut half: &[u8] = b"\x05\x00\x00\x00ab";
        assert!(matches!(
            FrameReader::new(16).read(&mut half).await,
            Err(FrameError::Truncated)
        ));
    }

    #[tokio::test]
    async fn length_is_little_endian() {
        let mut out = Vec::new();
        write_frame(&mut out, b"abc").await.unwrap();
        assert_eq!(out, b"\x03\x00\x00\x00abc");
    }

    #[tokio::test]
    async fn too_large_frame_is_refused_before_reading_content() {
        // Only the header is sent; reading the content would wait forever.
        let (mut a, mut b) = tokio::io::duplex(64);
        tokio::io::AsyncWriteExt::write_all(&mut a, &17u32.to_le_bytes())
            .await
            .unwrap();
        let error = read_frame(&mut b, 16).await.unwrap_err();
        assert!(matches!(error, FrameError::TooLarge { len: 17, max: 16 }));
    }

    #[tokio::test]
    async fn end_inside_header_or_content_is_truncated() {
        let mut half_header: &[u8] = b"\x05\x00";
        assert!(matches!(
            read_frame(&mut half_header, 16).await,
            Err(FrameError::Truncated)
        ));
        let mut half_content: &[u8] = b"\x05\x00\x00\x00ab";
        assert!(matches!(
            read_frame(&mut half_content, 16).await,
            Err(FrameError::Truncated)
        ));
    }
}
