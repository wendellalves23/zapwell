#!/usr/bin/env python3
"""Fails when the version references in the repository disagree.

The release workflow tags a commit with the package version in Cargo.toml, so
every copy of the version has to name the same release: the manifest, the
lockfile, the documentation settings, the version menu, the newest Flatpak
release, and the release notes file. `packaging/bump-version.sh` updates all of
them together; this check keeps a hand edit from leaving one behind.

A release version is X.Y.Z, or a prerelease such as X.Y.Z-rc.1: Cargo accepts
one, the workflow tags it, and the workflow publishes a tag with a dash as a
prerelease. The newest Flatpak release is the first <release> in the metainfo,
so a newer release appended below it fails.
"""

import os
import re
import sys
from pathlib import Path

MANIFEST = "Cargo.toml"
LOCK = "Cargo.lock"
CONFIG = "docs/_config.yml"
VERSIONS = "docs/_data/versions.yml"
METAINFO = "packaging/flatpak/app.zapwell.ZapWell.metainfo.xml"
NOTES = "packaging/release-notes/v{version}.md"
REQUIRED = (MANIFEST, LOCK, CONFIG, VERSIONS, METAINFO)

# Semver's release syntax without build metadata. The workflow tags the
# package version exactly, so anything this accepts is a tag it can release.
RELEASE = re.compile(
    r"(?P<core>(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*))"
    r"(?:-(?P<prerelease>(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*)"
    r"(?:\.(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*))*))?"
)
CONFIG_VERSION = re.compile(r"^zapwell_version:[ \t]*(?P<version>[^\s#]+)", re.MULTILINE)
METAINFO_RELEASE = re.compile(r"<release\b[^>]*>")
METAINFO_VERSION = re.compile(r"(?:^|\s)version=\"(?P<version>[^\"]*)\"")
CURRENT = re.compile(r"^current:[ \t]*(?P<version>[^\s#]+)", re.MULTILINE)


def quoted(value):
    """A YAML scalar without the quotes a person may have written around it."""
    return value.strip("\"'") if value is not None else None


def unversion(value):
    """0.21.3 for v0.21.3, 0.22.0-rc.1 for v0.22.0-rc.1, else unchanged."""
    value = quoted(value)
    if value is None:
        return None
    if value.startswith("v"):
        stripped = value[1:]
        return stripped if RELEASE.fullmatch(stripped) else value
    return value


def release_order(value):
    """The semver precedence key of a release version, or None without one.

    Build metadata would compare equal to its release, so it is not accepted;
    the workflow could tag it, but no release here uses it.
    """
    match = RELEASE.fullmatch(value) if value is not None else None
    if match is None:
        return None
    core = tuple(int(part) for part in match.group("core").split("."))
    prerelease = match.group("prerelease")
    if prerelease is None:
        return (core, 1)
    identifiers = []
    for identifier in prerelease.split("."):
        if identifier.isdigit():
            identifiers.append((0, int(identifier)))
        else:
            identifiers.append((1, identifier))
    return (core, 0, identifiers)


def first_item(text):
    """The keys of the first version menu item, or None without an items list."""
    lines = text.splitlines()
    start = next((index for index, line in enumerate(lines) if re.fullmatch(r"items:\s*", line)), None)
    if start is None:
        return None
    item = {}
    for line in lines[start + 1 :]:
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if not line.startswith(" "):
            break
        stripped = line.strip()
        if stripped.startswith("- "):
            if item:
                break
            stripped = stripped[2:]
        key, colon, value = stripped.partition(":")
        if colon:
            item[key.strip()] = value.strip().strip("\"'")
    return item or None


def metainfo_releases(text):
    """The version every <release> entry names, in document order, None without one."""
    releases = []
    for tag in METAINFO_RELEASE.findall(text):
        found = METAINFO_VERSION.search(tag)
        releases.append(found.group("version") if found else None)
    return releases


def problems(files):
    """Returns (path, message) for every version reference disagreeing with Cargo.toml.

    `files` maps repository paths to text. A release note's name is all that is
    read, so an empty string is enough for it.
    """
    package = re.search(r'^version = "(?P<version>[^"]+)"', files.get(MANIFEST, ""), re.MULTILINE)
    if package is None:
        return [(MANIFEST, 'no package version line; expected version = "X.Y.Z" in [package]')]
    version = package.group("version")
    if RELEASE.fullmatch(version) is None:
        return [(MANIFEST, f'package version "{version}" is not X.Y.Z or X.Y.Z-<prerelease>')]

    found = []

    def disagree(path, reference, value):
        if value is None:
            found.append((path, f"{reference} is missing"))
        elif value != version:
            found.append((path, f"{reference} is {value}, Cargo.toml says {version}"))

    lock = None
    for block in files.get(LOCK, "").split("[[package]]"):
        if re.search(r'^name = "zapwell"$', block, re.MULTILINE):
            found_version = re.search(r'^version = "(?P<version>[^"]+)"', block, re.MULTILINE)
            if found_version:
                lock = found_version.group("version")
            break
    disagree(LOCK, "the zapwell package version", lock)

    config = CONFIG_VERSION.search(files.get(CONFIG, ""))
    disagree(CONFIG, "zapwell_version", quoted(config.group("version")) if config else None)

    listed = files.get(VERSIONS, "")
    current = CURRENT.search(listed)
    disagree(VERSIONS, "the version menu's current", unversion(current.group("version")) if current else None)
    item = first_item(listed)
    disagree(VERSIONS, "the first version menu item's id", unversion(item.get("id")) if item else None)
    disagree(VERSIONS, "the first version menu item's title", unversion(item.get("title")) if item else None)

    releases = metainfo_releases(files.get(METAINFO, ""))
    newest = releases[0] if releases else None
    disagree(METAINFO, "the newest Flatpak release", newest)
    newest_order = release_order(newest)
    if newest_order is not None:
        for later in releases[1:]:
            later_order = release_order(later)
            if later_order is not None and later_order > newest_order:
                found.append(
                    (
                        METAINFO,
                        f"release {later} is newer than the first release {newest}; "
                        "the newest release is listed first",
                    )
                )
                break

    notes = NOTES.format(version=version)
    if notes not in files:
        found.append((notes, f"missing; the release notes for {version} are named for the version"))

    return found


def repository_files(root):
    files = {path: (root / path).read_text() for path in REQUIRED}
    notes = root / "packaging/release-notes"
    if notes.is_dir():
        for path in notes.glob("v*.md"):
            files[path.relative_to(root).as_posix()] = ""
    return files


def main():
    root = Path(__file__).resolve().parents[2]
    try:
        files = repository_files(root)
    except FileNotFoundError as error:
        print(f"missing version file: {error.filename}", file=sys.stderr)
        return 1
    found = problems(files)
    for path, message in found:
        print(f"::error file={path}::{message}" if os.environ.get("GITHUB_ACTIONS") else f"{path}: {message}")
    if found:
        count = len(found)
        print(
            f"{count} version reference{'s' if count != 1 else ''} disagree. Update them together with "
            "packaging/bump-version.sh X.Y.Z, or check them with packaging/bump-version.sh --check."
        )
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
