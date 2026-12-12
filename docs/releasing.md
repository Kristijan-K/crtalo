# Releasing Crtalo

This guide is for the maintainer. A release is an annotated, signed git tag `vX.Y.Z` on `main`. Installs only ever take tagged, signed code: a stable install downloads the release archives, and a checkout install builds the tag. Cut a release deliberately: `main` moves many times a day, and nobody should get every merge.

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

3. **Write the changelog section.** In `CHANGELOG.md`, rename the `## [X.Y.Z] - Unreleased` heading to the version and today's date, for example `## [0.2.0] - 2026-12-20`. Check that it has:

   - the sections **Added**, **Changed**, **Fixed** and so on, as they apply,
   - an **Upgrade notes** block at the end, even if it only says there is nothing to do,
   - nothing that users cannot see, such as internal refactors, unless it changes behaviour.

   Add a fresh `## [Unreleased]` heading above it if you want somewhere to collect the next changes.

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

   The tag starts `.github/workflows/release.yml`. It builds the Linux x86_64 tarball, both macOS DMGs (arm64 and x86_64) and the Windows Setup plus portable zip, then attaches them to a GitHub Release along with `SHA256SUMS.txt` and the `install.sh` / `install.ps1` entry points.

   Only Linux is tested before a release. The workflow builds macOS and Windows but does not run them, so if someone uses one of them, ask them to report how `crtalo update` went. If a release turns out broken, fix it on `main` and cut the next patch release. Do not move a tag that friends may already have fetched.

7. **Check the release, then tell the people who use it.** Wait for the workflow to finish and confirm the release has every asset and `SHA256SUMS.txt`. You can validate downloaded release assets and run the manual platform smoke checks with the kit in `release/` (`validate-assets.py`, `platform-smoke.sh`, `platform-smoke.ps1`; see [docs/features/platform.md](features/platform.md)). Point people at the Upgrade notes in the changelog section, and at `crtalo update`.

## Testing an update locally first

Before you push a tag, rehearse the update on your own machine. Everything below happens in scratch folders, so your real install and data are not touched.

1. Make a local bare clone of the repository to act as the "remote":

   ```bash
   git clone --bare ~/dev/crtalo /tmp/odh-remote.git
   ```

   (Use a path of your own; `/tmp` is fine for a throwaway rehearsal.)

2. Push the candidate tag into that bare clone:

   ```bash
   git push /tmp/odh-remote.git vX.Y.Z
   ```

3. Install the previous version into a scratch home. `CRTALO_HOME` moves every folder the program uses under one directory, so it never reads or writes your real settings:

   ```bash
   export CRTALO_HOME=$(mktemp -d)/odh
   git -C ~/dev/crtalo checkout <previous tag>   # for example v0.2.0
   bin/install --skip-integration
   ```

   Go back to your branch afterwards with `git checkout -`.

4. Point the installed build at the local bare clone and update. The remote is recorded in the install manifest when you install from a checkout, so install from a checkout whose `origin` is the bare clone, or edit `install.json` in `$CRTALO_HOME/data` to change its `source.remote`:

   ```bash
   crtalo update --check --json
   crtalo update --yes
   crtalo doctor
   crtalo rollback --yes
   ```

5. Unset `CRTALO_HOME` when you are done, and delete the scratch folders.

If the update fails, Crtalo keeps the previous version or puts it back, and says so in its output. Check `crtalo doctor` before you try again.

## After the release

- Start the next development version: bump `Cargo.toml` to the next version only when you start the next release, and add a new `## [Unreleased]` section to `CHANGELOG.md`.
- Note any new allowed signer, or any key rotation, in the Upgrade notes of the release that adds it.
