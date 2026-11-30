//! Frames: a little-endian u32 length, then that many bytes of postcard. Anything a frame
//! reader doesn't like (too long, undecodable, cut short) ends the connection.

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The largest frame except `LoadComponent`: 1 MiB of payload plus room for the rest of the
/// message, so a full-size storage value or HTTP request body still fits.
pub(crate) const MAX_FRAME: usize = (1 << 20) + (64 << 10);

/// The largest `LoadComponent` frame: the component size cap plus room for the digest.
pub(crate) fn max_load_frame() -> usize {
    runewatt_pkg::ShapeLimits::default().max_component_bytes + (64 << 10)
}

/// The largest HTTP response a plugin may be given (the Response size setting's top, 256 MiB).
pub(crate) const MAX_HTTP_RESPONSE: usize = 256 << 20;

/// The largest `HostReply` frame: the largest HTTP response plus room for its headers. Only
/// the server sends these, so the worker can take them this large; the worker's own frames
/// stay at [`MAX_FRAME`].
pub(crate) const MAX_REPLY_FRAME: usize = MAX_HTTP_RESPONSE + (1 << 20);

/// The largest frame the worker reads from the server.
pub(crate) fn max_to_worker_frame() -> usize {
    max_load_frame().max(MAX_REPLY_FRAME)
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum FrameError {
    #[error("connection closed")]
    Closed,
    #[error("frame of {0} bytes is over the {1}-byte limit")]
    TooLarge(usize, usize),
    #[error("undecodable frame: {0}")]
    Decode(postcard::Error),
    #[error("could not encode frame: {0}")]
    Encode(postcard::Error),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

/// `msg` as one frame (length prefix included), refused if its payload is over `max`.
pub(crate) fn encode<T: Serialize>(msg: &T, max: usize) -> Result<Vec<u8>, FrameError> {
    let mut bytes = vec![0; 4];
    bytes = postcard::to_extend(msg, bytes).map_err(FrameError::Encode)?;
    let len = bytes.len() - 4;
    if len > max {
        return Err(FrameError::TooLarge(len, max));
    }
    bytes[..4].copy_from_slice(&(len as u32).to_le_bytes());
    Ok(bytes)
}

/// Read one frame's payload. The length is checked before anything is allocated.
pub(crate) async fn read_payload<R: AsyncRead + Unpin>(r: &mut R, max: usize) -> Result<Vec<u8>, FrameError> {
    let mut len = [0; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Err(FrameError::Closed),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > max {
        return Err(FrameError::TooLarge(len, max));
    }
    let mut payload = vec![0; len];
    r.read_exact(&mut payload).await?;
    Ok(payload)
}

/// Decode a payload. Trailing bytes are an error too: a frame holds exactly one message.
pub(crate) fn decode<T: DeserializeOwned>(payload: &[u8]) -> Result<T, FrameError> {
    let (msg, rest) = postcard::take_from_bytes(payload).map_err(FrameError::Decode)?;
    if !rest.is_empty() {
        return Err(FrameError::Decode(postcard::Error::DeserializeBadEncoding));
    }
    Ok(msg)
}

/// Read and decode one frame.
pub(crate) async fn read_frame<R: AsyncRead + Unpin, T: DeserializeOwned>(
    r: &mut R,
    max: usize,
) -> Result<(T, usize), FrameError> {
    let payload = read_payload(r, max).await?;
    Ok((decode(&payload)?, payload.len()))
}

/// Write already encoded frames as they come until the channel closes or a write fails. Each
/// frame is dropped once written, which is how the server counts what's still queued.
pub(crate) async fn write_all<W: AsyncWrite + Unpin, F: AsRef<[u8]>>(
    mut w: W,
    mut frames: tokio::sync::mpsc::UnboundedReceiver<F>,
) -> std::io::Result<()> {
    while let Some(frame) = frames.recv().await {
        w.write_all(frame.as_ref()).await?;
        w.flush().await?;
        drop(frame);
    }
    w.shutdown().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_frame_round_trips() {
        let msg = (7u64, "hello".to_string(), vec![1u8, 2, 3]);
        let bytes = encode(&msg, MAX_FRAME).unwrap();
        assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize, bytes.len() - 4);
        let mut r = &bytes[..];
        let (back, len): ((u64, String, Vec<u8>), usize) = read_frame(&mut r, MAX_FRAME).await.unwrap();
        assert_eq!(back, msg);
        assert_eq!(len, bytes.len() - 4);
        assert!(matches!(read_frame::<_, u64>(&mut r, MAX_FRAME).await, Err(FrameError::Closed)));
    }

    #[tokio::test]
    async fn oversize_frames_are_refused_both_ways() {
        let big = vec![0u8; MAX_FRAME + 1];
        assert!(matches!(encode(&big, MAX_FRAME), Err(FrameError::TooLarge(_, MAX_FRAME))));
        // Only the length prefix is read: nothing is allocated for the claimed size.
        let prefix = ((MAX_FRAME + 1) as u32).to_le_bytes();
        let mut r = &prefix[..];
        match read_payload(&mut r, MAX_FRAME).await {
            Err(FrameError::TooLarge(n, max)) => assert_eq!((n, max), (MAX_FRAME + 1, MAX_FRAME)),
            other => panic!("{other:?}"),
        }
        // A component fits under the larger LoadComponent cap, which is the component size cap.
        assert!(max_load_frame() > runewatt_pkg::ShapeLimits::default().max_component_bytes);
        assert!(encode(&big, max_load_frame()).is_ok());
    }

    #[tokio::test]
    async fn undecodable_and_short_frames_are_errors() {
        // A bool can only be 0 or 1.
        let mut r: &[u8] = &[1, 0, 0, 0, 7];
        assert!(matches!(read_frame::<_, bool>(&mut r, MAX_FRAME).await, Err(FrameError::Decode(_))));
        // Trailing bytes after the message.
        let mut r: &[u8] = &[2, 0, 0, 0, 1, 1];
        assert!(matches!(read_frame::<_, bool>(&mut r, MAX_FRAME).await, Err(FrameError::Decode(_))));
        // The payload is shorter than its length says.
        let mut r: &[u8] = &[9, 0, 0, 0, 1];
        assert!(matches!(read_frame::<_, bool>(&mut r, MAX_FRAME).await, Err(FrameError::Io(_))));
    }
}
