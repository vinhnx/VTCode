//! Length-delimited JSON-RPC frame transport.
use std::io;

use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use super::{MAX_FRAME_BYTES, ProtocolError};

/// Reads bounded JSON-RPC lines and keeps a partial line between calls.
///
/// [`FrameReader::read`] is cancel safe: a caller may drop the future, for
/// example in `tokio::select!`, and the next call continues the same line.
#[derive(Debug)]
pub struct FrameReader<R> {
    reader: R,
    partial: Vec<u8>,
}

impl<R> FrameReader<R>
where
    R: AsyncBufRead + Unpin,
{
    /// Read lines from `reader`.
    pub fn new(reader: R) -> Self {
        Self { reader, partial: Vec::new() }
    }

    /// Read the next line. A final unterminated line is accepted at EOF.
    pub async fn read(&mut self) -> io::Result<Option<Vec<u8>>> {
        read_frame_into(&mut self.reader, &mut self.partial).await
    }
}

/// Read one bounded JSON-RPC line. A final unterminated line is accepted at EOF.
///
/// Dropping the future loses the part of the line already read. Use
/// [`FrameReader`] when the read can be cancelled.
pub async fn read_frame<R>(reader: &mut R) -> io::Result<Option<Vec<u8>>>
where
    R: AsyncBufRead + Unpin,
{
    read_frame_into(reader, &mut Vec::new()).await
}

/// Accumulate one line in `frame`, which survives cancellation because no
/// await separates consuming bytes from storing them.
async fn read_frame_into<R>(reader: &mut R, frame: &mut Vec<u8>) -> io::Result<Option<Vec<u8>>>
where
    R: AsyncBufRead + Unpin,
{
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return if frame.is_empty() {
                Ok(None)
            } else {
                Ok(Some(std::mem::take(frame)))
            };
        }

        let newline = available.iter().position(|byte| *byte == b'\n');
        let take = newline.map_or(available.len(), |index| index + 1);
        let content_end = if newline.is_some() && available.get(take.saturating_sub(1)) == Some(&b'\n') {
            take.saturating_sub(1)
        } else {
            take
        };
        let content_end = if content_end > 0 && available.get(content_end.saturating_sub(1)) == Some(&b'\r') {
            content_end.saturating_sub(1)
        } else {
            content_end
        };

        if frame.len().saturating_add(content_end) > MAX_FRAME_BYTES {
            reader.consume(take);
            frame.clear();
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                ProtocolError::FrameTooLarge { limit: MAX_FRAME_BYTES },
            ));
        }
        let content = available
            .get(..content_end)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid buffered frame boundary"))?;
        frame.extend_from_slice(content);
        reader.consume(take);

        if newline.is_some() {
            return Ok(Some(std::mem::take(frame)));
        }
    }
}

/// Write one compact JSON-RPC line and flush it to the client.
pub async fn write_frame<W, T>(writer: &mut W, message: &T) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut encoded = serde_json::to_vec(message).map_err(io::Error::other)?;
    if encoded.len() > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            ProtocolError::FrameTooLarge { limit: MAX_FRAME_BYTES },
        ));
    }
    // One write per frame: an unbuffered stdout crosses to a blocking thread
    // for every call.
    encoded.push(b'\n');
    writer.write_all(&encoded).await?;
    writer.flush().await
}
