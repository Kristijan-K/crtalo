# Persistent share links: design

**Status: built for 0.14.0 (2026-12-16) — phase 1 and phase 2's expiry/renew, rotate, join log and rate limits (§12). Not built in 0.14.0: the per-link picture-upload quota, agent edits through the room, `crtalo.share.list`, and the phase 3 comfort items guests keep in Open → External → Recent and stable guest peer ids. The body below is the 2026-12-15 design as decided, kept as the design record.** Built: the shared connection module (`src/collab/serve.rs`), the service host (`src/collab/service_host.rs`: one endpoint, lazy rooms under the `Headless` lease, admission against the record on disk, rate limits, expiry, join log), ticket v2 and the guest join path, owner `SetAccess`/`Kick`, the loopback API (§9) and the `crtalo share` CLI through it. Also built: the Share chooser, the persistent link form, File → Live connections (with Stop all and the Allow switch), the expiry notice and Renew, and the paused and revoked guest states. The owner window as a participant (§6) and the service-down handover (§8) are built too. Builds on Live Share as shipped in 0.13.1
([features/live-share.md](../features/live-share.md), code in `src/collab/`).

## 0. In short

1. Click **Share**.
2. Choose **Quick link** (today's Live Share, unchanged) or **Persistent link**.
3. **File → Live connections…** lists every link (the quick one in this window and all persistent
   ones) and who is connected, with Copy, Pause, Kick, Revoke and **Stop all**.
4. A persistent link is served by the Crtalo service, the same background service that already
   runs the MCP for agents and starts with the computer. Guests keep working with no Crtalo window
   open, and the link survives restarts.
5. The link names the computer by a fixed key, not by IP address, so it stays the same when the IP
   changes and needs no port forwarding. No Tailscale Funnel is needed (§11).

**Quick share does not change.** Its link, its protocol and its behaviour stay as they are; a
0.13 guest can still join a quick link. Everything below is added beside it.

## 1. Goal

Today a Live Share room lives inside one open window. The link dies when the host clicks **Stop
sharing**, closes the window or opens another drawing, and a new **Share live…** makes a new link.

A **persistent link** is a `crtalo://join/…` link the owner mints once for one drawing. Anyone who
has it can join **whenever this computer's Crtalo service is running**, even with no Crtalo window
open. The link keeps working across restarts and reboots until the owner pauses or revokes it, or
it expires. The owner manages every such link in one place: **File → Live connections**.

Not goals: a cloud copy of the drawing, accounts, or reaching a computer that is asleep or off.
The drawing stays on the owner's disk, as today.

## 2. What exists and what blocks it

| Today | Why it blocks a persistent link |
|---|---|
| `HostSession::start` runs the room on a thread owned by the window (`src/app/collab.rs::start_share`). | The room ends with the window. |
| `run_host` calls `SecretKey::generate()` on every start (`src/collab/host.rs:429`). | The endpoint id changes, so an old link points nowhere. |
| The room secret is a fresh UUID per start (`host.rs:85`). | Even with the same key, the old secret is refused. |
| `ShareTicket { version: 1, addr: EndpointAddr, secret: [u8;16] }` carries the full address, including direct IPs. | Direct addresses go stale between restarts and leak the IP for as long as the link exists. |
| The headless service (`crtalo --serve`, a systemd user unit / LaunchAgent / scheduled task from `service_manager.rs`) does not host or join. | The one process that runs without a window has no Live Share. |
| Writer leases (`file_lease.rs`): one holder writes a drawing file, `Window` or `Headless`. | Two hosts for one drawing would fight over the file. |

The pieces we need are there: the service already starts at login and holds `Headless` leases,
iroh's N0 preset publishes and resolves endpoint ids through DNS discovery, and `HostRoom` is
already free of I/O.

## 3. Decisions

1. **The service hosts persistent links.** One process owns every persistent room, so a link works
   whenever the service runs (it starts at login). A window never hosts a persistent link while
   the service is up.
2. **One stable service endpoint.** The service keeps one iroh `SecretKey` on disk and binds one
   endpoint for all its persistent rooms. A guest's `Hello` names the link, and the service routes
   it to that link's room. (Alternative in §11.)
3. **A drawing with a persistent link is always edited through its room.** When the owner opens
   that drawing in a window, the window joins the service's room as the **owner** participant
   instead of writing the file itself. The service is the only writer. This reuses the guest code
   path: reconnect, resend of unconfirmed edits, catch-up.
4. **Rooms load lazily.** A link with nobody connected costs a record on disk and nothing else. The
   first participant (guest or owner window) loads the drawing and takes the `Headless` lease; the
   room saves, unloads and releases the lease 2 minutes after the last participant left.
5. **The record on disk is the authority.** Every `Hello` re-reads the link's record, so revoking
   or pausing works even if the dialog wrote it while the service was down. When the service is
   running it is also told over its API and drops live connections at once.
6. **Agents cannot mint, resume or widen links.** A link is a credential that opens the owner's
   computer to others. Scripts may list links (read-only) and see who is connected; creating,
   resuming, rotating or switching to *Can edit* needs a person in the app or the CLI.
   The guard is the script surface: no script function creates, resumes, rotates or widens a link
   (a test checks the function lists). The HTTP API is owner-local: it takes the service token, the
   same file the owner's own tools use, so any process that can read that file is already the owner.

## 4. The link

```
crtalo://join/<base64url(json)>
ShareTicket v2 {
  version: 2,
  endpoint: EndpointId,          // the service's stable public key
  relay: Option<RelayUrl>,       // hint only; discovery finds the current one
  link: "lnk_<12 chars>",        // which room on that endpoint
  secret: [u8; 32],              // per link, rotatable
}
```

- No direct IP addresses in the link. The guest resolves the endpoint id through discovery and gets
  current addresses; the relay hint speeds up the first connect.
- `ShareTicket::decode` accepts versions 1 and 2. Ephemeral window rooms keep issuing v1, so
  nothing changes for them. A 0.13.x guest refuses a v2 link with "Unsupported share link
  version 2", which tells them to update.
- `ControlMsg::Hello` gains `link: Option<String>` and `owner_proof: Option<[u8;32]>`, both
  `#[serde(default)]`, so a quick-share host reads an older guest's `Hello` as before. The new
  messages (§7) are only sent in persistent rooms, so `PROTOCOL_VERSION` stays 1 and quick share is
  untouched.
- Secrets are compared in constant time.

## 5. Records on disk

Under the Crtalo data folder (`paths`), owner-only (0700 directory, 0600 files), written
atomically under a lock as in `file_lease.rs`:

```
share/
  endpoint.key                 iroh SecretKey of the service endpoint
  links/lnk_ab12cd34ef56.json
  links/lnk_ab12cd34ef56.log   join log, last 200 lines
```

```json
{
  "id": "lnk_ab12cd34ef56",
  "label": "Architecture review",
  "drawing": "/home/me/proj/.crtalo/drawings/arch.rune-canvas.json",
  "secret": "<base64>",
  "owner_secret": "<base64>",
  "access": "read_write",
  "state": "active",
  "created_unix_ms": 0,
  "expires_unix_ms": 0,
  "max_guests": 8,
  "last_join_unix_ms": 0,
  "rotation": 1
}
```

- `state`: `active` or `paused`. A revoked link is deleted (record and log), so it can never come
  back by editing a flag.
- The secret itself is kept (not only a hash) so **Copy link** works at any time. The file is as
  sensitive as `~/.config/crtalo/service-token` and is protected the same way.
- `owner_secret` never leaves the machine; the owner's window proves itself with it (§6).
- The service serves links from the same `share/` folder as `LinkStore::default_store()` (the data
  folder the CLI fallback and the windows read). Only an explicit `--data-dir`, for sandboxes and
  tests, moves it, to that folder's `share/`. The jobs folder is never used for links.
- `drawing` is the canonical path. If the file is missing or moved, the link shows **Drawing
  missing** and guests are refused with "The shared drawing is not available" until the owner
  re-points or revokes it.

## 6. How it runs

### Service side (new `src/collab/service_host.rs`)

- On service start: read `share/`; if any link is active and not expired, bind the endpoint with
  `endpoint.key` (created on the first mint). With no active links the endpoint is not bound, so an
  unused feature opens nothing.
- Accept loop: read `Hello`; reject unless the record exists, is active, is not expired, the
  secret matches, the protocol version matches and the room is under `max_guests`.
- Load the room on the first accept: read the drawing, acquire the `Headless` writer lease with
  label `Live link "<label>"`, build a `HostRoom`. If a **window** holds the lease (the owner was
  editing while the service was down, §8), the guest gets "The owner is editing offline — retrying"
  and the window is asked to hand over.
- Save: each committed op marks the room dirty; the service saves at most once a second and on
  unload, through the same persistence path as headless edits.
- Unload 2 minutes after the last participant left: save, release the lease, drop the room.
- Expiry: every link has an end date; it expires unless renewed. **Renew** (in Live connections,
  the Share popover or `crtalo share renew`) restarts the link's lifetime from today with the same
  link, so guests notice nothing. Guests joining does not renew it; only the owner does. Three days
  before the end, Live connections and the Share button show "Expires in 3 days · Renew", and a
  desktop notification says it once. At expiry the room sends
  `SessionEnded { reason: "Link expired" }` and guests turn read-only; the record stays for 30
  days, during which **Renew** brings the same link back. After that it is deleted.

The connection handling in `host.rs` (per-connection tasks, asset streams, AI claims, presence)
moves into a shared module that both `HostSession` (window, ephemeral) and the service host call
with an `Arc<Mutex<HostRoom>>`. That refactor is the bulk of the work and must keep the 0.13.1
rules: one reader task per connection, resend after reconnect, a late-closing old connection does
not remove the newer one.

### Owner window

Why this is needed: while a persistent link is active, the service may have the drawing open for
guests at any moment. If you then open the same drawing in the app and both programs saved it,
they would overwrite each other's edits. So the app does not save that drawing itself: it connects
to the service exactly as a guest's computer does, only with owner rights. Your edits reach the
guests the same way theirs reach you, and the service alone writes the file. For you it looks like
opening any drawing.

- When a window opens a drawing it asks the service (loopback API, §9) whether a persistent link
  exists for that path. If yes, it opens the drawing as the **owner participant**: it joins the
  room over iroh like a guest, sends `owner_proof`, and the room marks it `is_owner`. It takes no
  writer lease and does not save the file; **Save** confirms the sync, as for a guest.
- The owner participant can do what the host can today: edit in a View-only room, switch access,
  kick, see participants. These become control messages (`SetAccess`, `Kick`) the room accepts
  only from `is_owner`.
- Closing the window leaves the room. Guests stay connected.
- Undo is per participant, as for guests today.

### Agents on a linked drawing

A script run on the service against a drawing whose room is loaded commits through the room
(`HostRoom` gets a local commit path like `submit_local_edit`), so guests see agent edits live
and agent work areas become room claims. When the room is not loaded the run edits the file as
today under the `Headless` lease. Phase 2.

## 7. Protocol additions

| Message | Direction | Meaning |
|---|---|---|
| `Hello.link`, `Hello.owner_proof` | guest → host | Pick the room; prove ownership. |
| `Welcome.owner`, `Welcome.persistent` | host → guest | You are the owner; the room outlives the owner's window. |
| `SetAccess { access }`, `Kick { peer_id }` | owner → host | Owner controls; refused from anyone else. |
| `SessionEnded { reason }` (exists) | host → all | New reasons: "Link paused", "Link revoked", "Link expired", "Drawing missing". |
| `Rejected { reason }` (exists) | host → guest | The same reasons at the door, plus "Room is full". |

A guest dropped because the service stopped keeps retrying on the existing reconnect loop ("Host
offline — retrying…") and keeps editing as today; its edits are resent when it reconnects.

### Guests when a session ends (quick and persistent)

When a session ends for a guest — the host stops a quick share, the guest is kicked, or a
persistent link is paused, revoked or expired — the guest's window turns **read-only**: it keeps
the last synced state, refuses edits, and shows "Session ended · Save a local copy to keep
editing". A paused link keeps trying quietly and becomes live and editable again when the owner
resumes it; revoked and expired stop trying.

**Save local copy** (during or after a session) writes a separate file that records where it came
from (see [merge-drawings.md](merge-drawings.md)). While the session is still live, Crtalo asks:
**Open the local copy** (leave the session and edit the file) or **Stay in the live session**. The
copy and the shared drawing are two different files from then on, and the copy can be merged back
with **Merge drawing…**.

## 8. When the service is not running

- Guests see "Host offline — retrying…" and get in when the service comes back.
- The owner can still open the drawing: with the service down the window edits the file directly
  under its `Window` lease, as today, with a banner "Persistent link offline: the Crtalo service is
  not running · Start service".
- When the service starts while that window is open, the window notices (it already polls leases
  every 2 s), saves, releases its lease and reopens the drawing as the owner participant, with no
  dialog and no lost edit.
- Creating a persistent link when the service is not installed offers **Install and start the
  Crtalo service** (`service_manager::install`) and refuses to create the link without it in
  phase 1. The window as a fallback host is phase 3.

## 9. Owner controls

### Share popover (window)

**Share** first asks which kind:

- **Quick link** — as today: this window, this session, a new link each time, gone when you stop
  sharing or close the window.
- **Persistent link…** — label (defaults to the drawing title), access (*Can edit* by
  default, as for quick links), lifetime (**1 day / 7 days / 30 days** (default)), max guests.
  **Create** copies the link. There is no "never expires": a link expires unless the owner renews
  it (§6, Expiry).

For a drawing that has persistent links the popover lists them with **Copy**, the participants,
the access switch, **Pause** and **Revoke**.

### File → Live connections…

A dialog opened from **File → Live connections…**, the Command Palette ("Live connections") and
**Manage…** in the Share popover. It lists the quick session of this window (if any) at the top,
then every persistent link, one row each:

| Column | Content |
|---|---|
| Link | label, drawing name (click opens the drawing) |
| State | Active · Paused · Expired · Drawing missing · Service offline |
| Access | Can edit / View only (switch) |
| Now | people connected; expand to list them with **Kick** |
| Last used | last join; expand for the join log (name, endpoint id, time, direct/relayed) |
| Expires | date, **Renew** (highlighted in the last 3 days) |
| Actions | **Copy link**, **Pause/Resume**, **Rotate** (new secret: the old link stops working and connected guests are dropped), **Revoke** (with confirm) |

Above the list:

- **Allow persistent links** switch. Off pauses every link and unbinds the endpoint; it deletes
  nothing.
- **Stop all**: pauses every link and drops every connection at once. The kill switch. Also in the
  Command Palette ("Stop all live links"); not in a tray.
- One line saying what it means: "Anyone with one of these links can reach this computer while the
  Crtalo service runs."
- A **Joined** section: the links this computer has joined as a guest, to reconnect or forget them
  (phase 3).

The dialog works without the service: it reads and edits the records directly, and pause or revoke
take effect at the next `Hello` (decision 5). With the service running it also calls the API, so
live connections drop at once.

### Loopback API (service)

Behind the existing service token, on the existing port:

```
GET    /share/links                      list (no secrets) with live participants
POST   /share/links                      create {drawing, label, access, expires, max_guests} → link
GET    /share/links/:id/link             the crtalo://join link (window and CLI only)
PATCH  /share/links/:id                  {state, access, label, expires, max_guests}
POST   /share/links/:id/rotate
POST   /share/links/:id/kick/:peer
DELETE /share/links/:id                  revoke
POST   /share/stop-all
GET    /share/links/by-drawing?path=…    used by a window opening a drawing
```

### CLI

```
crtalo share create <file> [--label L] [--view-only|--edit] [--lifetime 1d|7d|30d] [--max-guests N]
crtalo share renew <id>
crtalo share list [--json]
crtalo share link <id>
crtalo share pause|resume|rotate|revoke <id>
crtalo share stop-all
```

`docs/cli.md` and `release/skill.md` gain these (a test checks that `skill.md` names real commands).

### Scripts

`crtalo.share.list()` (service-level, read-only: ids, labels, drawing, state, access, participant
count; no secrets and no link). Nothing that creates or widens a link (decision 6).

## 10. Security

- **What a link exposes:** the drawing, its pictures and, with *Can edit*, the right to change the
  drawing and add pictures to its folder. Only that drawing: asset requests stay limited to its
  asset folders, as today. Not other drawings, the MCP service or the file system.
- **Defaults:** persistent links start *Can edit*, like quick links, and expire after 30 days
  unless renewed. *View only* is one switch away when creating the link or later.
- **No IP in the link** (§4). Guests still learn the owner's address while connected, as today.
- **Failed handshakes** are rate-limited per remote endpoint id (5 a minute, then refused for 10
  minutes) and logged.
- **Join log** per link in Live connections. No desktop notification when someone joins; the log and
  the "Now" column show who came and when.
- **Picture uploads** keep the hash and size checks and gain a per-link quota (default 256 MiB a
  day), so a guest cannot fill the owner's disk.
- **Revocation** deletes the record; a running service drops the room's connections at once, a
  stopped one refuses at the next `Hello`.
- **Key and records** are 0600; the service refuses them if they are group- or world-readable or a
  symlink (the lease records' checks).
- **`docs/privacy.md`** gets a section: while any link is active the service keeps an outbound
  connection to n0's relay and publishes its endpoint record through n0 DNS.

## 11. Alternatives considered

- **One endpoint key per link** instead of one per service: links cannot be correlated, and revoking
  also forgets the key, but each active link costs its own socket and relay connection. Possible
  later as a per-link option; not for phase 1.
- **The window hands the room to the service on close, and back on open**, instead of always being
  a participant: no extra hop while the owner edits alone, but two hand-over paths, each a place to
  lose an edit. The participant model reuses tested code.
- **Window hosts while open, service only when closed, same key:** two processes cannot bind one
  endpoint id at once, so every open and close would drop the guests. Phase 3 uses the window only
  while the service is down.
- **Keep only a hash of the secret:** safer at rest, but **Copy link** would work once. The records
  are already owner-only, like the service token.

- **Tailscale Funnel or a fixed public URL.** Funnel gives a public HTTPS address on
  `*.ts.net` that forwards to a port on this computer. It solves a problem we do not have: the
  link already names the computer by its key, iroh's discovery finds its current address, and
  connections go direct or through the relay with no open port. Funnel would add a Tailscale
  install and account on the owner's side, HTTPS only (Live Share is QUIC), and a public endpoint
  anyone can probe. It becomes useful only for a browser viewer for people without Crtalo, which
  is a separate feature. Plain Tailscale (no Funnel) already works today for a team on one tailnet:
  iroh uses the tailnet addresses directly.
- **Our own relay instead of n0's.** Links depend on n0's public relay and DNS servers for
  discovery and fallback. A self-hosted iroh relay can be set in the service config later without
  changing links that carry no relay hint.

## 12. Phases

1. **Service host.** Ticket v2, records, endpoint key, shared connection module, lazy rooms and
   leases, owner participant in the window, "Create persistent link" in the Share popover,
   File → Live connections (copy, pause, resume, revoke, stop all, allow switch), loopback API,
   CLI, docs.
2. **Operations.** Expiry and renew, rotate, join log, rate limits, upload
   quota, agent edits through the room, `crtalo.share.list`.
3. **Comfort.** The window hosts the link while the service is down; guests keep joined links in
   **Open → External → Recent**; stable guest peer ids so a returning guest keeps their colour.

## 13. Tests

- Mint a link, restart the service, join with the same link and see the saved drawing.
- A guest joins with no window open; their edit is in the file after unload.
- The owner window opens a linked drawing and edits; a guest sees it; only the service writes the
  file and the window holds no writer lease.
- Revoke with the service running drops a connected guest with "Link revoked"; revoke with the
  service stopped is refused at the next `Hello`.
- Pause then resume: a waiting guest gets back in on its retry loop.
- An expired link is refused; after **Renew** the same link is accepted. A link not renewed within
  30 days of expiry is deleted.
- Wrong secret, unknown link id, room full, protocol mismatch: refused with their reasons, nothing
  written.
- The service starts while a window edits the linked drawing: the window hands over, no edit lost.
- The 0.13.1 regressions (large edits under cursor traffic, resend after reconnect) also pass
  against the service host.
- A v1 link still works in an ephemeral window room; a 0.13 guest given a v2 link gets the version
  message.

## 14. Decisions

Decided (2026-12-15):

- A link expires unless renewed (default lifetime 30 days, no "never").
- New persistent links start *Can edit*.
- **Stop all** is in File → Live connections and the Command Palette; there is no tray entry.
- The owner's window joins the service's room as the owner participant (the extra local hop is
  fine).
- No notification when someone joins; the join log in Live connections is enough.

No open questions.
