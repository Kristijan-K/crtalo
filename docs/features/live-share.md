# Live Share

[Back to feature tour](../features.md)

Live Share lets people work on one drawing at the same time, directly between their computers. There is nothing to sign up for or configure: the host clicks **Share**, copies a link, and each guest pastes it into their own Crtalo window.

## Hosting

Choose **File → Share live…** in the menu bar, the **Share** button at the top of the window, or **Share drawing live** in the Command Palette (File section). With no live session yet, Crtalo asks how people should join:

- **Quick link** starts the room in this window and copies a `crtalo://join/…` link to the clipboard. It lasts while this window shares; each share is a new link, and it ends when you stop sharing or close the window. The Share popover shows the link, with **Copy link** to copy it again, and the list of participants.
- **Persistent link…** makes a link the Crtalo service keeps open for a saved drawing, even with no window open. See [Persistent links](#persistent-links).

Once a session exists, **Share** opens the Share popover and copies its link again.

With a quick link the drawing stays on your disk. Guests do not receive the file. They receive a copy of the drawing in memory, and their edits are sent to your window, which applies them and saves them into your drawing file as it does for your own edits. Crtalo does not upload the drawing to any server; it reaches guests only over the room's connections.

A quick link is hosted in an open window only. The headless service (`crtalo --serve`) does not host a quick room or join a room as a guest, so agents using the MCP service do not take part in a quick session; it does host persistent links for saved drawings (see below).

## Joining

Open **Open → External** (the **External** entry in the Open dialog's sidebar), paste the `crtalo://join/…` link, and choose **Connect**. You can add a display name that others see; it is saved in your settings. You can also start Crtalo with the link on the command line, `crtalo --join "crtalo://join/…"`.

When the connection succeeds, the drawing opens in your window as a live session, with the host's current state. Your window does not write to a drawing file of its own: **Save drawing** only confirms that the session is synced. Use **Save local copy…** in the Share popover (or **Save copy…** in the top bar) to write the drawing to a file of your own. That copy is a separate file from the shared drawing, and it is never merged back automatically. While the session is live, Crtalo asks what to do with it: **Open the local copy** leaves the session and continues in the copy as an ordinary, editable drawing, and **Stay in the live session** saves the file and leaves it alone, so you stay in the session.

## Access

The host chooses the access for the whole room in the Share popover:

- **Can edit** (the default): every guest can change the drawing.
- **View only**: guests see the drawing, cursors and selections, and can still look at its pictures. They cannot edit the drawing or add pictures to the host's folder: their edits are refused with the message "View-only live session: ask the host for edit access." Switching back to **Can edit** lets them edit again.

A guest's window shows the same access, and it names a host switch as it happens.

## What guests see

Each participant has a colour. Their cursor is shown on the canvas, and the things they have selected get a subtle outline in their colour, so you can see what others are working on without the drawing being locked. Cursors and selections ride your camera while you pan and zoom -- they stay glued to the drawing at a constant size, and moving one no longer pauses your own pan, zoom or drag to redraw the picture. Presence traffic is throttled with the latest sample held and sent when the interval elapses (moving your pointer out of the window clears your cursor instead of freezing it at the edge), duplicate samples are not broadcast, and a picture a guest is missing is fetched with a bounded retry backoff rather than on every poll. The Share popover lists the participants, with the host marked and yourself marked as You. Each link shows whether it is connected:

- **Direct P2P**: the two computers talk to each other directly.
- **Relayed (E2EE)**: the traffic passes through a relay server, but it is encrypted end to end. See [Privacy and security](../privacy.md).

The host can **Kick** a participant from the list. A kicked guest's session ends: see [When the connection drops](#when-the-connection-drops).

## AI in a shared room

An AI job started in the room takes a claim on its area for everyone, as a local job does. Its claim shows as a dashed frame on every window, and the job's live preview is drawn for the people in the room. A person's edit to an area that an AI job has claimed is refused until the job finishes. Each person runs their own AI jobs with their own agent and settings; the host only coordinates which job may work where. See [AI in the app](../features.md#ai-in-the-app).

## When the connection drops

If a guest's connection drops, the guest's window says it is reconnecting and retries every few seconds until it connects again or the guest disconnects. On reconnection it takes the host's current state and sends again any of its edits the host had not confirmed, so an edit made just before the drop is not lost.

If the host stops sharing, quits Crtalo cleanly, or removes a guest with **Kick**, that guest's session ends. The guest's window keeps the last state it synced, but it becomes **read-only**: its edits are refused, and the top bar and Share popover show "Session ended · Save a local copy to keep editing". The popover also gives the reason, "Host stopped sharing" or "Removed by host". Use **Save local copy…** to keep the drawing in a file of your own; the copy opens at once as an editable drawing, because the session has already ended. Joining another session from an ended window is refused until you have saved a local copy. The host's file keeps the changes the host's window had applied.

A window that is only reconnecting after a short drop is not ended. It keeps its edits and stays editable while it waits. When the connection returns, Crtalo compares the room's changes with those edits. If nothing they touch overlaps, the edits are sent again as before. If the room changed an element your edits also change, the window does not resend them blindly. It opens the merge review **Your changes while reconnecting**: the room's drawing is ours, your window's drawing is theirs, and the last state the room confirmed is the base. Apply sends the result as one change. Cancel asks **Discard N changes?** first, and then drops the unconfirmed edits.

When a guest disconnects or leaves, the others see them leave the participant list. Their cursor and selection disappear with them.

## Merging into a shared drawing

Anyone who can edit the room can merge a drawing into it (**File → Merge drawing…**). Clean, blank-canvas and unrelated merges auto-apply at once as one change. When a conflict opens the review, the review list (once you choose **Manual merge** or **AI merge**) holds its area in the room: every other person sees a dashed frame labelled **Merging <their title>** over the area the merge touches, and their edits inside the frame are refused with "<name> is merging a copy there — wait for it to finish." until the merge is applied or cancelled. **Apply merge** sends the result as one change and releases the frame; **Cancel** releases it and changes nothing. A merge cannot start in a view-only or ended window; the window says why. If the live session ends while the review is open, the review is cancelled and the window keeps the room's last drawing read-only.

If the frame has to wait behind an AI job or another frame, the review shows **Waiting for <job>** and Apply is off until the frame runs. Stopping the frame's job in the Jobs list cancels the review. While an AI merge job works on one conflict box, the review gives its room claim up so the box's job can run, and takes it again when no box is with an AI job. See [Merge drawings](merge.md#live-share-and-read-only-windows).

## Sharing links

A link is a credential. A quick link contains the room's secret and the host's network address, so anyone who has it can join while the host is sharing and can reach the host's computer. Send a link only to people you want in the drawing, and stop sharing when they no longer need it. A new **Share live…** after **Stop sharing** creates a new room and a new link.

A persistent link is also a credential: it contains the link id and secret and the service's endpoint id (with a relay hint, no IP addresses). Anyone who has it can join while the link is active and the service runs. Pause, rotate or revoke it when it should no longer work.

## Persistent links

A persistent link is a `crtalo://join/…` link that keeps working while this computer's Crtalo service runs, even with no Crtalo window open. Choose **Share** (or **File → Share live…**, or **Share drawing live** in the Command Palette), then **Persistent link…**. Give it a name, choose **Can edit** (the default) or **View only**, choose how long it lasts (1, 7 or 30 days; 30 by default) and how many guests at most (4, 8, 16 or 32; 8 by default). **Create and copy link** creates it and copies the `crtalo://join/…` link. The drawing must be saved first, and persistent links must be allowed (see below).

Persistent links need the Crtalo service. If the service is not installed, the form offers **Install and start the Crtalo service**; if it is stopped, it offers **Start service**. Nothing is created until the service runs. The link records and the service's endpoint key live in the data folder (`share/links/` and `share/endpoint.key`), readable only by your user.

A link expires unless you renew it. An expired link stays on disk for 30 days so **Renew** can bring the same link back. Three days before it ends (and when it has expired or is near expiry), the Share button reads "Expires in N days · Renew" (or "Expires today · Renew" / "Expired · Renew"), and the Share popover and Live connections list offer **Renew** too. **Renew** restarts the lifetime from today with the same link, so connected guests notice nothing. There is no "never" option.

## Sharing from a chat (headless script)

A headless AI chat can make and manage one saved drawing's persistent link on request, in a **service-level** script run (a script with no drawing `id`; a drawing run refuses every mutating share call by name). The functions take the drawing's service id only — no file path, owner secret or stop-all control is reachable — and they answer through the same service host as the UI, the CLI and the loopback API above:

- `crtalo.share.create({id, access?, web?, tunnel?, lifetime?, label?, max_guests?, reuse?, wait_ms?})` creates the link, or — with the default `reuse: true` — answers the drawing's one active link again instead of making a second (a retry after a failed run is safe). It answers the native `crtalo://join/…` link once, in that reply. Access is **view-only by default**; `access: 'can_edit'` is the only way to ask for an editable native link, and a reused link's access is never changed (revoke it first). `web: true` enables the always-view-only browser link on the service's loopback listener — local only, never reachable from the internet on its own. `tunnel: true` (with `web`) additionally publishes it through OpenTunnel, which the service offers by default with zero setup (`CRTALO_WEB_PROVIDER=off` turns publishing off service-wide): `tunnel: true` is this call's explicit opt-in, and nothing is exposed before a call asks for both. With `wait_ms` the call polls until the tunnel reports ready (a failed attach is retried) and answers the public `https://…` web URL only once a guest could open it; until then `web_url` is null and `web_status` says `starting` or `unavailable`.
- `crtalo.share.list({id})` lists the drawing's links: state, access, web state, expiry and who is connected. It never carries a link, a web URL or any secret.
- `crtalo.share.link({id, link?, wait_ms?})` retrieves one existing link's addresses (the drawing's one active link, or the `link` id named) — use it to pick up the web URL after the tunnel comes up.
- `crtalo.share.pause({id, link?})`, `crtalo.share.resume({id, link?})`, `crtalo.share.disable_web({id, link?})` and `crtalo.share.revoke({id, link?})` stop serving in increasing order: pause keeps the link configured, `disable_web` turns only browser access off, and `revoke` deletes the link (native and web) at once. An unnamed stop that matches several links is refused with their ids, never guessed.

The editor Ask AI panel and live-window chats do not get these functions; quick links stay window-hosted. Links a chat makes are the same records File → Live connections manages.

## Live connections

**File → Live connections…**, the Command Palette entry **Live connections**, and **Manage…** in the Share popover open the list of this computer's live links. The current window's quick session, if it has one, is at the top with **Stop sharing**. Each persistent link shows:

- its state: Active, Paused, Expired, Drawing missing, or Service offline (the service is not running, so guests cannot join yet);
- **Can edit** or **View only**, switchable at any time;
- **Now**, the people connected (expand it to **Kick** one), **Join log** (who joined and when) and **Last used**;
- its end date, with **Renew**;
- **Merge a copy…**, which opens the link's drawing in this window (as its owner, for a persistent link) and then asks which copy to merge into it, as **Merge drawing…** does;
- **Copy link**, **Pause** or **Resume**, **Rotate** (a new secret: the old link stops working and connected guests are removed), and **Revoke**, which asks for a second press and deletes the link and its join log.

At the top, **Allow persistent links** turns the feature off: every link is paused and none can be created. **Stop all** pauses every link and disconnects every guest at once; the Command Palette has **Stop all live links** too. The dialog refreshes every two seconds while it is open.

A guest whose link is paused stays read-only and retries quietly; when the owner resumes the link, the guest's window becomes editable again. A guest whose link is revoked, expired or rotated stays read-only, and can save a local copy.

**Owner window:** a drawing with an active persistent link is opened as the owner's participant, not written by the window. When the window opens it, Crtalo asks the service whether the drawing has a link. If it does and the service answers, the window joins the service's room as the owner: the drawing comes from the service, edits go through it, and the service writes the file. **Save** only confirms that the window is in step. The Share popover then shows **LIVE VIA CRTALO SERVICE**, the people in the room, and the access switch and **Kick** that the owner uses. Closing the window, or opening another drawing, leaves the room; guests stay connected. If the service is not running, the window opens the drawing as usual, saves it itself, and shows the banner **Persistent link offline: the Crtalo service is not running** with **Start service**; when the service starts, the window saves, lets go of the drawing and joins the room, with no edit lost. Creating a link from an open window joins it at once.

## Browser guests and the tunnel provider

A persistent link can also be opened in a browser, with no app installed. In the Share popover (as the link's owner) **Enable browser…** creates a separate web link: anyone with it can read the drawing in a browser, including hidden layers, and keep a copy. When an image has `redact` or `obscure` regions, the service bakes them server-side into a PNG before sending the asset over `/v1/live` (filling redacted regions with solid opaque black and applying blur/pixelate to obscured regions, failing closed without sending raw bytes if decoding or SVG rasterization fails). Browser guests are always **view only** — browser editing does not exist: every browser submit is refused, whatever a stored record claims (records written while browser editing existed still read, as view-only). Native guests are unaffected and keep the room's **Can edit** / **View only** switch. **Rotate** gives the web link a new secret (connected browser guests are ended; the native link keeps working), **Turn off** ends browser access only, and kicking a browser guest works like kicking any guest. The computer must stay awake with the Crtalo service running.

The viewer is bundled with a standard install, so the service serves it with no build step and no configuration. The web link itself is served by the service's own loopback listener (`http://127.0.0.1:<port>/#v1.<link>.<secret>`); the secret rides in the URL fragment, never reaches a server in a request, and every browser session is authenticated against the link record before it may view. **Publish** instead sends the web address through the [OpenTunnel](https://github.com/anomalyco/opentunnel) provider (pinned SDK, one durable host profile per installation, one stable random hostname shared by every published link, while each drawing's web link keeps its own separate secret, rotation and revoke): publishing is available by default with zero setup — nothing to install, configure or sign up for in Crtalo — but availability alone exposes nothing, and a web address reaches the internet only when the owner clicks **Publish** (or a service-level chat call passes both `web: true` and `tunnel: true`). The provider attaches only the browser listener's loopback port — never the service's MCP/API port — TLS terminates in this process so the relay sees ciphertext, and the popover shows **Published · ready / starting / unavailable**. Unpublishing detaches the tunnel and falls back to the loopback address. Pausing, expiring, stopping all, rotating or revoking the link ends browser sessions at once; when the last published link goes away the tunnel disconnects (and the listener closes) until a link is published again.

**Publishing, by example.** In the app: open the drawing's Share popover as the link's owner, choose **Enable browser…**, then **Publish**, and copy the published web link to send. **Unpublish** sends it back to loopback only. From a headless chat, in a service-level script run (no drawing `id`):

```js
// Browser link on this computer only (loopback; nothing is published):
return crtalo.share.create({ id: '<drawing>', web: true })

// Published browser link, only because this call asks for both:
const made = crtalo.share.create({ id: '<drawing>', web: true, tunnel: true, wait_ms: 30000 })
return crtalo.share.link({ id: '<drawing>', link: made.link_id, wait_ms: 30000 }) // the ready https://… web_url
```

Either way the guests' link works only while this computer stays awake with the Crtalo service running.

Service setup (environment, all optional; browser access is off unless a link is enabled):

- `CRTALO_WEB_PROVIDER` — unset (the default) or `=opentunnel` makes OpenTunnel publishing available, so **Publish** / `tunnel: true` work with zero setup; `=off` turns publishing off for every link on this service (browser links then stay loopback-only and Publish answers unavailable). `CRTALO_WEB_API` overrides the provider API URL; `CRTALO_WEB_PROFILE_DIR` overrides the profile storage (default `<data>/opentunnel`, owner-only, separate from link records).
- `CRTALO_WEB_DIR` — overrides the browser build folder served at `/` (its `index.html` shell, scripts, wasm and fonts). A standard install bundles the viewer, so this is only for a custom or source build.
- `CRTALO_WEB_ORIGIN=https://<route>.<host>` — the exact public origin allowed on upgrades when a tunnel or proxy you run yourself presents one; loopback origins always work for local use. `CRTALO_WEB_BIND` chooses the loopback listen address (default an ephemeral loopback port; non-loopback binds are refused).

**The bundled viewer build.** The page the service serves is the wasm viewer (see `web/README.md` for the client itself), and a standard install bundles it, so an installed service serves browser guests with no build step. From a source checkout, build it once with `scripts/web-build.sh` (needs the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` at the lockfile version; output in `target/web/`). The service finds the folder without configuration: an explicit `CRTALO_WEB_DIR` wins, then looks beside the binary (`<exe>/web`, `<exe>/../web` — local `target/debug`/`target/release` builds find `target/web`), then `<exe>/../share/crtalo/web`, then `target/web` under the working directory; an auto-discovered folder counts only if it is a real directory (not a symlink) holding `index.html`, a `.wasm`, and the `.crtalo-viewer` ownership marker (`scripts/web-build.sh` stamps it into `target/web/`). Manual equivalent for an install without the bundled build: build, then copy the whole `target/web/` folder including its `.crtalo-viewer` marker to `~/.local/share/crtalo/web/` (or set `CRTALO_WEB_DIR`).

Isolated end-to-end setup (synthetic drawing, throwaway data folder; nothing touches your real service or profile):

```sh
cargo build --locked
export WEBTEST=/tmp/crtalo-web-test
mkdir -p $WEBTEST/{data,web}; chmod 700 $WEBTEST/data   # the service refuses a non-private data dir
cp /path/to/browser-build/* $WEBTEST/web/   # index.html, js, wasm, snippets, fonts
printf 'change-me-change-me-change-me-change-me-1234567890' > $WEBTEST/token; chmod 600 $WEBTEST/token
env XDG_DATA_HOME=$WEBTEST/data CRTALO_WEB_DIR=$WEBTEST/web CRTALO_WEB_PROVIDER=opentunnel \
  ./target/debug/crtalo --serve --port 7332 --data-dir $WEBTEST/data --token-file $WEBTEST/token &

TOKEN=$(cat $WEBTEST/token)
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d "{\"drawing\":\"/path/to/synthetic.rune-canvas.json\",\"access\":\"can_edit\"}" \
  http://127.0.0.1:7332/share/links            # note the returned id
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"tunnel":true}' \
  http://127.0.0.1:7332/share/links/<id>/web   # web_url is the public https://…/#v1.… address
curl -s -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7332/share/web/teardown-profile
```

**Tearing the profile down** (`POST /share/web/teardown-profile`, or the same endpoint's refusal when publishing is turned off with `CRTALO_WEB_PROVIDER=off`): the tunnel detaches first, then the provider deletes the tunnel server-side and the local credentials are removed. The server delete comes first by design — if the provider API is unreachable the local profile is kept and the error is reported, rather than orphaning a live tunnel nobody can reach. After a successful teardown nothing re-attaches (and no new origin is ever published silently) until a link is explicitly published again, which provisions a fresh profile with a fresh hostname. Removing the folder yourself (`rm -rf <data>/opentunnel/crtalo`) deletes only the local credentials; the server-side tunnel then expires on the provider's terms.

What the provider sees: connection metadata only (times, sizes, routes) — TLS terminates on your computer, so page content, drawing data and secrets never reach the relay in clear. Hosted pricing, rate limits and terms are the provider's and change independently of Crtalo — Crtalo promises no particular cost, capacity or availability, and a published link works only while both the provider's tunnel and this computer (awake, with the service running) are up. Treat the tunnel as a convenience for reaching your own always-on service, not as hosting. See [Privacy and security](../privacy.md).

## Limits

- Quick links are hosted and joined by open windows only; agent chats do not take part in a room. Persistent links are hosted by the Crtalo service instead (see above), so guests can join with no window open on the owner's computer; the headless service still does not join a room as a guest. A headless chat can create and manage a persistent link for a saved drawing in a service-level script (`crtalo.share.*`, see above).
- A persistent link needs Crtalo 0.14.0 or later on the guest's computer; older builds refuse ticket version 2. The quick-link protocol is unchanged, so a guest on 0.13.x can still join a quick link, but merging inside a room, the reconnect review and the presence fixes are in 0.14.0 and need that version on both sides. A host refuses a guest whose protocol version differs, with a "Protocol version mismatch" message.
- Browser guests have no separate app version to check: they open the web link in any modern browser, always view-only, through the owner's Crtalo service (separate web credential per drawing, served by the bundled viewer). A web link stays on loopback until the owner explicitly publishes it — UI **Publish**, or a chat's `web: true` with `tunnel: true` — through OpenTunnel, which is available by default with zero setup; `CRTALO_WEB_PROVIDER=off` turns publishing off, the tunnel disconnects once the last published link goes away, and the host computer must stay awake with the service running (see above). Browser access and the Dec 19 features around it (shape packs, UML, diagram blocks, smart grid/flow, narration, blur/pixelate, projects) are unreleased after 0.16.2 until the next tag; the non-blocking merge review redesign shipped in 0.15.0 and does not change the Live Share protocol.
- Connections need a network path. Direct connections work where the network lets two computers reach each other; otherwise traffic is relayed, which needs outbound connections to the relay servers.
- Like the rest of Crtalo, Live Share is tested by hand on Linux only; macOS and Windows are unconfirmed (see [Current limitations](../limitations.md)).

See [Privacy and security](../privacy.md) for what leaves your computer, and [Current limitations](../limitations.md) for what is not finished.

## Checking it by hand

The pictures of the Share popover (the owner's "Live via Crtalo service" with its participants) and of a guest window can be made in a sandbox, without the real service or your data folder. Use a spare port (7395 here) and a scratch `CRTALO_HOME` for each side:

1. Make a token file of 48 or more printable characters at `$HOME_SANDBOX/host/config/service-token` (mode 600), then start the sandbox service in the background: `CRTALO_HOME=…/host crtalo --serve --port 7395 --token-file …/host/config/service-token`. Check it answers with `GET /share/links` and the token.
2. Make a copy of a drawing and create a persistent link to it on the sandbox service: `CRTALO_HOME=…/host CRTALO_SERVICE_PORT=7395 crtalo share create <copy> --edit`. Keep the `crtalo://join/…` link.
3. Start the guest first, from its own home, holding the window open for a minute of real time: `CRTALO_HOME=…/guest crtalo --join "<link>" --script hold.json --realtime --snap guest.png --size 1200x800 --at 60`, where `hold.json` has a mark at 0 and at 60 seconds. The guest connects before the script's events run, and its picture is taken at 60 seconds.
4. While the guest is still in the room, take the owner's picture: `CRTALO_HOME=…/host CRTALO_SERVICE_PORT=7395 crtalo --file <copy> --script open-share.json --snap owner.png --size 1200x800 --at 3`, where `open-share.json` clicks the element `share-toggle` at 1 second. The popover then lists the guest as "Direct P2P" and the owner as "Owner · You".
5. Stop the sandbox service (kill the process started in step 1), and check nothing listens on 7395. The real service on 7332 and `~/.local/share/crtalo` are never used by this check.
