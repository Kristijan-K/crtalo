#!/bin/sh
# Install Crtalo for the current user from a GitHub release.
#
#   curl -fsSL https://crtalo.app/install.sh | sh
#   curl -fsSL https://crtalo.app/install.sh | sh -s -- --version 0.6.0
#   curl -fsSL https://crtalo.app/install.sh | CRTALO_VERSION=0.6.0 sh
#   ./install.sh --dry-run
#
# https://crtalo.app/install.sh redirects to this release's install.sh. The version is the --version
# flag, then CRTALO_VERSION, then the latest release.
#
# The script downloads the release asset and SHA256SUMS.txt, verifies the checksum, then hands over
# to `crtalo install`, which writes the stable per-user launcher, the desktop entry and the OpenCode
# skill. It never prompts and never reads standard input, so `curl | sh` is safe.
set -eu

REPO="Kristijan-K/crtalo"
API_URL="https://api.github.com/repos/${REPO}/releases/latest"
DOWNLOAD_URL="https://github.com/${REPO}/releases/download"
LATEST_URL="https://github.com/${REPO}/releases/latest"
DOCS_URL="https://github.com/Kristijan-K/crtalo/blob/main/docs/install.md"

usage() {
	cat <<'EOF'
Usage: install.sh [--version VERSION] [--launcher PATH] [--dry-run] [--help]

Installs Crtalo for the current user from a GitHub release. It downloads the release asset and
SHA256SUMS.txt, verifies the SHA-256 checksum, and runs `crtalo install`, which copies the program
to the stable per-user launcher and writes the desktop entry and the Crtalo skill for each coding
agent it finds.

Options:
  --version VERSION  Install this version instead of the latest release (v0.6.0 or 0.6.0).
                     Overrides CRTALO_VERSION.
  --launcher PATH    Write the Crtalo launcher at PATH instead of the default per-user location.
  --dry-run          Print the version, asset, URL and destination; download nothing.
  -h, --help         Show this help.

Environment:
  CRTALO_VERSION     The version to install when --version is not given, for example 0.6.0.
  GITHUB_TOKEN       Optional. Used for the GitHub API lookup of the latest release.

Examples:
  curl -fsSL https://crtalo.app/install.sh | sh
  curl -fsSL https://crtalo.app/install.sh | sh -s -- --version 0.6.0
  curl -fsSL https://crtalo.app/install.sh | CRTALO_VERSION=0.6.0 sh
  ./install.sh --dry-run
  ./install.sh --launcher "$HOME/bin/crtalo"

On Windows, use install.ps1 instead:
  irm https://crtalo.app/install.ps1 | iex

Docs: https://github.com/Kristijan-K/crtalo/blob/main/docs/install.md
EOF
}

die() {
	printf 'install.sh: %s\n' "$*" >&2
	exit 1
}

version=""
launcher=""
dry_run="no"

while [ "$#" -gt 0 ]; do
	case "$1" in
	--version)
		[ "$#" -ge 2 ] || die "--version needs a version, for example 0.2.1."
		version=$2
		shift 2
		;;
	--version=*)
		version=${1#--version=}
		shift
		;;
	--launcher)
		[ "$#" -ge 2 ] || die "--launcher needs a path."
		launcher=$2
		shift 2
		;;
	--launcher=*)
		launcher=${1#--launcher=}
		shift
		;;
	--dry-run)
		dry_run="yes"
		shift
		;;
	-h | --help)
		usage
		exit 0
		;;
	*)
		die "Unknown argument: $1. Run with --help for the options."
		;;
	esac
done

# CRTALO_VERSION names the version when no --version flag does. The flag wins.
if [ -z "$version" ] && [ -n "${CRTALO_VERSION:-}" ]; then
	version=$CRTALO_VERSION
fi

command -v curl >/dev/null 2>&1 || die "curl is required to download Crtalo."

os=$(uname -s 2>/dev/null || true)
case "$os" in
Linux) platform="linux" ;;
Darwin) platform="macos" ;;
*)
	die "Unsupported operating system: ${os:-unknown}. On Windows, use install.ps1: irm https://crtalo.app/install.ps1 | iex"
	;;
esac

arch=$(uname -m 2>/dev/null || true)

# The newest release tag. The GitHub API answers first. When it is rate limited or blocked, the
# redirect of the latest-release page names the same tag, so an install still works.
latest_version() {
	tag=""
	if [ -n "${GITHUB_TOKEN:-}" ]; then
		release_json=$(curl -fsSL --proto '=https' --retry 3 \
			-H "Accept: application/vnd.github+json" \
			-H "Authorization: Bearer ${GITHUB_TOKEN}" \
			"$API_URL") || release_json=""
	else
		release_json=$(curl -fsSL --proto '=https' --retry 3 \
			-H "Accept: application/vnd.github+json" \
			"$API_URL") || release_json=""
	fi
	if [ -n "$release_json" ]; then
		tag=$(printf '%s\n' "$release_json" |
			sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' |
			head -n 1)
	fi
	if [ -z "$tag" ]; then
		final_url=$(curl -fsSLI --proto '=https' --retry 3 -o /dev/null -w '%{url_effective}' "$LATEST_URL") || final_url=""
		case "$final_url" in
		*/releases/tag/*) tag=${final_url##*/} ;;
		esac
	fi
	[ -n "$tag" ] || return 1
	printf '%s\n' "${tag#v}"
}

if [ -n "$version" ]; then
	version=${version#v}
else
	version=$(latest_version) ||
		die "Could not find the latest Crtalo release. Name a version with --version vX.Y.Z or CRTALO_VERSION=X.Y.Z."
fi

case "$version" in
'' | *[!0-9.]*)
	die "Invalid version: ${version:-empty}. Use a numeric version such as 0.2.1 or v0.2.1."
	;;
esac

case "${platform}:${arch}" in
linux:x86_64 | linux:amd64)
	asset="crtalo-${version}-linux-x86_64.tar.gz"
	;;
linux:aarch64 | linux:arm64)
	die "There is no Linux ARM build published yet. Only Linux x86_64 is built; for other architectures, build Crtalo from source: ${DOCS_URL}"
	;;
linux:*)
	die "Unsupported Linux architecture: ${arch:-unknown}. Only x86_64 is built; build Crtalo from source: ${DOCS_URL}"
	;;
macos:arm64 | macos:aarch64)
	asset="Crtalo-${version}-macos-arm64.dmg"
	;;
macos:x86_64 | macos:amd64)
	asset="Crtalo-${version}-macos-x86_64.dmg"
	;;
macos:*)
	die "Unsupported macOS architecture: ${arch:-unknown}. Use the arm64 or x86_64 build, or build Crtalo from source: ${DOCS_URL}"
	;;
esac

crtalo_home=${CRTALO_HOME:-}
case "$crtalo_home" in
/*) ;;
*) crtalo_home="" ;;
esac
home=${HOME:-}

if [ -n "$launcher" ]; then
	destination=$launcher
	path_dir=$(dirname "$launcher")
elif [ -n "$crtalo_home" ]; then
	destination="${crtalo_home}/bin/crtalo"
	path_dir="${crtalo_home}/bin"
elif [ -n "$home" ]; then
	path_dir="${home}/.local/bin"
	if [ "$platform" = "macos" ]; then
		destination="${home}/Applications/Crtalo.app/Contents/MacOS/crtalo"
	else
		destination="${path_dir}/crtalo"
	fi
else
	destination="the default per-user launcher"
	path_dir=""
fi

asset_url="${DOWNLOAD_URL}/v${version}/${asset}"

if [ "$dry_run" = "yes" ]; then
	printf 'Crtalo installer (dry run)\n'
	printf '  version:     %s\n' "$version"
	printf '  platform:    %s/%s\n' "$platform" "${arch:-unknown}"
	printf '  asset:       %s\n' "$asset"
	printf '  url:         %s\n' "$asset_url"
	printf '  checksums:   %s\n' "${DOWNLOAD_URL}/v${version}/SHA256SUMS.txt"
	printf '  destination: %s\n' "$destination"
	printf 'Nothing was downloaded.\n'
	exit 0
fi

check_glibc() {
	glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null || true)
	case "$glibc" in
	"glibc "*) glibc=${glibc#glibc } ;;
	*) glibc="" ;;
	esac
	glibc_major=${glibc%%.*}
	glibc_rest=${glibc#*.}
	glibc_minor=${glibc_rest%%.*}
	glibc_ok="yes"
	case "${glibc_major}${glibc_minor}" in
	'' | *[!0-9]*) glibc_ok="no" ;;
	esac
	if [ "$glibc_ok" = "yes" ]; then
		if [ "$glibc_major" -lt 2 ] || { [ "$glibc_major" -eq 2 ] && [ "$glibc_minor" -lt 35 ]; }; then
			glibc_ok="no"
		fi
	fi
	if [ "$glibc_ok" != "yes" ]; then
		printf 'install.sh: Crtalo needs glibc 2.35 or newer on Linux, but this system reports %s.\n' "${glibc:-no glibc version (musl?)}" >&2
		printf 'install.sh: Supported distributions: Ubuntu 22.04+, Debian 12+, Fedora 36+, Arch Linux, openSUSE Leap 16, RHEL 10 / EL10.\n' >&2
		printf 'install.sh: On Alpine or another musl system, build Crtalo from source: %s\n' "$DOCS_URL" >&2
		exit 1
	fi
}

verify_sha256() {
	file=$1
	name=$2
	sums=$3
	expected=$(tr -d '\r' <"$sums" | awk -v name="$name" '
		{
			listed = $2
			sub(/^\*/, "", listed)
			if (listed == name) { print $1; exit }
		}')
	[ -n "$expected" ] || die "SHA256SUMS.txt has no entry for ${name}. Refusing to install a download that cannot be verified."
	if command -v sha256sum >/dev/null 2>&1; then
		actual=$(sha256sum "$file" | cut -d' ' -f1)
	elif command -v shasum >/dev/null 2>&1; then
		actual=$(shasum -a 256 "$file" | cut -d' ' -f1)
	else
		die "Neither sha256sum nor shasum is available, so the download cannot be verified."
	fi
	expected=$(printf '%s' "$expected" | tr 'A-F' 'a-f')
	actual=$(printf '%s' "$actual" | tr 'A-F' 'a-f')
	[ "$expected" = "$actual" ] || die "Checksum mismatch for ${name}: expected ${expected}, got ${actual}. The download is damaged or has been tampered with; nothing was installed."
}

tmpdir=$(mktemp -d "${TMPDIR:-/tmp}/crtalo-install.XXXXXX") || die "Could not create a temporary folder."
mount_point=""
cleanup() {
	if [ -n "$mount_point" ] && [ -d "$mount_point" ]; then
		hdiutil detach "$mount_point" -quiet >/dev/null 2>&1 ||
			hdiutil detach "$mount_point" -force -quiet >/dev/null 2>&1 || true
	fi
	if [ -n "${tmpdir:-}" ] && [ -d "$tmpdir" ]; then
		rm -rf "$tmpdir"
	fi
}
trap cleanup 0
trap 'exit 1' 1 2 15

set --
if [ -n "$launcher" ]; then
	set -- --launcher "$launcher"
fi

if [ "$platform" = "linux" ]; then
	check_glibc
fi

printf 'Downloading Crtalo %s for %s/%s...\n' "$version" "$platform" "${arch:-unknown}"
curl -fsSL --proto '=https' --retry 3 -o "${tmpdir}/${asset}" "$asset_url" ||
	die "Could not download ${asset_url}"
curl -fsSL --proto '=https' --retry 3 -o "${tmpdir}/SHA256SUMS.txt" \
	"${DOWNLOAD_URL}/v${version}/SHA256SUMS.txt" ||
	die "Could not download SHA256SUMS.txt for v${version}."
verify_sha256 "${tmpdir}/${asset}" "$asset" "${tmpdir}/SHA256SUMS.txt"
printf 'Verified the SHA-256 checksum.\n'

case "$platform" in
linux)
	tar -xzf "${tmpdir}/${asset}" -C "$tmpdir" || die "Could not unpack ${asset}."
	extract_dir="${tmpdir}/crtalo-${version}-linux-x86_64"
	[ -x "${extract_dir}/crtalo" ] || die "The archive did not contain crtalo."
	printf 'Running the Crtalo installer...\n'
	(cd "$extract_dir" && exec ./crtalo install "$@" </dev/null)
	;;
macos)
	mkdir -p "${tmpdir}/mnt"
	hdiutil attach -nobrowse -quiet -mountpoint "${tmpdir}/mnt" "${tmpdir}/${asset}" >/dev/null ||
		die "Could not mount ${asset}. If macOS blocked it, open it in Finder once and run this again."
	mount_point="${tmpdir}/mnt"
	[ -d "${mount_point}/Crtalo.app" ] || die "The disk image did not contain Crtalo.app."
	cp -R "${mount_point}/Crtalo.app" "${tmpdir}/Crtalo.app" || die "Could not copy Crtalo.app out of the disk image."
	xattr -dr com.apple.quarantine "${tmpdir}/Crtalo.app" >/dev/null 2>&1 || true
	app_bin="${tmpdir}/Crtalo.app/Contents/MacOS/crtalo"
	chmod +x "$app_bin" 2>/dev/null || true
	[ -x "$app_bin" ] || die "Crtalo.app has no runnable crtalo binary."
	printf 'Running the Crtalo installer...\n'
	"$app_bin" install "$@" </dev/null
	;;
esac

printf '\nInstalled Crtalo %s.\n' "$version"
if [ -n "$destination" ]; then
	printf '  Launcher: %s\n' "$destination"
fi

if [ -n "$path_dir" ]; then
	case ":${PATH:-}:" in
	*":${path_dir}:"*) ;;
	*)
		# shellcheck disable=SC2016 # The backticks and $PATH are printed literally to paste.
		printf '\nTo run `crtalo` from a terminal, add %s to PATH, for example:\n' "$path_dir"
		# shellcheck disable=SC2016 # $PATH is printed literally to paste.
		printf '  export PATH="%s:$PATH"\n' "$path_dir"
		printf 'Then open a new terminal.\n'
		;;
	esac
fi

printf '\nNext steps:\n'
printf '  crtalo doctor\n'
printf '  crtalo service install --create-token    # then connect your agent: crtalo connect --agent <slug>\n'
printf '\nDocs: %s\n' "$DOCS_URL"
