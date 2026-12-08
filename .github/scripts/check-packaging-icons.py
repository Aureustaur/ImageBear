#!/usr/bin/env python3
"""Check that packaged applications can resolve the ImageBear desktop icon.

The source artwork, the desktop entry, and every inspectable release artifact are
checked. Archives are extracted into a temporary directory. The script uses only
the Python standard library so it runs beside the existing shell branding gate.
"""

from __future__ import annotations

import argparse
import configparser
import os
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path
from xml.etree import ElementTree

ROOT = Path(__file__).resolve().parents[2]
APP = "imagebear"
DESKTOP = "imagebear.desktop"
ICON = "imagebear"
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
EXPECTED_ICO_SIZES = {16, 32, 48, 64, 128, 256}
errors: list[str] = []


def fail(message: str) -> None:
    errors.append(message)
    print(f"Packaging icon check: {message}", file=sys.stderr)


def read_png(path: Path, expected: int | None = None) -> tuple[int, int]:
    data = path.read_bytes()
    if not data.startswith(PNG_SIGNATURE):
        fail(f"not a PNG: {path}")
        return (0, 0)
    if len(data) < 33:
        fail(f"truncated PNG: {path}")
        return (0, 0)
    width, height = struct.unpack(">II", data[16:24])
    bit_depth, color_type = data[24], data[25]
    if color_type != 6:
        fail(f"PNG lacks an alpha channel: {path}")
    if bit_depth != 8:
        fail(f"PNG is not 8-bit: {path}")
    if expected is not None and (width != expected or height != expected):
        fail(f"PNG is {width}x{height}, expected {expected}x{expected}: {path}")
    return (width, height)


def read_ico(path: Path) -> set[int]:
    data = path.read_bytes()
    if len(data) < 6:
        fail(f"truncated ICO: {path}")
        return set()
    reserved, kind, count = struct.unpack("<HHH", data[:6])
    if reserved != 0 or kind != 1:
        fail(f"not an ICO: {path}")
        return set()
    if len(data) < 6 + count * 16:
        fail(f"truncated ICO directory: {path}")
        return set()
    sizes = set()
    for index in range(count):
        offset = 6 + index * 16
        width, height = data[offset], data[offset + 1]
        sizes.add(256 if width == 0 else width)
        if width != height:
            fail(f"ICO frame is not square: {path}")
    return sizes


def read_svg(path: Path, viewbox: str) -> None:
    try:
        root = ElementTree.fromstring(path.read_text(encoding="utf-8"))
    except (ElementTree.ParseError, UnicodeDecodeError) as error:
        fail(f"invalid SVG {path}: {error}")
        return
    tag = root.tag.rsplit("}", 1)[-1]
    if tag != "svg":
        fail(f"not an SVG root: {path}")
    if root.get("viewBox") != viewbox:
        fail(f"SVG viewBox is {root.get('viewBox')!r}, expected {viewbox!r}: {path}")
    if any(element.tag.rsplit("}", 1)[-1] == "image" for element in root.iter()):
        fail(f"SVG embeds a raster image: {path}")


def read_desktop(path: Path) -> str | None:
    parser = configparser.ConfigParser(interpolation=None, strict=False)
    parser.optionxform = str
    try:
        parser.read(path, encoding="utf-8")
    except (configparser.Error, UnicodeDecodeError) as error:
        fail(f"invalid desktop entry {path}: {error}")
        return None
    if not parser.has_section("Desktop Entry"):
        fail(f"desktop entry has no [Desktop Entry] section: {path}")
        return None
    entry = parser["Desktop Entry"]
    icon = entry.get("Icon", "")
    if icon != ICON:
        fail(f"desktop entry Icon={icon!r}, expected {ICON!r}: {path}")
    for key in ("Exec", "TryExec"):
        value = entry.get(key, "")
        if not value.split()[0].endswith(APP):
            fail(f"desktop entry {key}={value!r} does not run {APP}: {path}")
    return icon


def check_icon_tree(root: Path, label: str) -> None:
    desktops = sorted(root.rglob(DESKTOP))
    if not desktops:
        fail(f"{label}: missing {DESKTOP}")
        return
    icon = read_desktop(desktops[0])
    if icon is None:
        return

    hicolor = root / "usr/share/icons/hicolor"
    png = hicolor / "256x256/apps" / f"{icon}.png"
    scalable = hicolor / "scalable/apps" / f"{icon}.svg"
    # Portable archives keep the icon beside the executable inside their own
    # directory instead of under usr/share. Accept either placement.
    root_pngs = [root / f"{icon}.png", *sorted(root.rglob(f"{icon}.png"))]
    root_svgs = [root / f"{icon}.svg", *sorted(root.rglob(f"{icon}.svg"))]
    root_png = next((path for path in root_pngs if path.is_file()), None)
    root_svg = next((path for path in root_svgs if path.is_file()), None)
    if png.is_file():
        read_png(png, 256)
    elif scalable.is_file():
        read_svg(scalable, "0 0 2048 2048")
    elif root_png is not None:
        read_png(root_png, 256)
    elif root_svg is not None:
        read_svg(root_svg, "0 0 2048 2048")
    else:
        fail(f"{label}: desktop icon {icon!r} has no installed PNG or SVG")

    dir_icon = root / ".DirIcon"
    if dir_icon.exists() and dir_icon.is_symlink():
        read_png(dir_icon.resolve(), 256)


def check_macos(root: Path, label: str) -> None:
    plists = sorted(root.rglob("ImageBear.app/Contents/Info.plist"))
    if not plists:
        fail(f"{label}: missing ImageBear.app/Contents/Info.plist")
        return
    contents = plists[0].parent
    app = contents.parent
    try:
        info = plistlib.loads(plists[0].read_bytes())
    except (plistlib.InvalidFileException, ValueError) as error:
        fail(f"{label}: invalid Info.plist: {error}")
        return
    if info.get("CFBundleIconFile") not in ("AppIcon", "AppIcon.icns", None):
        fail(f"{label}: CFBundleIconFile is {info.get('CFBundleIconFile')!r}")
    icns = contents / "Resources" / "AppIcon.icns"
    if not icns.is_file() or icns.stat().st_size < 1000:
        fail(f"{label}: missing or tiny {icns}")


def check_windows(root: Path, label: str) -> None:
    if not any(path.name == "imagebear.exe" for path in root.rglob("imagebear.exe")):
        fail(f"{label}: missing imagebear.exe")
    # The executable's embedded icon is checked by the Windows build; the
    # installer icon is the packaged ICO source checked below.


def check_tree(root: Path, label: str) -> None:
    if (root / "usr/share/applications" / DESKTOP).is_file() or any(
        path.name == DESKTOP for path in root.rglob(DESKTOP)
    ):
        check_icon_tree(root, label)
    if list(root.rglob("ImageBear.app/Contents/Info.plist")):
        check_macos(root, label)
    if any(path.name == "imagebear.exe" for path in root.rglob("imagebear.exe")):
        check_windows(root, label)


def extract_deb(path: Path, destination: Path) -> None:
    subprocess.run(
        ["dpkg-deb", "-x", str(path), str(destination)],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
    )


def extract_appimage(path: Path, work: Path) -> Path:
    local = work / "app.AppImage"
    shutil.copy2(path, local)
    os.chmod(local, 0o755)
    subprocess.run(
        [str(local), "--appimage-extract"],
        cwd=work,
        check=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    extracted = work / "squashfs-root"
    if not extracted.is_dir():
        raise RuntimeError("AppImage did not produce squashfs-root")
    return extracted


def check_archive(path: Path) -> None:
    work = Path(tempfile.mkdtemp(prefix="imagebear-packaging-"))
    try:
        extracted = work / "tree"
        extracted.mkdir()
        label = path.name
        if path.name.endswith((".tar.gz", ".tgz")):
            with tarfile.open(path) as archive:
                for member in archive.getmembers():
                    if member.name.startswith("/") or ".." in Path(member.name).parts:
                        fail(f"{label}: unsafe archive path {member.name!r}")
                        return
                archive.extractall(extracted)
            check_tree(extracted, label)
        elif path.suffix == ".zip":
            with zipfile.ZipFile(path) as archive:
                for name in archive.namelist():
                    if name.startswith("/") or ".." in Path(name).parts:
                        fail(f"{label}: unsafe archive path {name!r}")
                        return
                archive.extractall(extracted)
            check_tree(extracted, label)
        elif path.suffix == ".deb":
            extract_deb(path, extracted)
            check_tree(extracted, label)
        elif path.name.endswith(".AppImage"):
            check_tree(extract_appimage(path, work), label)
        else:
            print(f"Packaging icon check: skipped unknown artifact {path}", file=sys.stderr)
    except (OSError, subprocess.CalledProcessError, tarfile.TarError, zipfile.BadZipFile) as error:
        fail(f"{path.name}: could not inspect artifact: {error}")
    finally:
        shutil.rmtree(work, ignore_errors=True)


def check_sources() -> None:
    read_svg(ROOT / "assets/imagebear-icon.svg", "0 0 2048 2048")
    read_svg(ROOT / "assets/imagebear-logo.svg", "0 0 2495 893")
    read_png(ROOT / "assets/imagebear-icon.png", 256)
    read_png(ROOT / "assets/imagebear-icon-1024.png", 1024)
    sizes = read_ico(ROOT / "packaging/imagebear.ico")
    missing = EXPECTED_ICO_SIZES - sizes
    if missing:
        fail(f"packaging/imagebear.ico is missing sizes: {sorted(missing)}")
    read_desktop(ROOT / "packaging" / DESKTOP)
    metainfo = ROOT / "packaging/io.github.Aureustaur.ImageBear.metainfo.xml"
    try:
        root = ElementTree.fromstring(metainfo.read_text(encoding="utf-8"))
        launchables = [
            element.text for element in root.iter() if element.tag.rsplit("}", 1)[-1] == "launchable"
        ]
        if DESKTOP not in launchables:
            fail(f"metainfo launchable does not name {DESKTOP}")
    except (ElementTree.ParseError, UnicodeDecodeError) as error:
        fail(f"invalid metainfo: {error}")

    flathub = ROOT / "packaging/flathub/io.github.Aureustaur.ImageBear.yml"
    text = flathub.read_text(encoding="utf-8")
    if "rename-icon: imagebear" not in text:
        fail("Flathub manifest does not rename the icon to imagebear")
    if "share/icons/hicolor/256x256/apps/imagebear.png" not in text:
        fail("Flathub manifest does not install imagebear.png")
    if "share/icons/hicolor/scalable/apps/imagebear.svg" not in text:
        fail("Flathub manifest does not install imagebear.svg")

    makefile = (ROOT / "Makefile").read_text(encoding="utf-8")
    if "share/icons/hicolor/256x256/apps/imagebear.png" not in makefile:
        fail("Makefile does not install imagebear.png")
    if "share/icons/hicolor/scalable/apps/imagebear.svg" not in makefile:
        fail("Makefile does not install imagebear.svg")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("artifacts", nargs="*", type=Path)
    parser.add_argument("--source-only", action="store_true")
    options = parser.parse_args()

    check_sources()
    if not options.source_only:
        for artifact in options.artifacts:
            check_archive(artifact)

    if errors:
        print(f"Packaging icon check failed with {len(errors)} error(s).", file=sys.stderr)
        return 1
    print("Packaging icon check passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
