//! Content-Length framing for local IDE subprocesses.

use std::io;

use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const MAX_HEADERS: u64 = 8 * 1024;
const MAX_MESSAGE: usize = 32 * 1024 * 1024;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(crate) async fn read_message(
    reader: &mut (impl AsyncBufRead + Unpin),
) -> io::Result<Option<Value>> {
    let mut header = Vec::new();
    let mut length = None;
    let mut remaining = MAX_HEADERS;
    loop {
        header.clear();
        let received = (&mut *reader)
            .take(remaining)
            .read_until(b'\n', &mut header)
            .await?;
        if received == 0 && remaining == MAX_HEADERS {
            return Ok(None);
        }
        remaining -= received as u64;
        if !header.ends_with(b"\r\n") || remaining == 0 {
            return Err(invalid("IDE message has incomplete or oversized headers"));
        }
        if header == b"\r\n" {
            break;
        }
        let text = std::str::from_utf8(&header[..header.len() - 2])
            .map_err(|_| invalid("IDE message has a non-UTF-8 header"))?;
        let (name, value) = text
            .split_once(':')
            .ok_or_else(|| invalid("IDE message has an invalid header"))?;
        if name.eq_ignore_ascii_case("Content-Length") {
            if length.is_some() {
                return Err(invalid("IDE message has duplicate content lengths"));
            }
            length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| invalid("Invalid IDE message length"))?,
            );
        }
    }
    let length = length
        .filter(|&value| value <= MAX_MESSAGE)
        .ok_or_else(|| invalid("Missing or oversized IDE message length"))?;
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(io::Error::from)
}

pub(crate) async fn write_message(
    writer: &mut (impl AsyncWrite + Unpin),
    value: &Value,
) -> io::Result<()> {
    let body = serde_json::to_vec(value)?;
    if body.len() > MAX_MESSAGE {
        return Err(invalid("Outgoing IDE message is too large"));
    }
    writer
        .write_all(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes())
        .await?;
    writer.write_all(&body).await?;
    writer.flush().await
}
