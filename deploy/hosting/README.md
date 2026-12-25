# Renting out KochuKunj servers

The hosting service sells people their own KochuKunj server. Each customer's server is one container on your machine
with its own data. Customers sign in with their email, pay with Stripe, scan a QR code with the phone app, and add a key
for a model provider. A server sleeps when nobody uses it and wakes when the phone connects or a scheduled task is due.

## How customers are kept apart

| | |
|---|---|
| Data | Each server has its own Docker volume, database and encrypted vault. |
| Rights | No Linux capabilities, no gaining rights, a read-only system, and an ordinary user inside. |
| CPU, memory, processes, disk | Limited to what the plan says. Disk limits need XFS, see below. |
| Network | The internet only. Not this machine, other customers, private networks, the cloud's metadata address or mail servers. |
| Account | The container's sign-in works for its own server only, not for the customer's other computers. |

Before it starts a container, the service checks from inside a test container that the network is really blocked
(the result counts for 10 minutes). If not, nothing starts.

**Containers share this machine's kernel.** A kernel bug could let one customer reach another. For people you do
not know, install [gVisor](https://gvisor.dev) and set `KOCHUKUNJ_HOSTING_RUNTIME=runsc`, and keep the system updated.

## What you need

- A Linux machine **only for this**, with Docker, iptables and systemd, and a DNS name that points at it. The service
  controls Docker, which is as powerful as root. Containers cannot reach their own machine, so your KochuKunj Remote
  services ([deploy](../README.md)) must be on another one.
- A [Stripe](https://stripe.com) account, once you take payments.

## Steps

1. **Disk limits.** Put Docker's data folder (`/var/lib/docker`) on an XFS disk mounted with `pquota`. To only try things
   out, set `KOCHUKUNJ_HOSTING_DISK_QUOTA=0`; then one customer can fill the disk for everyone.
2. **Users.** In `/etc/docker/daemon.json` set `{"userns-remap": "default"}` and restart Docker, so that a container's
   users have no rights on the machine. Do this first: Docker starts with an empty data folder afterwards.
3. **Network.** `sudo sh deploy/hosting/setup.sh` makes the Docker network and installs its firewall. List other addresses to
   block (for example your other servers) in `/etc/kochukunj/deny`, then run it again.
4. **Server image.** `docker build -f deploy/Dockerfile --target headless -t kochukunj:latest .`
5. **Stripe.** Make a product with one monthly price per plan. Add a webhook to `https://YOUR-NAME/stripe/webhook` with the events
   `checkout.session.completed`, `checkout.session.async_payment_succeeded` and all `customer.subscription.*`. In the customer
   portal's settings, allow cancelling and switching between these prices. Under Billing, Subscriptions, choose
   what happens when every retry of a card fails: cancel the subscription. Try it all in test mode first.
6. **Settings.** `cd deploy/hosting`, `cp plans.example.json plans.json`, `cp .env.example .env`, and fill in both.
7. **Account service.** In its `.env` set `KOCHUKUNJ_HOSTING_TOKEN` (the same value) and `KOCHUKUNJ_HOSTING_URL=https://YOUR-NAME`, and
   start it again.
8. `docker compose up -d --build`, then `docker compose exec hosting kochukunj-hosting check`. It should say
   "The network rules work."

## Before you take payments

Leave the Stripe settings empty and skip step 5. The page shows the plans with "Payments are coming soon", and a Contact us button
when `KOCHUKUNJ_HOSTING_CONTACT` is set. When somebody writes to you, give them a server:

```sh
docker compose exec hosting kochukunj-hosting grant them@example.com starter "Their server"
docker compose exec hosting kochukunj-hosting list
docker compose exec hosting kochukunj-hosting end SERVER_ID    # stops it; the data is erased after 14 days
```

It starts when they sign in on the page with that email. These servers are never charged, also after you turn Stripe on.

## Backups

Every night at 3:00 UTC the service copies each server that has run since its last copy, and the list of servers, to storage
on another machine. It uses [restic](https://restic.net): encrypted here, and only what changed is sent. A running server is
paused for a few seconds, so that its databases are copied whole.

1. Make a bucket at any S3 storage (AWS, Backblaze B2, Cloudflare R2, Hetzner, ...), not on this machine, and a key that may read,
   write and delete in it. Fill in the backup settings in `.env`.
2. **Keep a copy of `.env` and `plans.json` somewhere else.** Without `KOCHUKUNJ_BACKUP_PASSWORD` no backup can be read.
3. `docker compose up -d`, then `docker compose exec hosting kochukunj-hosting backup-init` once, and make the first one with
   `backup`.

```sh
docker compose exec hosting kochukunj-hosting backup                     # one now
docker compose exec hosting kochukunj-hosting backups                    # how the last run went, and every server's newest
docker compose exec hosting kochukunj-hosting backups SERVER_ID          # one server's backups
docker compose exec hosting kochukunj-hosting restore SERVER_ID          # put back the newest
docker compose exec hosting kochukunj-hosting restore SERVER_ID BACKUP   # or a certain one
```

A restore stops the server, keeps a copy of what is there now for 7 days, puts the data back, and lets the server start. The
customer's phones stay paired. Everything done on the server since that backup is gone, so ask the customer first.

**The machine is lost:** make sure the old one is off and stays off. Set up a new one with the steps above and the saved `.env` and
`plans.json`, but before `docker compose up` run:

```sh
docker compose run --rm hosting kochukunj-hosting recover
docker compose up -d
```

The service restores each server, two at a time, and then starts it when it is needed. Point the DNS name at the new machine.

- **Kept:** the last 7 daily and 4 weekly copies. A deleted server's copies go with the next nightly run. Its owner's email address
  stays in older copies of the list of servers for up to 4 weeks.
- **Not kept:** caches (`~/.cache`, `~/.npm/_cacache`), single files larger than the plan's disk, and servers that never signed in.
- **Trouble** is in the log as `ERROR: backup`, and in `backups`. It is tried again after an hour. Nothing emails you yet, so look
  at `backups` from time to time, and try a restore now and then.

## What happens when

| | |
|---|---|
| No use for 15 minutes | The container is removed, the data stays. In use means: an agent works, a phone is connected, or a task is due within 10 minutes. |
| The phone app opens | It asks the account service for a ticket, which wakes the server. The app connects as soon as it is up. |
| A scheduled task is due | The server is started two minutes before. |
| A card is refused | The server keeps running while Stripe tries again. |
| The subscription ends | The server stops. The data is erased after 14 days, unless the customer subscribes again. |
| The customer deletes it | The subscription ends now, without a refund, and the data is erased. |
| The plan is changed in Stripe | CPU and memory change at once. **The disk limit stays as it was made.** |
| You build a new server image | Each server uses it from its next start. |

Sales stop when the plans sold need more memory than `KOCHUKUNJ_HOSTING_CAPACITY_MB`. A change to a bigger plan is not stopped, so
leave some room.

## Things to know

- **Without the backup settings nothing is backed up.** See Backups above.
- **Customers get no email** from this service before their data is erased; the page shows the date. Stripe can email them about failed payments.
- **Model keys** pass through the service on their way into the server's vault. They are not stored or logged here.
- **What customers can use:** agents on a provider's API key. Sign-ins that need a browser on the server do not work there, and the
  phone app cannot create agents yet, so adding the first key also makes one agent, Assistant.
- **One machine.** Several machines, and moving a server between them, are not supported.
- Logs: `docker compose logs -f hosting`. Servers: `docker ps --filter label=kochukunj.hosted=1`.
