//! Relay frames: `type:u8 | len:u32 BE | payload`, payload at most
//! [`MAX_PAYLOAD`] bytes. Pure: encode into a byte vector, decode from a
//! buffer the caller fills.

/// Largest payload either side sends or accepts.
pub const MAX_PAYLOAD: usize = 64 * 1024;
const HEADER: usize = 5;

/// client → app: stdin bytes.
pub const STDIN: u8 = 0x01;
/// client → app: stdin closed.
pub const STDIN_EOF: u8 = 0x02;
/// client → app: `INT` / `TERM` / `HUP` the client process received.
pub const SIGNAL: u8 = 0x03;
/// app → client: child stdout bytes.
pub const STDOUT: u8 = 0x11;
/// app → client: child stderr bytes.
pub const STDERR: u8 = 0x12;
/// app → client: `{"code":n|null,"signal":"…"|null}`; the app closes after it.
pub const EXIT: u8 = 0x13;
/// app → client: `not_found` / `batch_refused` / `exec_failed`; the app closes after it.
pub const SPAWN_FAILED: u8 = 0x14;

#[derive(Debug, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub payload: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FrameError {
    /// A type this side never accepts from the peer.
    UnknownType(u8),
    /// A length over [`MAX_PAYLOAD`].
    TooLong(usize),
}

/// One frame on the wire. Callers split data into payloads of at most
/// [`MAX_PAYLOAD`] bytes first (see [`chunks`]).
pub fn encode(kind: u8, payload: &[u8]) -> Vec<u8> {
    debug_assert!(payload.len() <= MAX_PAYLOAD);
    let mut out = Vec::with_capacity(HEADER + payload.len());
    out.push(kind);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

/// `data` cut into frame-sized payloads.
pub fn chunks(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.chunks(MAX_PAYLOAD)
}

/// Take one client frame off the front of `buf`. `Ok(None)` = not complete yet
/// (read more). The header is checked as soon as it is there, so a bad type or
/// length is refused before its payload is buffered.
pub fn decode_client(buf: &mut Vec<u8>) -> Result<Option<Frame>, FrameError> {
    decode(buf, &[STDIN, STDIN_EOF, SIGNAL])
}

/// [`decode_client`] for the app's frames (the relay client side, and tests).
#[cfg(test)]
pub fn decode_app(buf: &mut Vec<u8>) -> Result<Option<Frame>, FrameError> {
    decode(buf, &[STDOUT, STDERR, EXIT, SPAWN_FAILED])
}

fn decode(buf: &mut Vec<u8>, accepted: &[u8]) -> Result<Option<Frame>, FrameError> {
    let Some(&kind) = buf.first() else { return Ok(None) };
    if !accepted.contains(&kind) {
        return Err(FrameError::UnknownType(kind));
    }
    if buf.len() < HEADER {
        return Ok(None);
    }
    let len = u32::from_be_bytes([buf[1], buf[2], buf[3], buf[4]]) as usize;
    if len > MAX_PAYLOAD {
        return Err(FrameError::TooLong(len));
    }
    if buf.len() < HEADER + len {
        return Ok(None);
    }
    let payload = buf[HEADER..HEADER + len].to_vec();
    buf.drain(..HEADER + len);
    Ok(Some(Frame { kind, payload }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_partial_reads() {
        let mut wire = encode(STDIN, b"hello");
        wire.extend(encode(STDIN_EOF, b""));
        // Fed one byte at a time, frames come out only when complete.
        let mut buf = Vec::new();
        let mut got = Vec::new();
        for b in wire {
            buf.push(b);
            while let Some(f) = decode_client(&mut buf).unwrap() {
                got.push(f);
            }
        }
        assert_eq!(
            got,
            vec![
                Frame { kind: STDIN, payload: b"hello".to_vec() },
                Frame { kind: STDIN_EOF, payload: vec![] },
            ]
        );
        assert!(buf.is_empty());
    }

    // The wire bytes `sidecar-proxy/relay.test.mjs` pins for the JS side.
    #[test]
    fn wire_layout_matches_the_relay_client() {
        assert_eq!(encode(SIGNAL, b"TERM"), vec![0x03, 0, 0, 0, 4, b'T', b'E', b'R', b'M']);
        assert_eq!(encode(STDIN_EOF, b""), vec![0x02, 0, 0, 0, 0]);
    }

    #[test]
    fn unknown_type_is_refused_on_its_first_byte() {
        assert_eq!(decode_client(&mut vec![0x11]), Err(FrameError::UnknownType(0x11)));
        assert_eq!(decode_client(&mut vec![0x7f, 0, 0]), Err(FrameError::UnknownType(0x7f)));
        assert_eq!(decode_app(&mut vec![STDIN]), Err(FrameError::UnknownType(STDIN)));
    }

    #[test]
    fn oversized_payload_is_refused_from_the_header() {
        let mut buf = vec![STDIN];
        buf.extend_from_slice(&((MAX_PAYLOAD + 1) as u32).to_be_bytes());
        assert_eq!(decode_client(&mut buf), Err(FrameError::TooLong(MAX_PAYLOAD + 1)));
        let mut ok = encode(STDIN, &vec![7u8; MAX_PAYLOAD]);
        assert_eq!(decode_client(&mut ok).unwrap().unwrap().payload.len(), MAX_PAYLOAD);
    }

    #[test]
    fn chunks_respect_the_cap() {
        let data = vec![1u8; MAX_PAYLOAD * 2 + 3];
        let sizes: Vec<usize> = chunks(&data).map(<[u8]>::len).collect();
        assert_eq!(sizes, vec![MAX_PAYLOAD, MAX_PAYLOAD, 3]);
    }
}
