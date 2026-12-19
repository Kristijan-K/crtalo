# Browser sharing with Rune Web and OpenTunnel

**Status: proposal for review. No implementation authorized.** Based on Crtalo `f968fe2`,
Rune `22c732e` and OpenTunnel `2a550bf`. All milestones below are proposed work.

**Recommendation:** approve **A only** first. Prove that a phone and a desktop browser
can render and navigate a real Crtalo drawing locally with Rune. If that works, add live
viewing, then opt-in editing. Keep native Quick links and Persistent links on iroh.

## Handoff to the implementing agent

> Implement only the milestone named by the owner from `docs/next/web-share.md`.
> Read the repository instructions, `crtalo-dev`, [Live Share](../features/live-share.md)
> and the source references below. Work in a fresh feature worktree from current `main`.
> If this proposal is still on a separate branch, read it there; do not merge it yourself.
> Check the current pins and document any drift. Use synthetic drawings and an isolated
> data directory. No public tunnel, external upload, service restart, install, release or
> delegation without explicit authorization. Stop at the milestone gate. Return the branch,
> changed files, reproducible commands, test results, visual evidence, measured costs,
> untested cases and a recommendation to proceed, revise or stop.

Each milestone must leave existing desktop builds, old saved drawings, tickets and native
collaboration usable. Run `cargo test --locked`, `cargo clippy --all-targets -- -D warnings`
and `cargo fmt --check` locally, plus the WASM build and milestone checks. Record unrelated
baseline failures separately. Follow the local merge queue workflow; no new CI. Do not
start a later milestone to work around a failed gate.

## User experience

An owner opens a saved drawing, selects **Share → Persistent link → Enable browser access**
and sees what will be shared before connecting to a provider. For an existing link, use
**File → Live connections → Enable browser access**. Reuse its room. If the drawing already
has a persistent room, direct the owner to it instead of creating a competing file lease.

- Off by default. **View only** is the initial browser permission even in an editable
  room. Show **Can edit** only after milestone D and only when the room permits it.
- Explain: “Anyone with this URL can read the drawing, including hidden layers, and keep
  a copy. Your computer must stay awake with the Crtalo service running. Browser traffic
  passes through OpenTunnel.” Confirm before first use. Show provider, expiry and access.
- Show **Starting**, **Ready · Copy web link**, **Reconnecting** or **Unavailable**.
  Keep **Copy native link** separate. Show web guests, their access and **Kick** in Live
  connections. A bridge failure leaves native participants connected.
- A guest opens HTTPS in a browser without installing Crtalo. Show a neutral loading page,
  optional display name and **Join**. No title, thumbnail or participant names before
  admission. Fit the drawing initially; pan, zoom and **Fit** affect only that guest.
  Show view/edit state and connection health without obscuring the canvas.
- On a phone, use safe-area insets, large controls, one-finger pan in view mode, pinch
  about the gesture midpoint and a compact bottom toolbar. In edit mode, distinguish
  drawing from two-finger navigation. Cancel an interrupted stroke safely. Verify rotation,
  virtual keyboard, text composition and background/resume on real devices.

**First release boundary:** live viewing on persistent rooms. No new quick-link hosting,
anonymous public gallery, cloud storage, agent access, passwords, comments, offline editing,
native transport fallback or promise of desktop feature parity. The browser receives scene
data. View-only prevents mutation; it cannot prevent copying or screenshots.

## A. Local Rune feasibility build — first assignment

**Question:** can we render the existing document model with the real renderer within a
reasonable mobile download and interaction budget? No collaboration, SDK or public route.

1. Reproduce the pinned Rune [`WEB.md`](https://github.com/anomalyco/rune/blob/22c732ed89a68805a00ee3542e1dd9cab2f694c0/WEB.md)
   example first. Check `rustup target list --installed`, `wasm-bindgen --version` and
   the resolved lockfile. Rune's guide uses `wasm32-unknown-unknown`, Python 3.11+ and
   `wasm-bindgen-cli` 0.2.129; match the actual binding version. Report missing tools.
   Keep the dependency revision and matching Cargo patches fixed during this experiment.
2. Add a minimal `cdylib` browser entry point with `#[wasm_bindgen(start)]`, a Rune
   `AppSpec` and state for document, camera, assets and load errors. Prefer a small shared
   library surface over importing `src/main.rs`. Start at `src/scene.rs` (`Document`),
   `src/render/mod.rs` (`RenderContext::new`, `render::document`) and `src/assets.rs`.
   `src/view/canvas.rs` depends on `AppState`, tile caches and gesture state; defer those.
   Trace actual dependencies including component libraries, fonts, image decode and time.
   Share source with native; do not fork a second renderer or substitute a screenshot.
3. Gate native dependencies and modules in `Cargo.toml` and Rust at the target boundary.
   Keep desktop dialogs, tooling, process and filesystem access, Tokio's native runtime,
   iroh, Axum and blocking HTTP off the browser path. Disable Rune `hot` and
   `native-file-dialog` for WASM. Use `rune::time::Instant` where appropriate. Audit
   randomness, threads, font loading and path-based assets. Use in-memory fixture assets
   and redistributable fonts. No requirement for desktop users to install WASM tools.
4. Provide a repeatable local build command using the pinned `scripts/web-build.sh` from
   the Crtalo workspace, e.g. `"$RUNE_DIR/scripts/web-build.sh" <package> --out target/web`.
   Document the actual package and command. Serve all generated files including `snippets/`
   and `application/wasm`, bound to `127.0.0.1` for desktop. Use an approved secure test
   origin for a physical device; plain LAN HTTP does not establish WebGPU support.
5. Compare the same synthetic scene on native and web: wrapped text, a bound arrow,
   stroke, rotated shape, component and transparent image. Add a dense fixture (~1,000
   elements). Check clipping, font metrics, image alpha, connector endpoints, fit,
   drag and pinch. Exercise WebGPU and WebGL2 fallback separately. Provide a readable
   error if neither initializes. Confirm navigation does not mutate document content.

**Gate A:** show native/browser captures at matching viewport and a phone-sized capture.
Record browser, OS, hardware, backend, fixture size, raw/compressed bytes including fonts,
cold and warm time to interactive, pan frame times and peak memory where measurable.
Initial review targets: usable small scene within 5 seconds at 20 Mbps with cold cache,
and p95 pan frame time ≤33 ms on the reference phone. Report misses and profiling evidence;
these are proposed budgets, not measured results. Emulation alone leaves device support
unverified. If reuse requires a broad desktop rewrite, stop with the dependency blockers,
smallest extraction proposal and cost of a read-only alternative. Do not switch frameworks.

## B. Live viewer on a private test origin

Implement a separate guest HTTP/WebSocket listener and a browser adapter. Exercise it
locally before any provider integration. Keep application state and saving in the existing
background service. The browser renders locally; only scene changes, images and presence
cross the connection.

### Room and permission boundaries

| Existing code | Required change |
|---|---|
| `src/collab/links.rs` | Add optional, backward-readable web settings to `LinkRecord`. Missing means off. Store a separate random 32-byte web secret and permission ceiling. Redact secrets in debug output, lists and logs. Preserve owner-only storage. |
| `src/collab/service_host.rs` | Share record/status checks, `seat`, `LiveRoom`, lease, expiry, join log and persistence. Authenticate web credentials separately. Atomically reserve a guest slot across both transports, release on failed welcome or disconnect. |
| `src/collab/serve.rs`, `room.rs` | Extract shared registration, ordered delivery, cleanup and validated commit handling from QUIC I/O. Preserve independent readers and late-close protection. Never create a second writer or trust a browser-supplied identity. |
| `src/collab/mod.rs`, `protocol.rs` | Define versioned web messages. Preserve native framing. `LinkTransport` is a closed serialized enum: keep web labels in service/UI metadata and provide a backward-readable native peer representation. Test an older guest in a mixed room. |
| `src/view/share.rs`, `src/view/live_connections.rs` | Owner controls call the authenticated local management interface only. Expose status and errors separately from native network health. |

**Check before serving any guest:** at the reviewed revision `ServiceHost::seat` constructs
`HostRoom::new`, which defaults to `ReadWrite`. Verify the stored access is applied **before**
registration on first load, idle reload and restart. Add failing regression coverage where
missing. Reconcile owner `SetAccess` with persisted access. Serialize policy changes with
admission and commit so stale connections cannot write after a downgrade.

Effective web edits require **all** of: live enabled record, current credential generation,
editable room and web grant, editable document and compatible client features. B and C
always refuse edits and uploads. Only the service can grant capabilities. Browser joins
cannot present owner proofs, native tickets, requested peer IDs, admin commands or AI jobs.

### Web protocol v1

- Serve only `GET /`, an explicit manifest of same-origin static build files and the
  `/v1/live` WebSocket upgrade. Use WSS in production. No drawing paths or management
  endpoints. Use `https://<route>.<profile-host>/#v1.<link-id>.<base64url-secret>`.
  Extract the fragment into memory and clear it via `history.replaceState` immediately.
  Reconnect within the tab; after refresh ask to reopen the invitation. Never send the
  secret in a request URL, cookie, analytics, crash report or WebSocket subprotocol.
- First text frame within 5 seconds: `Join {version, link, secret, name, features}`.
  Limit to 4 KiB, enforce strict schemas and reject unexpected fields. Verify before
  loading a drawing. Use generic failures for bad credentials. Send `Welcome` with
  server-assigned peer, effective access, room instance, sequence and projected snapshot.
  Order subsequent commits after that exact snapshot. Detect gaps and resnapshot.
- Allow `Presence`, `AssetGet` and heartbeat only from viewers after admission. Send
  `Commit`, peer changes, `AccessChanged` and `Ended` as applicable. Define an explicit
  field allowlist for snapshots **and** updates. Never serialize a raw `Welcome` or
  `SyncDelta`: `meta.lineage.base_doc` can contain a previous drawing. Exclude history,
  local paths, private job data, unused assets and credentials. Advance sequence even
  when a commit changes only excluded fields. Render text as data; disable external fetches.
- Transfer images as bounded binary chunks on the admitted socket, interleaved with control
  messages. Check every requested digest against current drawing references, including
  components. No folder enumeration or arbitrary file reads. Bound decoded pixels, total
  bytes, concurrent requests and outstanding queue bytes. Use `MAX_CONTROL_BYTES` and
  `MAX_ASSET_BYTES` as upper bounds, reject oversized messages before allocation. Coalesce
  cursors; disconnect slow consumers for resync rather than dropping commits. Do not feed
  a slow web client through an unbounded queue.
- On transient loss, show **Reconnecting**, back off with jitter, reauthenticate and fetch
  current state. Guard newer connections from old cleanup. Stop retries on terminal refusals.
  Clear sensitive in-memory state when leaving. No persistent browser storage of drawings.

**Gate B:** owner, native guest and desktop/mobile web viewers see the same edits and
images. Close the owner window and verify a native guest can still edit, the service saves
and viewers stay live. Test concurrent joins at capacity, large strokes
under cursor traffic, missing assets, stale sockets, service restart, lease contention,
feature mismatch and invalid/oversized frames. Prove denied actions leave file, assets and
sequence unchanged. Include a fixture with deleted content in lineage and verify it never
appears in web payloads. Run the existing native sharing regression suite.

## C. Opt-in OpenTunnel delivery

Use the [Rust SDK](https://github.com/anomalyco/opentunnel/blob/2a550bf14c1f60ba41fe0ff484d8e3bceb42c5e5/crates/opentunnel/README.md)
behind a small provider interface for start, readiness, origin, status and shutdown.
Use a fake provider for automated tests. Pin the reviewed SDK version. Use one isolated,
durable Crtalo profile and stable random route per installation, shared across enabled
drawings. Persist provider credentials separately from link records with restrictive
permissions. Derive the hostname from SDK state. Bind the dedicated listener to an
ephemeral loopback port, attach only that port, wait for readiness and verify the HTTPS
page and WSS handshake before offering Copy. On shutdown detach before releasing the port.

**Never route the headless MCP/API port.** The [trust boundary](https://github.com/anomalyco/opentunnel/blob/2a550bf14c1f60ba41fe0ff484d8e3bceb42c5e5/docs/trust-boundary.md)
means remote visitors look local. Require the exact configured Host and browser Origin
on upgrades plus independent authentication. Ignore forwarding headers. Rate-limit
handshakes globally and by link with bounded state; loopback is not a guest identity.
Block cross-origin access, framing, third-party scripts, arbitrary path serving and
referrers. Use a restrictive CSP compatible with the Rune build, `nosniff` and `no-store`
for the shell and sensitive responses. Cache only immutable hashed public assets.
Package the tested WASM, JS, snippets and fonts together with the matching service;
missing or mismatched assets disable web sharing with a clear error.

| Owner action or event | Result |
|---|---|
| Pause, expiry, Stop all or persistent sharing off | Reject new admissions and end affected sockets immediately. Stop bridge and listener when no enabled active links remain. |
| Resume or renew | Preserve URL if credentials and provider origin are unchanged. Recheck access on join. |
| Disable web or rotate web URL | Invalidate old web secret and sessions. Leave native access alone. Re-enabling creates a fresh secret. |
| Rotate the whole link or revoke | Invalidate both transports; revoke deletes the web grant. Kick ends that session; a bearer can rejoin until rotation. |
| Provider interruption, sleep or restart | Native sharing stays independent. Retry with backoff while permitted. Restore the same origin or explicitly report a changed URL; never silently publish another origin. |

**Gate C:** only with explicit permission, test a synthetic drawing from a separate network
including real iOS Safari and Android Chrome. Verify TLS, WebSocket upgrade, cold load,
mobile backgrounding, route reuse after restart, simulated bridge failure, expiry and
last-link shutdown. Confirm no secrets in logs and no public management routes. Document
provider metadata exposure, bandwidth dependence, costs, support limits and removal
instructions in the [privacy](../privacy.md), [limitations](../limitations.md) and Live
Share docs. Check current hosted terms and permitted distribution before public rollout.
The [MIT license](https://github.com/anomalyco/opentunnel/tree/2a550bf14c1f60ba41fe0ff484d8e3bceb42c5e5)
does not guarantee hosted pricing, availability or unlimited traffic. If unsuitable,
stop for a provider decision. Self-hosting has operating costs.

## D. Browser editing — separate approval

Start with selection, move/resize, shapes, connectors, text, pen, delete and undo/redo.
Reuse native geometry, hit testing, command logic and `SyncDelta` where portable.
Offer a compact touch layout. Test finger and stylus behavior; promise pressure support
only where verified. Defer image uploads until quota and admission checks are implemented.

- Issue a **fresh** web URL before raising access. Never upgrade previously distributed
  viewer URLs to editor rights. Downgrade immediately, invalidate outstanding edit grants
  and require explicit reissue before restoring edits. Do not change native permissions.
- Accept only validated element operations with `op_id` and `base_seq`. Reject stale or
  conflicting changes with a visible review path. Preserve fields omitted from the web
  projection. Reject changes to private metadata, file settings and unsupported features.
  Use the existing room's claims, validation, commit and persistence paths.
- Track unconfirmed edits in memory and acknowledge via authoritative commits. Bind
  reconnect to a server-issued resume credential scoped to peer, grant and room instance.
  Deduplicate by author and operation ID. On instance change or lost dedupe history,
  reconcile before replay; never silently overwrite newer work. Show pending changes and
  warn before leaving. Disable new writes while disconnected.

**Gate D:** demonstrate simultaneous native and web edits, mobile text and pen input,
undo without reverting another guest's work, reconnect after a lost acknowledgement,
conflict handling, downgrade during a gesture and rejection of forged writes. Reopen the
saved file natively and compare the result. List unsupported desktop tools explicitly.
Do not enable editing by default.
