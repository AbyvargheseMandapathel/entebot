//! Framing for the four ordered Team API channels: `[channel u8][len u32 BE][payload]`.

pub const MAX_PAYLOAD: usize = 1 << 20; // larger things (files) are chunked by the caller

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Channel { Rpc = 0, Events = 1, Files = 2, Desktop = 3 }

impl Channel {
    fn from_u8(b: u8) -> Option<Self> {
        Some(match b { 0 => Channel::Rpc, 1 => Channel::Events, 2 => Channel::Files, 3 => Channel::Desktop, _ => return None })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame { pub channel: Channel, pub payload: Vec<u8> }

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FrameError {
    #[error("unknown channel {0}")]
    BadChannel(u8),
    #[error("payload of {0} bytes is too large")]
    TooLarge(usize),
}

impl Frame {
    pub fn new(channel: Channel, payload: impl Into<Vec<u8>>) -> Self { Frame { channel, payload: payload.into() } }
    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        if self.payload.len() > MAX_PAYLOAD { return Err(FrameError::TooLarge(self.payload.len())); }
        let mut v = Vec::with_capacity(5 + self.payload.len());
        v.push(self.channel as u8);
        v.extend_from_slice(&(self.payload.len() as u32).to_be_bytes());
        v.extend_from_slice(&self.payload);
        Ok(v)
    }
}

/// Incremental decoder: push bytes as they arrive, pull whole frames. After an error the
/// stream is unusable and the connection must be closed.
#[derive(Default)]
pub struct Decoder { buf: Vec<u8> }

impl Decoder {
    pub fn push(&mut self, bytes: &[u8]) { self.buf.extend_from_slice(bytes); }
    pub fn next_frame(&mut self) -> Result<Option<Frame>, FrameError> {
        if self.buf.len() < 5 { return Ok(None); }
        let channel = Channel::from_u8(self.buf[0]).ok_or(FrameError::BadChannel(self.buf[0]))?;
        let len = u32::from_be_bytes([self.buf[1], self.buf[2], self.buf[3], self.buf[4]]) as usize;
        if len > MAX_PAYLOAD { return Err(FrameError::TooLarge(len)); }
        if self.buf.len() < 5 + len { return Ok(None); }
        let payload = self.buf[5..5 + len].to_vec();
        self.buf.drain(..5 + len);
        Ok(Some(Frame { channel, payload }))
    }
}
