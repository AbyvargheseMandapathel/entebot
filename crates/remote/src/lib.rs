//! KochuKunj Remote core: identity, framing and authentication. No sockets here, so every
//! transport (WebRTC, relay, loopback test) shares the same logic.
pub mod auth;
pub mod frame;
pub mod identity;
pub mod ticket;
pub mod secure;
pub mod rpc;
pub mod secret;
pub mod transport;
