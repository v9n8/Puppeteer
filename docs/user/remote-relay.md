# Remote control relay (Beta)

## What it is for
Control your Sessions from your phone. Your phone and your computer both connect to a small server that you run yourself, the relay. The relay passes along encrypted messages that it cannot read, and it serves the page your phone opens.

Remote control is a Beta feature and is off by default. It needs a relay you host yourself: there is no shared relay.

## What you need
- A Linux server you rent (a VPS), amd64 or arm64, with at least 2 GB of memory and about 10 GB of free disk. The first install builds the relay and its page on the server; after that the relay needs much less.
- Ports 80 and 443 open on that server.
- A domain or subdomain you can point at the server, for example `relay.example.com`. An IP address alone does not work: the phone needs a secure (`wss://`) address.
- Docker with the Compose plugin, and `git`.

## How to use
1. **Rent a VPS and install Docker.** Follow Docker's guide for your Linux: https://docs.docker.com/engine/install/
2. **Point your domain at the server.** At your domain provider, add an A record (and an AAAA record if the server has IPv6) from `relay.example.com` to the server's IP address. Wait until the name answers, for example with `ping relay.example.com`.
3. **Run one command on the server:**
   ```
   git clone --depth 1 https://github.com/v9n8/Puppeteer.git
   cd Puppeteer/relay/deploy/docker
   ./install.sh --email you@example.com relay.example.com
   ```
   The email is optional: Let's Encrypt uses it for certificate notices. The script builds and starts the relay, gets an HTTPS certificate, waits until the phone page answers, then prints two lines:
   ```
   Relay URL: wss://relay.example.com/ws
   Token:     <a long random value>
   ```
   Keep the token secret. It is saved in `.env` in the same folder, readable only by you.

Then, in Puppeteer:
1. Open **Settings › Features** and turn on **Remote control** (Beta).
2. Open **Remote control** in the **Agent** group of the sidebar.
3. Start the setup, enter the **Relay URL** and the token, and let Puppeteer check the relay.
4. Pair your phone.

### Upgrade
In the `Puppeteer` folder on the server, run `git pull`, then `relay/deploy/docker/install.sh` again. It rebuilds with the newest base images, so Caddy gets its security fixes too. The token and the certificate are kept.

### Change the token
Run `./install.sh --rotate-token` in `relay/deploy/docker`. It prints the new token. Enter it on every computer that uses this relay; until then they cannot connect.

### Uninstall
In `relay/deploy/docker`:
1. `docker compose down -v` stops the relay and deletes its certificate.
2. `docker image rm puppeteer-relay:local puppeteer-relay-web:local` deletes the images.
3. Delete the `Puppeteer` folder. `docker builder prune` frees the space the build used.

## Share one relay with a small group
A small group, about 5 people at most, can share one relay. Everyone enters the same Relay URL and token. Each computer still pairs with its owner's phone using its own secret, so each person's data stays separate.

1. **Give every computer its own device name**, named after its owner, for example `an-mac` and `binh-pc` (**This device name** on the Remote control screen). If two computers use the same name, the second one cannot use password sign-in. Pairing with the QR code still works.
2. **Each person sets their own master password** on their own computer.
3. **Give the relay more memory.** The default `RELAY_MEM_LIMIT` (`512m`) fits 4 connections in total, whether people share one internet address (an office) or not. Count the group's connections: one per computer and one per open phone tab. Size `RELAY_MEM_LIMIT` in `.env` as connections × 3 × `RELAY_MAX_MESSAGE_BYTES` + 128 MiB. For example 5 people with one computer and one phone each make 10 connections: 10 × 3 × 32 MiB + 128 MiB is about 1.1 GiB, so set `1200m`. If the group rarely sends images, lower `RELAY_MAX_MESSAGE_BYTES` instead. Then run `docker compose up -d`.
4. **To remove someone**, change the token and send the new one to everyone else.

People outside the group, or anyone you may need to remove on their own, should run their own relay.

## Limits
- Unlike the nginx sample in `relay/deploy/`, Caddy (the web server in this install) has no limit on connections per internet address. Any connection, even before it signs in, may send one message up to `RELAY_MAX_MESSAGE_BYTES` (32 MiB by default), and the relay holds it in memory. What limits the damage:
  - `RELAY_MEM_LIMIT` caps the relay's memory (`512m` by default). If the relay reaches it, Docker restarts it: every phone and computer reconnects, and device names taken for password sign-in are freed.
  - `RELAY_MAX_MESSAGE_BYTES` sets the largest message. About 18 MiB is the floor for one 10 MiB image.
  - Keep your relay URL private.
- `install.sh` owns the keys in `.env` that `.env.example` lists, and rewrites the file each time it runs. Other relay settings (see *Configuration* in `relay/README.md`) go in `docker-compose.yml`, under `environment` of the `relay` service.
- The relay serves the page your phone opens. Whoever runs the relay server can change that page, so use a relay that you or your group runs.

## Related settings
**Settings › Features › Remote control** turns the feature on. The **Remote control** screen in the Agent group of the sidebar holds the Relay URL, the token and pairing.

## OS
The relay runs on Linux (amd64 or arm64) with Docker. Puppeteer on any OS connects to it, and the phone page works in a mobile browser.

Code: `relay/deploy/docker/`, `relay/`.
