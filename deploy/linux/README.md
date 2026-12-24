# KochuKunj on Linux (servers and VMs)

Run KochuKunj on a Linux machine with no screen, such as a cloud VM or a homelab box, and control its agents from
the KochuKunj phone app. The `kochukunj` command is the same app without its window: agents, the policy engine, the
audit log, scheduled tasks and phone access all work. The built-in browser for agents does not, because it
needs a window.

## Install

On the VM, from a clone of this repository:

```sh
sh deploy/linux/install.sh
```

The script needs Rust (`cargo`). It does not need root. It:

- builds `kochukunj` and installs it to `~/.local/bin/kochukunj`
- builds the web UI if `npm` is installed (optional; the phone does not need it)
- writes `~/.config/kochukunj/env` for your settings
- installs and starts a systemd user service called `kochukunj`

To keep KochuKunj running after you log out:

```sh
sudo loginctl enable-linger $USER
```

## Pair your phone

1. Put the KochuKunj Remote server addresses in `~/.config/kochukunj/env`:

   ```sh
   KOCHUKUNJ_ACCOUNT_URL=https://account.example.com
   KOCHUKUNJ_SIGNAL_URL=wss://signal.example.com
   ```

   Then run `systemctl --user restart kochukunj`.
2. Sign this machine in: `kochukunj signin --email you@example.com`, then type the code you were emailed.
3. Run `kochukunj pair`. A QR code appears in the terminal. In the phone app, scan it (or paste the link shown
   under it). If the code does not scan, try `kochukunj pair --light`, or make the terminal window larger.

The phone reaches the VM through the encrypted relay. You do not need to open any port on the VM.

## Commands

| Command | What it does |
|---|---|
| `kochukunj serve` | Run the service in the foreground (systemd runs this) |
| `kochukunj status` | Sign-in state and the phone link |
| `kochukunj signin --email EMAIL` | Sign in to KochuKunj Remote |
| `kochukunj pair` | Show a pairing QR code for a phone |
| `kochukunj devices` | List paired phones |
| `kochukunj revoke ID` | Remove a phone |
| `kochukunj signout` | Sign out; no phone can connect until you sign in again |

Logs: `journalctl --user -u kochukunj -f`.

## Where things are

- Data: `~/.local/share/kochukunj/` (database, agent workspaces, installed agent CLIs). Set `KOCHUKUNJ_DATA_DIR` to change it.
- Vault secret: a VM usually has no desktop keyring, so the secret that encrypts the vault is kept in
  `~/.local/share/kochukunj/master.key`, readable only by you. To keep it somewhere else, set `KOCHUKUNJ_MASTER_KEY`
  in the environment and delete that file. Copies of the database are useless without it.

## Using the web UI from your own computer

The service listens on `127.0.0.1:8787` only. Its local API has no login, so do not expose it on the network.
To use the web UI, open an SSH tunnel and browse to http://127.0.0.1:8787:

```sh
ssh -L 8787:127.0.0.1:8787 you@your-vm
```

## Docker

```sh
docker build -f deploy/Dockerfile --target headless -t kochukunj .
docker run -d --name kochukunj -v kochukunj-data:/data \
  -e KOCHUKUNJ_ACCOUNT_URL=... -e KOCHUKUNJ_SIGNAL_URL=... kochukunj
docker exec -it kochukunj kochukunj signin --email you@example.com
docker exec -it kochukunj kochukunj pair
```

The image includes Node so agent CLIs can be installed with npm. It does not include the web UI.
