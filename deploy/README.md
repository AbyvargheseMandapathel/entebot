# Deploying KochuKunj Remote

Two small services let the KochuKunj app on a phone find your computer: the **account service** (sign-in by email
code, pairing, tickets) and **Signal** (introduces the phone to the computer and carries encrypted bytes). Neither
can read your chats; those are encrypted between the phone and your computer.

## What you need
- A machine with Docker and a public IP, and two DNS names pointing at it (for example `account.example.com`
  and `signal.example.com`). Ports 80 and 443 must be reachable; Caddy fetches the certificates itself.
- A [Resend](https://resend.com) account with a verified sender domain, for the sign-in emails.

## Steps
1. `cd deploy && cp .env.example .env`, then fill in the four values. Make the shared secret with `openssl rand -hex 32`.
2. `docker compose up -d --build`
3. Check `https://account.example.com/healthz` and `https://signal.example.com/healthz` both answer `ok`.
4. In KochuKunj on your computer: **Menu, Pair phone, Server addresses**. Enter `https://account.example.com` and
   `wss://signal.example.com/signal`. (Or set `KOCHUKUNJ_ACCOUNT_URL` and `KOCHUKUNJ_SIGNAL_URL` before starting KochuKunj.)

## TURN (so phones on mobile data can connect)
Most mobile networks block a direct connection to your computer, so the phone needs a relay for WebRTC. This is coturn.
1. Point a third name (`turn.example.com`) at the machine. Open **3478 (UDP and TCP)** and **49160-49999 (UDP)** in the firewall.
2. In `.env`, set `KOCHUKUNJ_TURN_SECRET`, `TURN_DOMAIN`, `TURN_PUBLIC_IP` and `KOCHUKUNJ_TURN_URLS`.
3. `docker compose --profile turn up -d --build`. Signal then gives every phone and computer credentials that last an hour
   (renewed halfway through), and coturn checks them with the shared secret. Nothing is stored.
coturn refuses to relay into private networks (see `coturn/turnserver.conf`). TURN over TLS (`turns:`) is not set up yet.

## Push notifications (optional)
The phone gets a notification when an agent needs approval, and when an agent replies in a conversation you
started from the phone. Notifications say only that ("Approval needed", "New reply"), never what was written;
tapping one opens the app, which reads the details over the encrypted link. They go through Firebase Cloud
Messaging, so you need a (free) Firebase project:
1. In the [Firebase console](https://console.firebase.google.com), create a project and add an Android app with
   the package name `com.kochukunj.kochukunj_mobile`. Download its `google-services.json` into `mobile/android/app/` and
   rebuild the phone app. Without that file the app works as before, with push off.
2. In **Project settings, Service accounts**, choose **Generate new private key**. Save the file as
   `deploy/secrets/firebase.json` (the folder is ignored by git) and set `KOCHUKUNJ_FCM_SERVICE_ACCOUNT=/secrets/firebase.json` in `.env`.
3. `docker compose up -d`. The account service log no longer says "push notifications are off".
Protect the service account file like a password: it can send notifications to every phone of your app.

## Renting out servers (optional)
[hosting/](hosting/README.md) sells people a KochuKunj server that is always reachable: one container per customer,
paid with Stripe. It runs on a machine of its own and works with the services here.

## What each setting does
| Variable | Service | Meaning |
|---|---|---|
| `KOCHUKUNJ_INTERNAL_TOKEN` | both | Shared secret (32+ characters). Lets Signal read the revoked-phone list and the account service tell Signal about a revocation. The services refuse to start without it. |
| `RESEND_API_KEY`, `KOCHUKUNJ_MAIL_FROM` | account | Mail provider. The account service refuses to start without one. `KOCHUKUNJ_ACCOUNT_DEV=1` prints codes to the console instead, for local testing only. |
| `KOCHUKUNJ_SIGNAL_INTERNAL_URL` | account | Where to tell Signal about revocations. |
| `KOCHUKUNJ_ACCOUNT_URL` | signal | Where to fetch the signing keys and the revoked list. |
| `KOCHUKUNJ_FCM_SERVICE_ACCOUNT` | account | Path to a Firebase service account file. Turns on push notifications. |
| `KOCHUKUNJ_HOSTING_TOKEN`, `KOCHUKUNJ_HOSTING_URL` | account | Secret shared with the hosting service, and its public address: where to wake a sleeping server, and the only web page that may sign people in. |
| `KOCHUKUNJ_TRUST_PROXY=1` | account | Take the client address from the proxy's `X-Forwarded-For`, for rate limits. Set it only when a proxy you control is in front. |
| `KOCHUKUNJ_ALLOW_INSECURE_REMOTE=1` | both | Allows plain `http` between the containers on the private Docker network. Never set it for addresses on the internet. |
| `KOCHUKUNJ_TURN_SECRET`, `KOCHUKUNJ_TURN_URLS` | signal | Turns on TURN credentials. The secret is shared with coturn; the URLs are what apps are told to use. |
| `KOCHUKUNJ_ACCOUNT_DB`, `KOCHUKUNJ_ACCOUNT_BIND`, `KOCHUKUNJ_SIGNAL_BIND` | | Paths and addresses. The images set sensible defaults. |

## Things to know
- **Back up the `account-data` volume.** The database holds accounts, paired phones and the ticket signing key.
  Anyone who can read it can sign tickets, so protect the backup like a password.
- **Restarts are safe.** The signing key is kept, and Signal re-reads the keys and the revoked list from the account
  service every minute and on start. Until its first sync Signal refuses every ticket.
- **Revoking a phone** disconnects it within a moment (the account service tells Signal), and if that message is lost
  Signal learns of it within a minute.
- **One instance of each.** Rate limits and live connections are held in memory, so do not run several copies behind
  a load balancer yet.
- **Limits:** a sign-in code can be requested 3 times per 10 minutes per email address and 20 times per hour per
  client address, and has 5 guesses. Ticket requests are limited per phone.
- **Not tested here:** the Docker images and the compose stack were not built in the environment where this was
  written (no Docker daemon was running). The compose file was checked with `docker compose config`, and both services
  were run and tested as separate processes.
