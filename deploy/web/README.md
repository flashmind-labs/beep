# Beep in a browser

A container that is a device of your mesh, behind a login. It syncs your
projects, runs coding agents and can run commands on every machine of yours.

## Before you start

**Protect its `/data` volume as you protect an SSH key.** It holds the key to
your machines, your sign-ins and your projects.

- An agent in the container can read and change all of it, the login included,
  and can reach your network as any program on the server can.
- On a cloud server, it can also reach the server's metadata service, which can
  give out the server's own credentials.
- If somebody takes the key, remove the device on a desktop. That cuts it off.
- A container has one owner. Each person needs one of their own.

## Install

It runs on Linux, Intel or ARM. Choose one:

- **[Docker](#docker).** It keeps agents away from the rest of the server.
- **[Without Docker](#without-docker).** A systemd service of your user. An agent
  can then do all that your user can.

A `beep-node` can run on the same server. Each is a machine of its own in Beep,
with its own agents and its own copy of the synced projects.

### Docker

You need Docker 28 or later: older versions can let your local network reach a
port published to this computer only.

1. Get the compose file. Run all later commands in this folder.

   ```sh
   mkdir beep-web && cd beep-web
   curl -fsSLO https://releases.flashmind.com/beep/web/compose.yaml
   ```

2. Choose who reaches it.

   - **This computer only.** Set nothing.
   - **A public address.** Put it in `.env`, then see [HTTPS](#https):

     ```sh
     echo BEEP_WEB_URL=https://beep.example.com >>.env
     ```

3. Start it. With a public address, add `--profile https` after `compose`.

   ```sh
   docker compose up -d
   ```

4. Read the setup code.

   ```sh
   docker compose logs beep | grep "setup code"
   ```

### Without Docker

You need systemd, git, curl, and glibc 2.28 or later (Debian 10, Ubuntu 20.04,
RHEL 8). Run this as a normal user:

```sh
curl -fsSL https://releases.flashmind.com/beep/web/install.sh | sh
```

It checks the download, starts the service and prints the setup code. Run it
again to update.

| What | Where |
| --- | --- |
| Service | `systemctl --user status beep-web` |
| Log | `journalctl --user -u beep-web` |
| Settings | `~/.config/beep-web/env`, one `NAME=value` per line |
| Everything else | `~/.local/share/beep-web`: protect it like an SSH key |

After you change a setting, run `systemctl --user restart beep-web`. For a public
address, set `BEEP_WEB_URL` there and put your own proxy in front: see
[HTTPS](#https).

Its agents have a home folder of their own, `~/.local/share/beep-web/home`. SSH
keys are the exception: SSH uses those of your user.

To remove it, close its terminals in Beep, stop the service, then delete its
files. The last line deletes the
key to your machines and every project copy there. Then remove the device on a
desktop.

```sh
systemctl --user disable --now beep-web
rm ~/.config/systemd/user/beep-web.service ~/.local/bin/beep-web
rm -rf ~/.local/share/beep-web ~/.config/beep-web
```

## First login

Open `http://localhost:47130`, or your public address. Enter the setup code and
set a password of 12 characters or more. With a public address, also add the
authenticator app. Each login then takes a code from it.

The port is open to this computer only. From another computer, use HTTPS or a
tunnel: `ssh -L 47130:localhost:47130 user@host`.

**Without `BEEP_WEB_URL`, a port you publish has a password only.** Do not
publish it.

`BEEP_WEB_NAME` in the settings names the device in your mesh (`Beep web` if
unset). It counts only at the first start and at a join.

## Join your devices

Get the desktop app for
[macOS](https://beep.flashmind.com/download/macos),
[Windows](https://beep.flashmind.com/download/windows) or
[Linux](https://beep.flashmind.com/download/linux).

On a desktop, open **Settings**, **Machines**, **Add a machine**, **Desktop**, and
copy the ticket. In the browser, select **Join your devices** at the first start,
or **Link your desktop** on Home later, and paste it.

To start with no desktop, select **Start here** and add your machines from the
browser.

## HTTPS

Caddy gets a certificate on its own. Point the DNS name at this server, open
ports 80 and 443, set `BEEP_WEB_URL` as above, with no port and no path, and
run:

```sh
docker compose --profile https up -d
```

Use `--profile https` with each later `up`, `down`, `stop` and `start`. If you set the address
after you set a password, run [`reset-login`](#forgotten-password).

Your own proxy or tunnel works too. It must:

- forward to `127.0.0.1:47130` with the `Host` and `Origin` headers unchanged,
- pass the WebSocket at `/socket`, and keep it open for 60 seconds or more
  without data,
- close its own idle connections to the server before 75 seconds,
- limit slow and idle connections from the internet.

## Coding agents

Install them in the browser: **Settings**, **Machines**, then this device. Sign
in there too: Beep gives you a link, and you paste the code back. The agents and
their sign-ins stay on the volume. Claude Code and Codex together use about
1.5 GB.

## Assistants

An assistant such as Claude can use your machines through MCP. Its address is
your address with `/mcp` at the end, for example `https://beep.example.com/mcp`.
**Settings, Assistants** shows it.

- **Claude Code.** Run this, then run `/mcp` in Claude Code and sign in:

  ```sh
  claude mcp add --transport http beep https://beep.example.com/mcp
  ```

- **A cloud assistant.** Add the address as a custom connector (a remote MCP
  server). Then sign in.

To sign in, the assistant opens a page of Beep in your browser. Log in and
choose what it may do:

- **Read.** It sees your machines, projects, files, transcripts and logs. These
  can hold secrets.
- **Control.** As strong as your login: it runs commands on every machine, this
  server included. You must enter your password again, and with a public address
  a code from the authenticator app.

Which address works:

| Address | Assistants that can use it |
| --- | --- |
| `http://localhost:47130` | Programs on that computer |
| Public `https://` address | All |
| `http://` address with `BEEP_WEB_ALLOW_HTTP=1` | None at that address |

Several processes of one agent may share a sign-in. **Settings, Assistants,
Revoke** ends one at once, and 90 days without use end it too. All of them end
after `reset-login` or a restore, when this server joins another mesh or is
removed from it, and when you remove the `Assistants` device. Beep adds that
device to your mesh for them.

## SSH keys and Git

The GitHub and Forgejo tokens, API keys and agent accounts in **Settings,
Credentials** reach this device through the mesh. SSH keys, your Git name and
an agent's own sign-in do not. Set them here. Without Docker, run the commands
after `beep` in a terminal that Beep opens on this device.

Make a key, and print its public part to add at your Git host:

```sh
docker compose exec beep ssh-keygen -t ed25519
docker compose exec beep cat /data/home/.ssh/id_ed25519.pub
```

Connect once to each host, compare the fingerprint with the one the host
publishes, and answer `yes`:

```sh
docker compose exec beep ssh -T git@github.com
```

```sh
docker compose exec beep git config --global user.name "Your Name"
docker compose exec beep git config --global user.email you@example.com
```

## More tools

The image has git, OpenSSH, ripgrep, curl and Node.js, and no compiler. The root
file system is read-only, and programs install under `/data`. Add what your
projects need in an image on top of it, with two files of your own.

`Dockerfile.tools`:

```dockerfile
FROM ghcr.io/flashmind-labs/beep-web:latest
USER root
RUN apt-get update && apt-get install -y build-essential && rm -rf /var/lib/apt/lists/*
USER 1000:1000
```

`compose.override.yaml`, which each `docker compose` command then reads too:

```yaml
services:
  beep:
    image: beep-web-tools
    build:
      context: .
      dockerfile: Dockerfile.tools
```

Then build and start it:

```sh
docker compose up -d --build
```

Without Docker, install them on the server.

## Update

```sh
docker compose pull
docker compose up -d
```

With tools of your own, run `docker compose build --pull` in place of the first
command. Without Docker, run the [install command](#without-docker) again. An
update ends the agents that run there. Open terminals end too with Docker, and
stay open without it.

`BEEP_WEB_VERSION=0.1.1` in `.env` keeps one version. Without Docker, put it in
front of `sh` in the install command. An update that does not start puts the
version from before back.

## Build it yourself

```sh
git clone https://github.com/flashmind-labs/beep.git
cd beep
docker compose -f deploy/web/compose.yaml -f deploy/web/build.yaml up -d
```

Give both `-f` files to each later command.

## Backup

This is for Docker. Without it, stop the service, copy `~/.local/share/beep-web`,
and start it again. To restore, stop the service, put the copy back, run
`beep-web restored`, and start it.

A backup is as sensitive as the volume. These commands write it to your home
folder, readable by you only. Keep it out of the repository. Where Caddy runs,
add `--profile https` after `compose` in the `stop` and `start` commands.

```sh
docker compose stop
(umask 077; docker run --rm -v beep-web_beep:/data:ro debian:trixie-slim tar -C /data -cz . >~/beep-web-$(date +%F).tar.gz)
docker compose start
```

Copy the backup to another machine.

## Restore

This replaces what is in the volume. **Never run two containers on one copy:**
they are one device to the mesh. Where Caddy runs, add `--profile https` after
`compose` in the `down` and last `up` commands.

1. Remove the container.

   ```sh
   docker compose down
   ```

2. Remove the volume.

   ```sh
   docker volume rm beep-web_beep
   ```

3. Make it again, empty.

   ```sh
   docker compose create beep
   ```

4. Unpack the backup into it, owners kept. Use your file's date.

   ```sh
   docker run --rm -i -v beep-web_beep:/data debian:trixie-slim tar -C /data -xzp --numeric-owner <~/beep-web-2027-01-31.tar.gz
   ```

5. Say that its data is from a backup. Without this, changes made here to synced
   files may not reach your other machines. It also ends every assistant: connect
   them again. A backup made before the first assistant leaves an "Assistants"
   device in your mesh: remove it in Machines on a desktop.

   ```sh
   docker compose run --rm --no-deps beep restored
   ```

6. Start it.

   ```sh
   docker compose up -d
   ```

A folder of the host can take the place of the volume. It must belong to user
1000: `sudo chown -R 1000:1000 <folder>`.

## Stop and remove

`docker compose down` removes the container and keeps
the volume. **`down -v` also deletes the volume, and with it the key to your
machines, your sign-ins and every project copy there.** Then remove the device
on a desktop.

## Forgotten password

```sh
docker compose exec beep beep-web reset-login
```

Without Docker, run `beep-web reset-login`. It ends every login and every assistant, and prints a new setup code.

## A lost or stolen container

1. On a desktop, open **Settings**, **Machines**, select the container and
   choose **Remove this machine**. This cuts its key off. If the list shows an
   `Assistants` device, remove it too: the container holds its key.
2. Replace the tokens and API keys in **Settings, Credentials**.
3. Remove its SSH key where you added it, and sign out its coding agents in
   their accounts.

The container keeps its copy of your projects.

## Limits

- One owner: one password, no other users.
- The page is the desktop app's, dictation, live voice, plugins and problem reports
  included. Plugins run in the container. A voice session is a panel in the page.
- The web version has no Syncthing, port forwarding, screen control, start at
  login, Option twice, window materials, tray, quick bar, global hotkey,
  self-update or developer mode. The browser's own zoom is the zoom.
- A saved file is a download. A folder, or several files at once, downloads as
  one zip. You cannot choose the save folder, show a file in Finder or open it
  in its app.
- **Open in** Zed, VS Code or Cursor is on a project's page, for folders on other
  machines, over SSH from your computer.
- A browser tab keeps some shortcuts for itself. Install the page as an app for
  more of them, its own window and a badge.
- The microphone, notifications, installing and copying a picture need HTTPS or
  `localhost`. Notifications arrive while a page of Beep is open.
- No mesh port is published. Connections that cannot go direct use iroh's
  relays.
