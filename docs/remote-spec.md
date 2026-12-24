# KochuKunj Remote: phone to desktop (draft v0)

Goal: a Flutter Android app that pairs with a desktop KochuKunj and uses it from anywhere.
Agents, files and the database stay on the desktop. The phone is a client.
Original design; standard primitives only. Do not copy third-party code or wording.

## Parts
| Part | Role | Stack |
|---|---|---|
| Host | Desktop KochuKunj. Owns the host key, serves the Team API | Rust (`crates/`) |
| Account service | Sign-in, host directory, pairing codes, devices, ticket signing | Cloudflare Worker + D1 |
| Signal | Validates tickets, relays WebRTC setup, relays encrypted bytes. No database | Rust, in-memory |
| TURN | NAT fallback for WebRTC | coturn |
| App | Flutter client | Dart, `flutter_webrtc` |

Data never passes through the account service. Signal sees only sizes and timing.

## Identities and keys
- **Host key**: Ed25519 pair, created on first run, private half in the OS credential store.
  `host_id` = random 128-bit id; `host_fp` = SHA-256 of the public key.
- **Device key**: Ed25519 pair made on the phone, private half in the Android Keystore.
- **Account service key**: ES256 signing key; public keys published as JWKS for Signal.

## Pairing (QR)
1. Host (signed in) asks the account service for a pairing code bound to `host_id` + `host_fp`.
   Code: 32 random bytes, one use, expires in 2 minutes; the service stores only its hash.
2. Host shows a QR with `kochukunj://pair?c=<code>&h=<host_id>&f=<host_fp>`.
3. Phone scans, generates its device key, and sends `{code, device_pub, device_name}`.
4. Service checks the code, binds the device to the account, creates a session, returns
   `{session, host directory entry}`. The phone checks that the entry's key hashes to `f`
   and **pins** the host key. Mismatch aborts.
5. Host gets the new device in its Connected devices list; each can be revoked.
   Pairing and revoking are written to the audit log.

## Connection
1. Phone asks the account service for a **ticket** for a host. ES256 JWT, 5 min life, claims:
   `sub` (device), `host`, `role` (`full`), `epoch` (bumped on revoke), `ver`.
2. Phone and host each open `WSS /signal` and send the ticket. Signal checks it with JWKS.
3. Signal relays SDP and ICE, and hands out short-lived TURN credentials and a resume token.
4. WebRTC opens four data channels: `rpc`, `events`, `files`, `desktop`.
5. **Auth transcript** on first message: host sends a nonce; phone signs
   `nonce || ticket_hash || dtls_fp_client || dtls_fp_host` with its device key; host verifies
   the ticket and signature; host signs the same with the host key; phone verifies against the
   pinned key. Nothing is trusted until both signatures pass.
6. If no channel opens in 2 s, the phone requests relay grants and uses the relay (below).
   One path is picked before authentication and never changes mid-session.

## Team API
- `rpc`: request/response, the current REST routes as method names (`agents.list`,
  `messages.send`, `permissions.decide`, `emergency.stop`...). Each is checked against the
  device role. Same as desktop, but sensitive calls need a fresh biometric check on the phone.
- `events`: the current SSE events, plus a sequence number so the phone resumes after a drop.
- `files`: attachment upload and download in chunks.
- `desktop`: reserved (browser previews).
- Framing: 1 byte channel, 4 byte length, payload; JSON for text, binary chunks for files.

## Direct path (WebRTC)
- The phone sends `{"t":"rtc_offer","sdp":...}` to the host through Signal's normal message
  forwarding; the host answers `{"t":"rtc_answer","sdp":...}`. Each SDP carries all its ICE
  candidates (no trickle), so setup is two Signal messages. Signal never sees the data.
- The phone opens one data channel, `kochukunj`. Frames keep their channel byte (rpc, events, files),
  so the four logical channels share one reliable ordered channel for now.
- On it the host runs the same handshake and encryption as on the relay (text JSON for the
  handshake, then binary records). Nothing about the transport is trusted. Binding the DTLS
  fingerprints into the auth transcript is a later hardening step.
- The phone keeps its Signal connection open while connected. When Signal closes it (revocation,
  or the phone leaving) the host ends the direct session, since no bytes pass through Signal.
- Host settings: `KOCHUKUNJ_RTC_BIND` (local `ip:port` list, default the LAN address) and `KOCHUKUNJ_STUN`
  (STUN URLs, default none: nothing is asked of a third party unless set). TURN is phase 5.
- Host uses the `webrtc` crate 0.21 (async, tokio runtime). The phone uses `flutter_webrtc`.
- Phone order: direct first (offer gathered up to 3 s, channel must open within 4 s), then the relay in the same attempt,
  then Signal's own path after repeated failures. After 2 failed direct attempts it skips direct until the network changes.
  TURN credentials come from Signal's `ready` message.

## Relay fallback
- The phone sends `{"type":"relay_request"}` on its authenticated `/signal` connection. Signal
  replies `relay_grant` to the phone and sends `relay_offer` (with the device id) to the host.
  One grant per side, random 256-bit, single use, valid 20 s. At most 4 waiting per phone.
- Both open `WSS /relay` and send `{"grant": ...}` as the first text frame. Signal answers
  `{"type":"ready"}` once both are there, then forwards frames unchanged. Whoever arrives first
  waits up to 20 s. Frames are capped at 1 MiB + 1 KiB; a slow reader slows its sender.
- The host sends the auth challenge first. The handshake is JSON text; every record afterwards
  is one binary frame holding the sealed bytes (no base64).
- Peers exchange fresh X25519 keys, derive two 32-byte keys with HKDF-SHA256 (context includes
  both keys), and encrypt every record with ChaCha20-Poly1305 (counter nonce, one counter per
  direction). The auth transcript signs both keys, so a relay that swaps a key fails
  authentication. The same host-key pin and ticket checks apply as on any other path.
- One path per session: on `relay_offer` the host drops any pending Signal-path handshake for
  that phone. Relay sessions end when the host's Signal connection ends.
- Revocation closes a phone's relays at once, and is checked on every frame. Idle peers are
  pinged and dropped like on `/signal`. Private mode switches the relay off.
- Signal keeps no history and cannot read or undetectably alter anything.
- Phone app: direct WebRTC first, then the relay in the same attempt (see Phone order above); after repeated
  failures it uses Signal's own path, and goes back after a failed relay attempt.

## Recovery
- Network change (Wi-Fi to mobile, VPN on/off): restart ICE, check the path with a cheap RPC,
  make a new connection on failure.
- Backoff: 0.5, 1.2, 2.7, 4.8 s, then cooldown doubling up to 5 min. `host_unavailable`
  stops quick retries.
- Resume token valid 10 min so Signal can reconnect without a full ticket.

## Revocation
Revoking a device bumps its `epoch`; the account service tells Signal, which closes live
sessions of that device. New tickets are refused. The host also checks `epoch` on connect.

## Modes
- **Cloud (default):** WebRTC + TURN + relay through hosted Signal.
- **Private:** no TURN, only private-address ICE candidates (LAN, Tailscale). No relay.

## Phases
1. This spec reviewed. Host key, Team API framing, loopback test client.
2. Account service and Signal, enough to pair and connect one phone in private mode.
3. Flutter app v1: pair, chat, approvals, emergency stop.
4. Relay fallback, recovery, background behaviour, push notifications.
5. TURN, device management UI, rate limits, abuse controls, load tests.

## Decisions
- Sign-in: email code only (Google can be added later; pairing and tickets are unchanged).
- Push: FCM carries no content. Built: the phone registers its FCM token (`PUT /v1/push/token`, phone session;
  a null token turns push off). The desktop asks `POST /v1/push {host_id, kind}` with its own session; `kind` is
  `permission` (every approval request) or `reply` (only for agents the phone sent a message to in the last 6 hours,
  so desktop use does not buzz the phone). The account service sends a generic notification per kind, one per
  kind on screen (a newer one replaces it). Stale tokens are dropped when FCM reports them; revoking clears the token.
  Limits: 60 pushes per host per 10 minutes, and the desktop spaces them (replies 20 s, approvals 3 s).
  Not yet: a data-only wake-up after which the app builds the notification text from the encrypted link.
- Host WebRTC: one transport, `webrtc-rs`, on Windows, macOS and Linux, headed and headless.
  Reason: Linux webviews (WebKitGTK) lack reliable WebRTC and a headless host has no webview.
  The transport sits behind an internal trait so another backend can be added later.
  The encrypted relay covers `webrtc-rs` weak spots (ICE restarts, odd networks).
- Headless: `crates/server` runs as a service; pairing shows the QR in the terminal and on a
  local page.
- Roles: the phone has the same permissions as the desktop (single role `full`). Sensitive actions
  (vault, permission level changes, unpairing) need the phone's biometric or screen lock.
  Any device can be revoked from the desktop at once.

## Transport security (wss)
- The account session is a 30-day bearer token and tickets are bearer tokens, so neither may cross a
  network in the clear. Everything outside this computer uses `https` and `wss`.
- Desktop: plain `http`/`ws` is accepted only for loopback, or when `KOCHUKUNJ_ALLOW_INSECURE_REMOTE=1` is set
  on purpose. Checked when addresses are saved and again on every connection.
- Phone: release builds accept only `https`/`wss` (and say so); debug builds also allow cleartext for the
  emulator. Android release builds block cleartext anyway; only the debug manifest allows it.
- Certificates are checked against the system trust store, including the host name. `KOCHUKUNJ_EXTRA_CA` names a
  PEM file with one more authority to trust, for a private deployment. A file with no certificate is an error.
- Content stays end-to-end encrypted regardless; TLS protects the tokens and the metadata.
- TLS is terminated by a reverse proxy in front of the account service and Signal (Caddy, nginx), not in them.

## Deployment
The account service and Signal are runnable programs (`kochukunj-account`, `kochukunj-signal`) configured from the
environment; see `deploy/README.md`. They listen on plain HTTP behind a TLS proxy and refuse to start without a
shared secret and, for the account service, a mail provider.
- The ticket signing key is created once and kept in the account database; the key id is derived from the key.
- Signal fetches the keys and the revoked-phone list from the account service at start and every minute. The account
  service also pushes each revocation to Signal at once, authenticated with the shared secret, and Signal closes
  that phone's live connection.
- Sign-in codes go out through Resend. Limits: 3 codes per email per 10 minutes, 20 per client address per hour,
  5 guesses per code, plus limits on code redemption and ticket requests.
- Still open: more than one instance (limits and live connections are in memory), rotating the signing key with an
  overlap, and ICE restarts on network changes.

## Open questions
