# Releasing Crtalo

This guide is for the maintainer. A release is an annotated, signed git tag `vX.Y.Z` on `main`. Installs only ever take tagged, signed code: a stable install downloads the release archives, and a checkout install builds the tag. Cut a release deliberately: `main` moves many times a day, and nobody should get every merge.

## Release checklist

- [ ] `main` is green in the local merge queue (or run `cargo test --locked` in a clean checkout of the release commit).
- [ ] `Cargo.toml` has `version = "X.Y.Z"`, and `Cargo.lock` was updated by `cargo check`.
- [ ] `CHANGELOG.md` has `## [X.Y.Z] - YYYY-MM-DD` from today's `Unreleased`, with short **Highlights**, actionable **Before updating**, readable short sections (**Added**, **Changed**, **Fixed**, **Removed**) and a final **Upgrade notes** block. A fresh `## [Unreleased]` sits above it with a minimal placeholder highlight (not completely blank) so `changelog` and `help_tests` pass. Nothing user-invisible is listed unless it changes behaviour.
- [ ] The release commit is committed.
- [ ] Signed annotated tag `vX.Y.Z` is created and `git verify-tag` passes against `release/allowed_signers`.
- [ ] A checkout update rehearsal from the previous release passes (see [Rehearsing an update from a checkout](#rehearsing-an-update-from-a-checkout)).
- [ ] `main` and `vX.Y.Z` are pushed together; the Release workflow finishes with every asset, `SHA256SUMS.txt`, `install.sh`, `install.ps1` and `skill.md` attached.
- [ ] The downloaded assets pass `release/validate-assets.py --version X.Y.Z`; platform smoke checks are run or explicitly noted as skipped.
- [ ] An actual update from the previous published release is verified (see [Verifying an actual update after publishing](#verifying-an-actual-update-after-publishing)).
- [ ] People are told what changed, pointing at the Upgrade notes and `crtalo update`.

## One-time setup: signing tags with SSH

Tags are signed with your SSH key. You only do this once per machine.

1. Pick the public key you want to sign with. It is the `.pub` file, for example `~/.ssh/id_ed25519.pub`.

2. Tell git to sign with SSH:

   ```bash
   git config --global gpg.format ssh
   git config --global user.signingkey ~/.ssh/id_ed25519.pub
   ```

3. Add the public key to the repository's allowed signers file, with a name for the key and its type:

   ```
   crtalo-release ssh-ed25519 AAAA...rest-of-the-public-key
   ```

   The line goes into `release/allowed_signers`. The name in front is only a label: `crtalo-release` is the convention for this repository, and the key itself is what counts. Copy the key type and the key exactly as they appear in the `.pub` file.

4. **Commit the allowed signers file on `main` before you cut the first signed tag.** The updater checks tags against the file that is compiled into the installed program, so a tag signed with a key that is not in that file is refused.

**Adding or rotating keys takes one release to roll out.** An installed build trusts only the keys that were in `release/allowed_signers` when it was built. A new key therefore works for friends only after they have updated to a release that already contains it. Plan rotations so the old key still signs at least one release after the new key is added, and do not remove the old key until everyone has moved on.

## Cutting a release

1. **Make sure `main` is green.** Everything on `main` has passed the test suite in the local merge queue. There is no test CI, so if you want a fresh check, run `cargo test --locked` in a clean checkout of the commit you want to release. Pushing the tag starts `.github/workflows/release.yml`, which builds and publishes the release.

2. **Bump the version** in `Cargo.toml` (`version = "X.Y.Z"`). Then run `cargo check` once so that `Cargo.lock` picks up the new version. Commit both files.

3. **Write the changelog section.** In `CHANGELOG.md`, rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD` (today's date) and add a fresh `## [Unreleased]` heading above it. Keep the format the updater and Help > What's new parse:

   - `## [Unreleased]` has no release date and is never included in published cumulative update notes. Help > What's new labels it as unreleased and in development.
   - Every published section is `## [X.Y.Z] - YYYY-MM-DD` with `###` headings and `- ` bullets. `CHANGELOG.md` is bundled into the binary, so Help > What's new shows this section offline.
   - Start with a short **Highlights** list for people, then **Before updating** for anything to do before the update.
   - Put the user-visible changes under **Added**, **Changed**, **Fixed**, **Removed** and **Security** as they apply, in short readable sections. Preserve technical and upgrade detail; do not list internal refactors unless they change behaviour.
   - End with **Upgrade notes** (technical detail, migrations, drawings that need this version, `/reload` reminders). An update preview lifts `Before updating` and `Upgrade notes` into a prominent panel above cumulative release notes, grouped by release, so keep the actionable lines there.

4. **Commit** the changelog with the version bump, for example:

   ```bash
   git commit -am "Release Crtalo X.Y.Z"
   ```

5. **Tag the commit with a signed annotated tag:**

   ```bash
   git tag -s vX.Y.Z -m "Crtalo X.Y.Z"
   ```

   Check the signature before you push. It should say `Good "git" signature`:

   ```bash
   git -c gpg.ssh.allowedSignersFile=release/allowed_signers verify-tag vX.Y.Z
   ```

   The `-c` option makes git check against the signers file in the repository, the same file the updater uses.

   If `git verify-tag` says the key is not allowed, the key is missing from `release/allowed_signers` on this commit. Go back to the one-time setup.

6. **Push the branch and the tag together:**

   ```bash
   git push origin main vX.Y.Z
   ```

   The tag starts `.github/workflows/release.yml`. It builds the Linux x86_64 tarball, both macOS DMGs (arm64 and x86_64) and the Windows Setup plus portable zip, then attaches them to a GitHub Release. Each job first builds the browser viewer fresh with `scripts/web-build.sh` and packs it with the program (`web/` in the tarball and the portable zip, `Contents/Resources/web` in each DMG app bundle, `web/` installed by the Setup), so no release ships without it and nothing is downloaded at install or update time; `release/validate-assets.py` fails a set that is missing it. The release notes are this changelog section; a missing section makes the workflow fall back to generated notes, which the updater will then supplement from the tag's `CHANGELOG.md`. Only Linux is tested before a release. The workflow builds macOS and Windows but does not run them, so if someone uses one of them, ask them to report how `crtalo update` went. If a release turns out broken, fix it on `main` and cut the next patch release. Do not move a tag that friends may already have fetched.

7. **Check the release, then tell the people who use it.** Wait for the workflow to finish and confirm the release has every asset, `SHA256SUMS.txt`, `install.sh`, `install.ps1` and `skill.md`. Download the assets and validate them offline with `python3 release/validate-assets.py --dir /path/to/assets --version X.Y.Z`; run the manual platform smoke checks with the kit in `release/` (`platform-smoke.sh`, `platform-smoke.ps1`; see [docs/features/platform.md](features/platform.md)). Then do the actual update check in the next section. Point people at the Upgrade notes in the changelog section, and at `crtalo update`.

## Rehearsing an update from a checkout

Before you push a tag, rehearse the update from the previous release using a local bare clone as the update remote. This exercises the signed tag check, cumulative notes, build, switch, migration and rollback against a checkout source. Everything happens under a scratch `CRTALO_HOME` and a bare clone, so your real install, data and service are not touched.

1. Make a local bare clone of the repository to act as the "remote", and a scratch root for the rehearsal:

   ```bash
   REHEARSE=/tmp/crtalo-rehearsal
   rm -rf "$REHEARSE"
   mkdir -p "$REHEARSE"
   git clone --bare ~/dev/crtalo "$REHEARSE/remote.git"
   ```

2. Install the **previous** release into a scratch home, recording it as a stable-channel checkout install so `crtalo update` looks at release tags (a plain checkout install records the `checkout` channel and refuses to update until you pass `--channel stable` or reinstall):

   ```bash
   export CRTALO_HOME="$REHEARSE/home"
   git -C ~/dev/crtalo checkout v<previous>
   bin/install --skip-integration --channel stable
   git -C ~/dev/crtalo checkout -
   ```

   `CRTALO_HOME` moves every folder the program uses under one directory, so it never reads or writes your real settings. `bin/install` passes `--from-checkout` to the built `crtalo install`; the scratch installer keeps `$CRTALO_HOME/bin/crtalo` as the launcher.

3. Point the scratch install's recorded source at the local bare clone, and push the candidate tag there. The updater verifies the tag against the signers compiled into the installed build, so create the candidate tag with your signing key (step 5 of the checklist) and push it to the bare clone. If the candidate commit is not in the clone yet, pushing the tag brings it along.

   ```bash
   python3 - "$CRTALO_HOME/data/install.json" "$REHEARSE/remote.git" <<'PY'
   import json, sys
   path, remote = sys.argv[1], sys.argv[2]
   data = json.load(open(path))
   data.setdefault("source", {})["remote"] = remote
   json.dump(data, open(path, "w"), indent=2)
   open(path, "a").write("\n")
   PY
   git -C ~/dev/crtalo push "$REHEARSE/remote.git" v<new>
   ```

   Use the scratch launcher explicitly (`"$CRTALO_HOME/bin/crtalo"`) so a `crtalo` on `PATH` cannot touch the real install.

4. Check, update, verify and roll back in the scratch home:

   ```bash
   "$CRTALO_HOME/bin/crtalo" update --check --json
   "$CRTALO_HOME/bin/crtalo" update --yes --json
   "$CRTALO_HOME/bin/crtalo" --version
   "$CRTALO_HOME/bin/crtalo" doctor
   "$CRTALO_HOME/bin/crtalo" rollback --yes
   "$CRTALO_HOME/bin/crtalo" --version
   "$CRTALO_HOME/bin/crtalo" doctor
   ```

   In `update --check --json`, check `available.version` is the candidate, `available.notes` contains the cumulative sections between the installed and target release (never `Unreleased`), and `error` is null. For extra coverage, install a release two or more versions behind: the notes should include every skipped release and the app's update preview should show the upgrade actions panel above the notes. If the update or migration fails, Crtalo keeps the previous build or puts it back and says so; `doctor` tells you what state it is in.

5. Unset `CRTALO_HOME` and delete the scratch root when done:

   ```bash
   unset CRTALO_HOME
   rm -rf "$REHEARSE"
   ```

   Side note: a plain `bin/install` in a working checkout installs on the `checkout` channel; updating it without flags refuses with "run bin/install there again, or use `crtalo update --channel stable` (or edge)". This rehearsal deliberately records `--channel stable` so it tests the release-update path.

## Verifying an actual update after publishing

A checkout rehearsal proves the tag, notes, build and rollback logic, but it does not test the published GitHub Release archives or the real install path. After the workflow finishes and the release is published, verify an actual update from the previous published release:

1. **Use a real previous-release install, not a checkout.** Either on the maintainer's machine (after confirming the currently installed version is the previous release, not a checkout build) or in a scratch home installed from the previous GitHub release (for example with `CRTALO_VERSION=<previous>` from the release's `install.sh`). For a scratch home, run every command with `"$CRTALO_HOME/bin/crtalo"` explicitly.

2. **Check the preview without installing:**

   ```bash
   crtalo update --check --json
   ```

   Confirm `installed.version` is the previous release, `available.version` is `X.Y.Z`, `available.ref` is `vX.Y.Z`, and `available.notes` is cumulative: it contains the target `## [X.Y.Z]` section and any sections skipped since the installed version, without `## [Unreleased]`. In the app, **Settings > Check for updates** should show the preview with the **Before updating** / **Upgrade notes** panel above the release notes, and **Install** plus **Cancel** (and **Skip this version** for a launch-check popup). To test cumulative preview explicitly, install an older published release in a scratch home first and check again.

3. **Install the update and confirm the new build is live:**

   ```bash
   crtalo update --yes --json
   crtalo --version
   crtalo doctor
   ```

   The JSON should end with `phase: "done"`, the new version and install path. `crtalo doctor` should report the installed version, data version, service version (when a service is installed) and agent skills without failures; the updater restarts an installed service by itself and the service record should report the new version within its wait window. If an OpenCode chat is open, run `/reload` to pick up the new skill and tool surface.

4. **Verify the running app and service.** Open Crtalo and check **Help > What's new**: the installed version and release date come from the bundled `CHANGELOG.md` and match `X.Y.Z`, its highlights and previous releases are shown offline, and the Unreleased section is marked in development when present. If the release changes the service, run `crtalo selftest --json` (it needs the running service, or a scratch service on a spare port with `CRTALO_SERVICE_PORT`) and confirm a small diagram still renders. For a stable install, run `crtalo update --check --json` once more: `available` should be null and `error` null.

5. **Exercise rollback only if needed.** On a scratch home, `crtalo rollback --yes` should restore the previous build and `crtalo doctor` should agree; in a real install it restores the previous build and any settings snapshot the migration took. Roll back deliberately (drawings are never bulk-restored).

6. **Record the result.** Note the version verified, the previous version it updated from, whether the notes were cumulative, and any platform smoke checks skipped (macOS and Windows are built by CI but not run here). If something failed, fix it on `main` and release a patch rather than moving the tag.

## After the release

- Start the next development version: bump `Cargo.toml` to the next version only when you start the next release, and add a new `## [Unreleased]` section to `CHANGELOG.md` with **Highlights**, **Before updating**, short change sections and **Upgrade notes** as the work lands. The bundled changelog in builds made from that `Unreleased` shows it as unreleased and in development.
- Note any new allowed signer, or any key rotation, in the Upgrade notes of the release that adds it.
