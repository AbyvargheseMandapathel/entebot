//! Wire types carried inside encrypted records. JSON on the `rpc` and `events` channels.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Phone -> host on `rpc`. `path` is a local API path such as `/api/agents`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RpcRequest { pub id: u64, pub method: String, pub path: String, #[serde(default)] pub body: Option<Value> }

/// Host -> phone on `rpc`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RpcResponse { pub id: u64, pub status: u16, pub body: Value }

/// Host -> phone on `events`. `seq` counts events sent to this phone on this connection.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct EventEnvelope { pub seq: u64, pub event: Value }
