#!/usr/bin/env python3
"""Offline validation of a downloaded Crtalo release asset set.

Checks, without any network access:

* SHA256SUMS.txt: every listed file is present, non-empty and hashes to
  the listed value; the directory holds no unlisted files.
* The expected asset set for the version (Linux tarball, both macOS DMGs,
  Windows portable zip and Setup exe, install.sh, install.ps1, skill.md)
  is complete when a version is known.
* Browser viewer: every archive carries the wasm viewer the service
  serves with no extra setup -- web/index.html plus a .wasm in the
  Linux tarball and the Windows zip, and Contents/Resources/web in the
  macOS app bundle. A release set without it fails here. (Older release
  archives have none; installers and the updater still accept those.)
* Linux tarball: crtalo and install.sh sit in the stage folder and carry
  executable bits; crtalo is an ELF64 x86_64 binary whose required glibc
  version (from its GNU verneed entries, with a string scan as a fallback)
  does not exceed the floor.
* Windows portable zip: crtalo.exe and crtalo.com, both PE32+ for
  machine AMD64, plus the viewer's web/ files and nothing else. The
  Setup exe only has to be a PE image: Inno Setup bootstraps are 32-bit
  even for a 64-bit install, and the check says which one it found.
* macOS DMGs: on any OS the koly trailer of the disk image is checked.
  On macOS the image is also verified and mounted read-only, and the app
  bundle is checked (Info.plist, executable bit, Mach-O architecture
  matching the file name, icon, codesign --verify). Off macOS that part
  is reported as SKIP, not silently passed.

Signing status is reported honestly and never upgraded to a pass:

* The portable EXEs and Setup carry no Authenticode certificate table, so
  they are unsigned (expect a SmartScreen prompt on Windows).
* Linux has no signature scheme here: integrity is the checksum file only.
  Release tags are SSH-signed; that is checked separately, for example
  with git verify-tag (see docs/releasing.md).
* The macOS app is ad-hoc signed at build time and not notarised. The
  validator reports the codesign verdict when it runs on a Mac and says
  so plainly elsewhere.

Exit code is 1 when any check failed. SKIP is not a failure unless
--require-platform-checks is given (use it on the platform whose
packaging you are proving).

Examples:

    python3 release/validate-assets.py --dir /path/to/assets --version 0.9.0
    python3 release/validate-assets.py --dir /path/to/assets
    python3 release/validate-assets.py --self-test
"""

from __future__ import annotations

import argparse
import hashlib
import io
import plistlib
import re
import struct
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from dataclasses import dataclass, field
from pathlib import Path

PASS = "PASS"
FAIL = "FAIL"
SKIP = "SKIP"


@dataclass
class Result:
    status: str
    name: str
    detail: str = ""


@dataclass
class Report:
    results: list = field(default_factory=list)
    notes: list = field(default_factory=list)

    def add(self, status: str, name: str, detail: str = "") -> None:
        self.results.append(Result(status, name, detail))

    def ok(self, name: str, detail: str = "") -> None:
        self.add(PASS, name, detail)

    def fail(self, name: str, detail: str = "") -> None:
        self.add(FAIL, name, detail)

    def skip(self, name: str, detail: str = "") -> None:
        self.add(SKIP, name, detail)

    def note(self, text: str) -> None:
        self.notes.append(text)

    @property
    def failed(self) -> bool:
        return any(r.status == FAIL for r in self.results)

    @property
    def skipped(self) -> bool:
        return any(r.status == SKIP for r in self.results)


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_pe(data: bytes) -> dict | None:
    """The parts of a PE header this validator needs, or None if not a PE."""
    if len(data) < 0x40 or data[:2] != b"MZ":
        return None
    (pe_offset,) = struct.unpack_from("<I", data, 0x3C)
    if pe_offset + 24 > len(data) or data[pe_offset : pe_offset + 4] != b"PE\0\0":
        return None
    machine, sections, _ts, _symtab, _nsyms, opt_size, _chars = struct.unpack_from(
        "<HHIIIHH", data, pe_offset + 4
    )
    if pe_offset + 26 > len(data):
        return None
    (magic,) = struct.unpack_from("<H", data, pe_offset + 24)
    cert_size = 0
    cert_table_rva = 0
    dd_base = pe_offset + 24 + (112 if magic == 0x20B else 96)
    if dd_base + 4 * 8 + 8 <= len(data):
        cert_table_rva, cert_size = struct.unpack_from("<II", data, dd_base + 4 * 8)
    return {
        "machine": machine,
        "sections": sections,
        "magic": magic,
        "cert_size": cert_size,
        "cert_table_rva": cert_table_rva,
        "opt_size": opt_size,
    }


def pe_arch_name(info: dict) -> str:
    machine = info["machine"]
    bits = "PE32+" if info["magic"] == 0x20B else "PE32" if info["magic"] == 0x10B else "?"
    arch = {0x8664: "x86_64 (AMD64)", 0x14C: "x86 (i386)", 0xAA64: "ARM64"}.get(
        machine, f"machine 0x{machine:04x}"
    )
    return f"{bits}, {arch}"


def elf_glibc_versions(data: bytes) -> tuple[list[tuple[int, int]], str]:
    """glibc versions this ELF needs, and how they were found.

    The proper source is the SHT_GNU_verneed (0x6ffffffe) section; the
    fallback scans the binary for GLIBC_x.y strings, which is a heuristic
    (it can also find strings that are not version requirements).
    """
    versions: list[tuple[int, int]] = []
    how = "string scan"
    try:
        if len(data) >= 64 and data[:4] == b"\x7fELF" and data[4] == 2 and data[5] == 1:
            shoff, = struct.unpack_from("<Q", data, 0x28)  # e_shoff follows e_phoff at 0x20
            shentsize, shnum, _shstrndx = struct.unpack_from("<HHH", data, 0x3A)
            sections = []
            for i in range(shnum):
                off = shoff + i * shentsize
                if off + 64 > len(data):
                    break
                _name, sh_type, _flags, _addr, sh_offset, sh_size, sh_link, _info = (
                    struct.unpack_from("<IIQQQQII", data, off)
                )
                sections.append((sh_type, sh_offset, sh_size, sh_link))
            for sh_type, sh_offset, sh_size, sh_link in sections:
                if sh_type != 0x6FFFFFFE or sh_link >= len(sections):
                    continue
                _t, str_offset, str_size, _l = sections[sh_link]
                strings = data[str_offset : str_offset + str_size]
                pos = sh_offset
                end = sh_offset + sh_size
                while pos + 16 <= end and pos + 16 <= len(data):
                    _vn_version, _vn_cnt, _vn_file, vn_aux, vn_next = struct.unpack_from(
                        "<HHIII", data, pos
                    )
                    aux = pos + vn_aux
                    while aux + 16 <= len(data):
                        _hash, _flags, _other, vna_name, vna_next = struct.unpack_from(
                            "<IHHII", data, aux
                        )
                        if vna_name < len(strings):
                            stop = strings.find(b"\0", vna_name)
                            raw = strings[vna_name:] if stop < 0 else strings[vna_name:stop]
                            text = raw.decode("ascii", "replace")
                            match = re.fullmatch(r"GLIBC_(\d+)\.(\d+)", text)
                            if match:
                                versions.append((int(match[1]), int(match[2])))
                        if vna_next == 0:
                            break
                        aux += vna_next
                    if vn_next == 0:
                        break
                    pos += vn_next
                if versions:
                    how = ".gnu.version_r"
                    break
    except struct.error:
        versions = []
    if not versions:
        found = {
            (int(a), int(b))
            for a, b in re.findall(rb"GLIBC_(\d+)\.(\d+)", data)
        }
        versions = sorted(found)
    return sorted(set(versions)), how


def macho_arch(data: bytes) -> str | None:
    """CPU architecture name of a Mach-O (thin or fat) binary, or None."""
    if len(data) < 8:
        return None
    cpu_names = {0x01000007: "x86_64", 0x0100000C: "arm64", 7: "x86", 12: "arm"}
    (magic_be,) = struct.unpack_from(">I", data, 0)
    if magic_be in (0xCAFEBABE, 0xCAFEBABF):
        nfat, = struct.unpack_from(">I", data, 4)
        entry = 20 if magic_be == 0xCAFEBABE else 32
        arches = []
        for i in range(min(nfat, 8)):
            off = 8 + i * entry
            if off + 8 > len(data):
                break
            (cputype,) = struct.unpack_from(">I", data, off)
            arches.append(cpu_names.get(cputype, "?"))
        return "+".join(sorted(set(arches))) if arches else None
    (magic_le,) = struct.unpack_from("<I", data, 0)
    if magic_le in (0xFEEDFACF, 0xFEEDFACE):
        (cputype,) = struct.unpack_from("<I", data, 4)
        return cpu_names.get(cputype, "?")
    return None


def check_elf(name: str, data: bytes, floor: tuple[int, int], report: Report) -> None:
    if len(data) < 20 or data[:4] != b"\x7fELF":
        report.fail(name, "not an ELF file")
        return
    ei_class, ei_data = data[4], data[5]
    if ei_class != 2 or ei_data != 1:
        report.fail(name, f"expected ELF64 little-endian, got class {ei_class} data {ei_data}")
        return
    _etype, machine = struct.unpack_from("<HH", data, 16)
    if machine != 62:
        report.fail(name, f"expected x86_64 (e_machine 62), got {machine}")
        return
    versions, how = elf_glibc_versions(data)
    if not versions:
        report.fail(name, "no GLIBC version requirements found (cannot prove the floor)")
        return
    top = versions[-1]
    if top > floor:
        report.fail(
            name,
            f"needs glibc {top[0]}.{top[1]} ({how}), above the {floor[0]}.{floor[1]} floor",
        )
    else:
        report.ok(
            name,
            f"ELF64 x86_64; glibc versions up to {top[0]}.{top[1]} ({how}) "
            f"within the {floor[0]}.{floor[1]} floor",
        )


def check_viewer(label: str, names, report: Report) -> None:
    """The browser viewer shipped with the program: web/index.html, .crtalo-viewer, and a top-level .wasm in web/."""
    norm = ["/" + name.replace("\\", "/").lstrip("./") for name in names]
    has_index = any(name.endswith("/web/index.html") for name in norm)
    has_marker = any(name.endswith("/web/.crtalo-viewer") for name in norm)
    has_wasm = any(
        "/web/" in name
        and name.lower().endswith(".wasm")
        and "/" not in name.rsplit("/web/", 1)[1]
        for name in norm
    )
    if has_index and has_marker and has_wasm:
        report.ok(
            f"{label}: browser viewer",
            "web/index.html, web/.crtalo-viewer, and a top-level .wasm in web/",
        )
    else:
        missing = []
        if not has_index:
            missing.append("web/index.html")
        if not has_marker:
            missing.append("web/.crtalo-viewer")
        if not has_wasm:
            missing.append("a top-level .wasm in web/")
        report.fail(f"{label}: browser viewer", f"missing {', '.join(missing)}")


def check_linux_tarball(path: Path, version: str | None, floor, report: Report) -> None:
    label = path.name
    try:
        archive = tarfile.open(path, "r:gz")
    except (tarfile.TarError, OSError) as error:
        report.fail(label, f"unreadable tarball: {error}")
        return
    with archive:
        members = [m for m in archive.getmembers() if m.isfile()]
        by_name = {}
        for member in members:
            parts = Path(member.name).parts
            by_name[parts[-1] if parts else member.name] = member
        for needed in ("crtalo", "install.sh"):
            member = by_name.get(needed)
            if member is None:
                report.fail(label, f"missing {needed} in the tarball")
                continue
            if member.mode & 0o100:
                report.ok(label, f"{needed} is executable (mode {member.mode:04o})")
            else:
                report.fail(label, f"{needed} lacks the owner executable bit (mode {member.mode:04o})")
        check_viewer(label, [member.name for member in members], report)
        binary = by_name.get("crtalo")
        if binary is not None:
            extracted = archive.extractfile(binary)
            data = extracted.read() if extracted is not None else b""
            if data:
                check_elf(label + ":crtalo", data, floor, report)
            else:
                report.fail(label, "crtalo member is empty")


def check_pe(name: str, data: bytes, want_machine: int | None, report: Report) -> None:
    if len(data) < 64:
        report.fail(name, "too small to be a PE image")
        return
    info = parse_pe(data)
    if info is None:
        report.fail(name, "not a PE image (no MZ/PE signature)")
        return
    arch = pe_arch_name(info)
    if want_machine is not None and info["machine"] != want_machine:
        report.fail(name, f"expected machine 0x{want_machine:04x}, got {arch}")
    elif want_machine is None and info["machine"] not in (0x8664, 0x14C, 0xAA64):
        report.fail(name, f"unexpected PE machine: {arch}")
    else:
        report.ok(name, arch)
    if info["cert_size"] == 0:
        report.note(f"{name}: unsigned (no Authenticode certificate table); "
                    "Windows SmartScreen may warn.")
    else:
        report.note(f"{name}: carries an Authenticode certificate table of "
                    f"{info['cert_size']} bytes (presence only; not verified here).")


def check_windows_zip(path: Path, report: Report) -> None:
    label = path.name
    try:
        archive = zipfile.ZipFile(path)
    except (zipfile.BadZipFile, OSError) as error:
        report.fail(label, f"unreadable zip: {error}")
        return
    with archive:
        names = [i.filename for i in archive.infolist() if not i.is_dir()]
        expected = {"crtalo.exe", "crtalo.com"}
        unexpected = sorted(
            name for name in names
            if name not in expected and not name.replace("\\", "/").startswith("web/")
        )
        if unexpected:
            report.fail(label, f"unexpected entries {unexpected}; found {sorted(names)}")
        missing = sorted(expected - set(names))
        if missing:
            report.fail(label, f"missing {missing}; found {sorted(names)}")
        check_viewer(label, names, report)
        for filename in sorted(expected & set(names)):
            size = archive.getinfo(filename).file_size
            if size == 0:
                report.fail(f"{label}:{filename}", "empty entry")
                continue
            with archive.open(filename) as handle:
                head = handle.read(64 * 1024)
            check_pe(f"{label}:{filename}", head, 0x8664, report)


def check_setup_exe(path: Path, report: Report) -> None:
    label = path.name
    with path.open("rb") as handle:
        head = handle.read(64 * 1024)
    info = parse_pe(head)
    if info is None:
        report.fail(label, "Setup file is not a PE image")
        return
    if info["machine"] == 0x14C and info["magic"] == 0x10B:
        report.ok(label, "PE32 x86 Inno Setup bootstrap (expected: the 64-bit "
                         "payload installs from a 32-bit stub)")
    else:
        report.ok(label, f"PE image: {pe_arch_name(info)}")
    if info["cert_size"] == 0:
        report.note(f"{label}: unsigned (no Authenticode certificate table).")
    else:
        report.note(f"{label}: Authenticode certificate table present "
                    f"({info['cert_size']} bytes; not verified here).")


def check_dmg_trailer(path: Path, report: Report) -> None:
    label = path.name
    size = path.stat().st_size
    if size < 512:
        report.fail(label, "smaller than one DMG trailer block")
        return
    with path.open("rb") as handle:
        handle.seek(size - 512)
        trailer = handle.read(512)
    if trailer[:4] != b"koly":
        report.fail(label, "no 'koly' DMG trailer in the last 512 bytes")
        return
    version, = struct.unpack_from(">I", trailer, 4)
    report.ok(label, f"'koly' DMG trailer present (trailer format version {version})")


def check_dmg_on_macos(path: Path, version: str | None, want_arch: str, report: Report) -> None:
    label = path.name
    if sys.platform != "darwin":
        report.skip(
            f"{label}: mount and app-bundle check",
            "needs macOS (hdiutil); run this validator on a Mac to prove it",
        )
        return
    verify = subprocess.run(
        ["hdiutil", "verify", str(path)], capture_output=True, text=True, timeout=300
    )
    if verify.returncode == 0:
        report.ok(f"{label}: hdiutil verify", "checksum verified by hdiutil")
    else:
        tail = (verify.stdout + verify.stderr).strip().splitlines()
        report.fail(f"{label}: hdiutil verify", tail[-1] if tail else "hdiutil verify failed")

    with tempfile.TemporaryDirectory(prefix="crtalo-dmg-") as tmp:
        mount = Path(tmp) / "mnt"
        mount.mkdir()
        attach = subprocess.run(
            ["hdiutil", "attach", "-nobrowse", "-readonly", "-mountpoint", str(mount), str(path)],
            capture_output=True, text=True, timeout=300,
        )
        if attach.returncode != 0:
            report.fail(f"{label}: mount", (attach.stderr or "hdiutil attach failed").strip())
            return
        try:
            app = mount / "Crtalo.app"
            binary = app / "Contents" / "MacOS" / "crtalo"
            plist_path = app / "Contents" / "Info.plist"
            if not binary.is_file():
                report.fail(f"{label}: bundle", "Crtalo.app/Contents/MacOS/crtalo is missing")
                return
            if not (binary.stat().st_mode & 0o100):
                report.fail(f"{label}: bundle", "the bundled crtalo is not executable")
            else:
                report.ok(f"{label}: bundle", "Crtalo.app/Contents/MacOS/crtalo is executable")
            try:
                with plist_path.open("rb") as handle:
                    plist = plistlib.load(handle)
            except Exception as error:
                report.fail(f"{label}: Info.plist", f"unreadable: {error}")
                return
            problems = []
            if plist.get("CFBundleExecutable") != "crtalo":
                problems.append(f"CFBundleExecutable is {plist.get('CFBundleExecutable')!r}")
            if version and str(plist.get("CFBundleShortVersionString")) != version:
                problems.append(
                    f"CFBundleShortVersionString is {plist.get('CFBundleShortVersionString')!r}, expected {version}"
                )
            if plist.get("CFBundlePackageType") != "APPL":
                problems.append(f"CFBundlePackageType is {plist.get('CFBundlePackageType')!r}")
            icon = plist.get("CFBundleIconFile", "")
            icon_path = app / "Contents" / "Resources" / str(icon)
            icon_icns = app / "Contents" / "Resources" / f"{icon}.icns"
            if icon and not icon_path.is_file() and not icon_icns.is_file():
                problems.append(f"icon {icon!r} is not in Contents/Resources")
            if problems:
                report.fail(f"{label}: Info.plist", "; ".join(problems))
            else:
                report.ok(f"{label}: Info.plist", "executable, version and icon agree")

            viewer = app / "Contents" / "Resources" / "web"
            marker = viewer / ".crtalo-viewer"
            has_marker = marker.is_file() and not marker.is_symlink()
            has_wasm = viewer.is_dir() and any(
                entry.is_file() and entry.suffix.lower() == ".wasm"
                for entry in viewer.iterdir()
            )
            if (viewer / "index.html").is_file() and has_marker and has_wasm:
                report.ok(f"{label}: bundle browser viewer",
                          "Contents/Resources/web holds index.html, .crtalo-viewer and a top-level .wasm")
            else:
                missing = []
                if not (viewer / "index.html").is_file():
                    missing.append("index.html")
                if not has_marker:
                    missing.append(".crtalo-viewer")
                if not has_wasm:
                    missing.append("a top-level .wasm")
                report.fail(f"{label}: bundle browser viewer",
                            f"Contents/Resources/web missing {', '.join(missing)}")

            arch = macho_arch(binary.read_bytes()[:64 * 1024])
            if arch == want_arch:
                report.ok(f"{label}: Mach-O architecture", arch)
            else:
                report.fail(f"{label}: Mach-O architecture",
                            f"expected {want_arch}, found {arch!r}")

            sign = subprocess.run(
                ["codesign", "--verify", "--deep", str(app)],
                capture_output=True, text=True, timeout=300,
            )
            if sign.returncode == 0:
                report.ok(f"{label}: codesign --verify", "signature verifies")
            else:
                report.fail(f"{label}: codesign --verify",
                            (sign.stderr or sign.stdout).strip() or "codesign --verify failed")
            describe = subprocess.run(
                ["codesign", "-dv", str(app)], capture_output=True, text=True, timeout=120
            )
            text = (describe.stderr + describe.stdout).lower().replace("-", "").replace("_", "")
            if "adhoc" in text:
                report.note(f"{label}: ad-hoc signed only, not notarised; "
                            "Gatekeeper will ask once.")
        finally:
            subprocess.run(["hdiutil", "detach", str(mount), "-quiet"],
                           capture_output=True, timeout=120)


def check_install_sh(path: Path, report: Report) -> None:
    label = path.name
    text = path.read_text(errors="replace")
    problems = []
    if not text.startswith("#!/bin/sh"):
        problems.append("no #!/bin/sh shebang")
    for needed in ("SHA256SUMS.txt", "macos-arm64", "macos-x86_64", "linux-x86_64"):
        if needed not in text:
            problems.append(f"does not mention {needed}")
    if "install.ps1" not in text:
        problems.append("does not point Windows users at install.ps1")
    if problems:
        report.fail(label, "; ".join(problems))
    else:
        report.ok(label, "shell installer: checksum verification and all asset names present")


def check_install_ps1(path: Path, report: Report) -> None:
    label = path.name
    text = path.read_text(errors="replace")
    problems = []
    for needed in ("SHA256SUMS.txt", "Get-FileHash", "Crtalo-Setup-", "X64"):
        if needed not in text:
            problems.append(f"does not mention {needed}")
    if problems:
        report.fail(label, "; ".join(problems))
    else:
        report.ok(label, "PowerShell installer: checksum verification and x64 gate present")


def expected_assets(version: str) -> list[str]:
    return [
        f"crtalo-{version}-linux-x86_64.tar.gz",
        f"Crtalo-{version}-macos-arm64.dmg",
        f"Crtalo-{version}-macos-x86_64.dmg",
        f"crtalo-{version}-windows-x86_64.zip",
        f"Crtalo-Setup-{version}-x86_64.exe",
        "install.sh",
        "install.ps1",
        "skill.md",
    ]


def infer_version(directory: Path, listed: dict[str, str]) -> str | None:
    patterns = [
        r"crtalo-(\d+\.\d+\.\d+)-linux-x86_64\.tar\.gz$",
        r"Crtalo-(\d+\.\d+\.\d+)-macos-(?:arm64|x86_64)\.dmg$",
        r"Crtalo-Setup-(\d+\.\d+\.\d+)-x86_64\.exe$",
        r"crtalo-(\d+\.\d+\.\d+)-windows-x86_64\.zip$",
    ]
    for name in listed:
        for pattern in patterns:
            match = re.search(pattern, name)
            if match:
                return match.group(1)
    return None


def validate(directory: Path, version: str | None, glibc_floor: tuple[int, int],
             require_platform: bool) -> Report:
    report = Report()
    directory = Path(directory)
    if not directory.is_dir():
        report.fail("asset directory", f"{directory} is not a directory")
        return report

    sums_path = directory / "SHA256SUMS.txt"
    if not sums_path.is_file():
        report.fail("SHA256SUMS.txt", "missing from the asset directory")
        return report
    listed: dict[str, str] = {}
    for line in sums_path.read_text(errors="replace").splitlines():
        line = line.strip()
        if not line:
            continue
        match = re.match(r"^([0-9a-fA-F]{64})\s+\*?(.+)$", line)
        if not match:
            report.fail("SHA256SUMS.txt", f"unparseable line: {line[:60]!r}")
            continue
        digest, name = match.group(1).lower(), match.group(2).strip()
        if name in listed:
            report.fail("SHA256SUMS.txt", f"duplicate entry for {name}")
        listed[name] = digest
    if not listed:
        report.fail("SHA256SUMS.txt", "no entries")
        return report

    for name, digest in sorted(listed.items()):
        path = directory / name
        if not path.is_file():
            report.fail(f"checksum: {name}", "listed in SHA256SUMS.txt but missing")
            continue
        if path.stat().st_size == 0:
            report.fail(f"checksum: {name}", "file is empty")
            continue
        actual = sha256_of(path)
        if actual == digest:
            report.ok(f"checksum: {name}", f"sha256 {actual[:12]}... matches")
        else:
            report.fail(f"checksum: {name}", f"expected {digest}, got {actual}")

    present = {
        entry.name
        for entry in directory.iterdir()
        if entry.is_file() and entry.name != "SHA256SUMS.txt"
    }
    unlisted = sorted(present - set(listed))
    if unlisted:
        report.fail("asset directory", f"unlisted files present: {', '.join(unlisted)}")

    resolved = version or infer_version(directory, listed)
    if resolved:
        for name in expected_assets(resolved):
            if name not in listed:
                report.fail(f"expected asset: {name}", f"not in SHA256SUMS.txt for version {resolved}")
    else:
        report.skip("expected asset set", "no version given and none could be inferred from the file names")

    for name in sorted(listed):
        path = directory / name
        if not path.is_file():
            continue
        if re.search(r"-linux-x86_64\.tar\.gz$", name):
            check_linux_tarball(path, resolved, glibc_floor, report)
        elif re.search(r"-windows-x86_64\.zip$", name):
            check_windows_zip(path, report)
        elif re.search(r"Crtalo-Setup-.*-x86_64\.exe$", name):
            check_setup_exe(path, report)
        elif re.search(r"-macos-(arm64|x86_64)\.dmg$", name):
            check_dmg_trailer(path, report)
            want_arch = "arm64" if name.endswith("-macos-arm64.dmg") else "x86_64"
            check_dmg_on_macos(path, resolved, want_arch, report)
            if sys.platform != "darwin" and require_platform:
                report.fail(f"{name}: mount and app-bundle check",
                            "required but this is not macOS; run on a Mac")
        elif name == "install.sh":
            check_install_sh(path, report)
        elif name == "install.ps1":
            check_install_ps1(path, report)
        elif name == "skill.md":
            text = path.read_text(errors="replace")
            if "{{VERSION}}" in text:
                report.fail(name, "still contains a {{VERSION}} placeholder")
            else:
                report.ok(name, "no unresolved {{VERSION}} placeholder")

    report.note("Signing, honestly: checksums here prove integrity of the download, "
                "not publisher identity. Release tags are SSH-signed (release/allowed_signers).")
    return report


def make_pe(machine: int, magic: int, cert_size: int = 0) -> bytes:
    data = bytearray(8192)
    data[:2] = b"MZ"
    pe = 0x80
    struct.pack_into("<I", data, 0x3C, pe)
    data[pe : pe + 4] = b"PE\0\0"
    opt_size = 240 if magic == 0x20B else 224
    struct.pack_into("<HHIIIHH", data, pe + 4, machine, 6, 0, 0, 0, opt_size, 0)
    struct.pack_into("<H", data, pe + 24, magic)
    dd = pe + 24 + (112 if magic == 0x20B else 96)
    struct.pack_into("<II", data, dd + 4 * 8, 0 if cert_size == 0 else 8192, cert_size)
    return bytes(data)


def make_elf(glibc: str | None) -> bytes:
    """A minimal ELF64 with a sectioned .gnu.version_r, or, when glibc is
    None, a header whose only version evidence is a GLIBC_2.41 string."""
    if glibc is None:
        data = bytearray(256)
        data[:4] = b"\x7fELF"
        data[4], data[5] = 2, 1
        struct.pack_into("<HH", data, 16, 3, 62)
        return bytes(data) + b"GLIBC_2.41\0" + bytes(128)
    dynstr = b"\0libc.so.6\0" + glibc.encode() + b"\0"
    name_off = dynstr.index(glibc.encode())
    verneed = struct.pack("<HHIII", 1, 1, 1, 16, 0) + struct.pack(
        "<IHHII", 0x1234, 0, 2, name_off, 0
    )
    shstr = b"\0.dynstr\0.gnu.version_r\0.shstrtab\0"
    base = 512
    dynstr_off = base
    verneed_off = dynstr_off + len(dynstr)
    shstr_off = verneed_off + len(verneed)
    shoff = (shstr_off + len(shstr) + 7) & ~7
    headers = bytearray()
    headers += bytes(64)
    for sh_type, offset, size, link in (
        (3, dynstr_off, len(dynstr), 0),
        (0x6FFFFFFE, verneed_off, len(verneed), 1),
        (3, shstr_off, len(shstr), 0),
    ):
        headers += struct.pack("<IIQQQQIIQQ", 0, sh_type, 0, 0, offset, size, link, 0, 0, 0)
    data = bytearray(shoff + len(headers))
    data[:4] = b"\x7fELF"
    data[4], data[5] = 2, 1
    struct.pack_into("<HH", data, 16, 3, 62)
    struct.pack_into("<Q", data, 0x28, shoff)
    struct.pack_into("<HHH", data, 0x3A, 64, 4, 3)
    data[dynstr_off : dynstr_off + len(dynstr)] = dynstr
    data[verneed_off : verneed_off + len(verneed)] = verneed
    data[shstr_off : shstr_off + len(shstr)] = shstr
    data[shoff : shoff + len(headers)] = headers
    return bytes(data)


def write_sums(directory: Path) -> None:
    names = sorted(p.name for p in directory.iterdir() if p.is_file() and p.name != "SHA256SUMS.txt")
    lines = [f"{sha256_of(directory / name)}  {name}" for name in names]
    (directory / "SHA256SUMS.txt").write_text("\n".join(lines) + "\n")


def build_synthetic(directory: Path, version: str = "9.9.9") -> None:
    directory.mkdir(parents=True, exist_ok=True)
    stage = f"crtalo-{version}-linux-x86_64"
    tar_path = directory / f"{stage}.tar.gz"
    with tarfile.open(tar_path, "w:gz") as archive:
        for name, payload in (
            ("crtalo", make_elf("GLIBC_2.35")),
            ("install.sh", b"#!/bin/sh\necho hi\n"),
            ("web/index.html", b"<title>Crtalo</title>\n"),
            ("web/app_bg.wasm", b"\0asm synthetic"),
        ):
            info = tarfile.TarInfo(f"{stage}/{name}")
            info.size = len(payload)
            info.mode = 0o755
            archive.addfile(info, io.BytesIO(payload))
    zip_path = directory / f"crtalo-{version}-windows-x86_64.zip"
    with zipfile.ZipFile(zip_path, "w") as archive:
        archive.writestr("crtalo.exe", make_pe(0x8664, 0x20B))
        archive.writestr("crtalo.com", make_pe(0x8664, 0x20B))
        archive.writestr("web/index.html", "<title>Crtalo</title>\n")
        archive.writestr("web/app_bg.wasm", b"\0asm synthetic")
    (directory / f"Crtalo-Setup-{version}-x86_64.exe").write_bytes(make_pe(0x14C, 0x10B))
    for arch_name in ("arm64", "x86_64"):
        dmg = directory / f"Crtalo-{version}-macos-{arch_name}.dmg"
        trailer = bytearray(512)
        trailer[:4] = b"koly"
        struct.pack_into(">I", trailer, 4, 4)
        dmg.write_bytes(b"\0" * 8192 + bytes(trailer))
    (directory / "install.sh").write_text(
        "#!/bin/sh\n# SHA256SUMS.txt macos-arm64 macos-x86_64 linux-x86_64 install.ps1\n"
    )
    (directory / "install.ps1").write_text(
        "# SHA256SUMS.txt Get-FileHash Crtalo-Setup- X64\n"
    )
    (directory / "skill.md").write_text(f"# Crtalo {version}\n")
    write_sums(directory)


def self_test() -> int:
    failures = 0

    def expect(condition: bool, label: str) -> None:
        nonlocal failures
        print(f"{'ok' if condition else 'FAIL'}  self-test: {label}")
        if not condition:
            failures += 1

    with tempfile.TemporaryDirectory(prefix="crtalo-validate-selftest-") as tmp:
        good = Path(tmp) / "good"
        build_synthetic(good)
        report = validate(good, "9.9.9", (2, 35), require_platform=False)
        expect(not report.failed, "synthetic complete set passes")
        expect(any("glibc" in r.detail.lower() and ".gnu.version_r" in r.detail
                   for r in report.results),
               "ELF/glibc check ran via .gnu.version_r")
        expect(any(r.name == "crtalo-9.9.9-windows-x86_64.zip:crtalo.exe" for r in report.results),
               "portable PE32+ check ran")
        expect(any("browser viewer" in r.name and r.status == PASS for r in report.results),
               "browser viewer checks ran and passed")

        noviewer = Path(tmp) / "noviewer"
        build_synthetic(noviewer)
        with zipfile.ZipFile(noviewer / "crtalo-9.9.9-windows-x86_64.zip", "w") as archive:
            archive.writestr("crtalo.exe", make_pe(0x8664, 0x20B))
            archive.writestr("crtalo.com", make_pe(0x8664, 0x20B))
        write_sums(noviewer)
        report = validate(noviewer, "9.9.9", (2, 35), require_platform=False)
        expect(report.failed, "portable zip without the browser viewer fails")
        expect(any("browser viewer" in r.name and r.status == FAIL for r in report.results),
               "the failure names the missing browser viewer")

        noviewertar = Path(tmp) / "noviewertar"
        build_synthetic(noviewertar)
        stage = "crtalo-9.9.9-linux-x86_64"
        with tarfile.open(noviewertar / f"{stage}.tar.gz", "w:gz") as archive:
            for name, payload in (("crtalo", make_elf("GLIBC_2.35")), ("install.sh", b"#!/bin/sh\n")):
                info = tarfile.TarInfo(f"{stage}/{name}")
                info.size = len(payload)
                info.mode = 0o755
                archive.addfile(info, io.BytesIO(payload))
        write_sums(noviewertar)
        report = validate(noviewertar, "9.9.9", (2, 35), require_platform=False)
        expect(report.failed, "Linux tarball without the browser viewer fails")

        tampered = Path(tmp) / "tampered"
        build_synthetic(tampered)
        target = tampered / "skill.md"
        target.write_bytes(target.read_bytes() + b"x")
        report = validate(tampered, "9.9.9", (2, 35), require_platform=False)
        expect(report.failed, "tampered skill.md fails its checksum")

        high = Path(tmp) / "highglibc"
        build_synthetic(high)
        stage = "crtalo-9.9.9-linux-x86_64"
        with tarfile.open(high / f"{stage}.tar.gz", "w:gz") as archive:
            payload = make_elf("GLIBC_2.41")
            info = tarfile.TarInfo(f"{stage}/crtalo")
            info.size = len(payload)
            info.mode = 0o755
            archive.addfile(info, io.BytesIO(payload))
            info2 = tarfile.TarInfo(f"{stage}/install.sh")
            info2.size = 10
            info2.mode = 0o755
            archive.addfile(info2, io.BytesIO(b"#!/bin/sh\n"))
        write_sums(high)
        report = validate(high, "9.9.9", (2, 35), require_platform=False)
        expect(report.failed, "glibc 2.41 requirement fails the 2.35 floor")

        info = parse_pe(make_pe(0x8664, 0x20B))
        expect(info is not None and info["machine"] == 0x8664 and info["magic"] == 0x20B,
               "PE parser reads AMD64/PE32+")
        info32 = parse_pe(make_pe(0x14C, 0x10B))
        expect(info32 is not None and info32["machine"] == 0x14C,
               "PE parser reads the 32-bit Setup stub")
        expect(macho_arch(struct.pack("<II", 0xFEEDFACF, 0x0100000C) + bytes(64)) == "arm64",
               "Mach-O parser reads arm64")
    print(f"self-test: {'FAILED' if failures else 'all passed'}")
    return 1 if failures else 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Offline validation of a Crtalo release asset set.")
    parser.add_argument("--dir", default=".", help="directory holding the release assets (default: .)")
    parser.add_argument("--version", default=None,
                        help="expected version, e.g. 0.9.0 (inferred from file names when omitted)")
    parser.add_argument("--glibc-floor", default="2.35",
                        help="highest glibc the Linux binary may require (default: 2.35)")
    parser.add_argument("--require-platform-checks", action="store_true",
                        help="fail when a check needs another OS (e.g. DMG mounting off macOS)")
    parser.add_argument("--self-test", action="store_true",
                        help="run the synthetic-asset self-test instead of validating a directory")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    match = re.fullmatch(r"(\d+)\.(\d+)", args.glibc_floor)
    if not match:
        parser.error("--glibc-floor looks like '2.35'")
    floor = (int(match.group(1)), int(match.group(2)))
    version = args.version[1:] if args.version and args.version.startswith("v") else args.version

    report = validate(Path(args.dir), version, floor, args.require_platform_checks)
    for result in report.results:
        suffix = f" -- {result.detail}" if result.detail else ""
        print(f"{result.status:<4} {result.name}{suffix}")
    for note in report.notes:
        print(f"NOTE {note}")
    counts = {s: sum(1 for r in report.results if r.status == s) for s in (PASS, FAIL, SKIP)}
    print(f"--- {counts[PASS]} passed, {counts[FAIL]} failed, {counts[SKIP]} skipped")
    if report.failed or (args.require_platform_checks and report.skipped):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
