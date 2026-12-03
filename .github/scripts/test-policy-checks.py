import contextlib
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), Path(__file__).with_name(f"{name}.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


sources = load("check-dependency-sources")
evidence = load("check-review-evidence")
version_references = load("check-version")
pins = load("check-action-pins")

ROOT = Path(__file__).resolve().parents[2]

LOCK = """
version = 4

[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "librespot-core"
version = "0.8.0"
source = "{source}"
"""
OWN_LOCK_SOURCE = "git+https://github.com/crmne/librespot?rev=23fc42c#23fc42cff37848e51f0d8eaefad1a93941b71e59"


def flagged(found):
    return [path for path, _message in found]


class DependencySourcesTest(unittest.TestCase):
    def test_crates_io_and_crmne_repositories_pass(self):
        manifest = """
[dependencies]
serde = "1"
fastframe-text = { git = "https://github.com/crmne/fastframe", tag = "v0.5.1" }

[target.'cfg(windows)'.dependencies.fastframe-tray]
git = "https://github.com/crmne/fastframe.git"

[patch.crates-io]
librespot-core = { git = "https://github.com/crmne/librespot", rev = "23fc42c" }
"""
        found = sources.problems({"Cargo.toml": manifest, "Cargo.lock": LOCK.format(source=OWN_LOCK_SOURCE)})
        self.assertEqual(found, [])

    def test_the_maintainers_own_fork_passes(self):
        manifest = '[dependencies]\nscap = { git = "https://github.com/wendellalves23/scap", rev = "62eefab" }\n'
        lock = LOCK.format(
            source="git+https://github.com/wendellalves23/scap?rev=62eefab#62eefab"
        ).replace("librespot-core", "scap")
        self.assertEqual(sources.problems({"Cargo.toml": manifest, "Cargo.lock": lock}), [])

    def test_a_contributor_fork_fails_in_the_manifest_and_the_lockfile(self):
        manifest = '[patch.crates-io]\nlibrespot-core = { git = "https://github.com/dennisgr7/librespot", rev = "abc" }\n'
        lock = LOCK.format(source="git+https://github.com/dennisgr7/librespot?rev=abc#abc")
        found = sources.problems({"Cargo.toml": manifest, "Cargo.lock": lock})
        self.assertEqual(flagged(found), ["Cargo.lock", "Cargo.toml"])
        self.assertIn("dennisgr7/librespot", found[1][1])

    def test_approved_whatsapp_upstream_passes(self):
        for url in (
            "https://github.com/oxidezap/whatsapp-rust",
            "https://github.com/oxidezap/whatsapp-rust.git",
        ):
            manifest = f'[dependencies]\nwhatsapp-rust = {{ git = "{url}", rev = "abc" }}\n'
            lock = LOCK.format(source=f"git+{url}?rev=abc#abc").replace("librespot-core", "whatsapp-rust")
            self.assertEqual(sources.problems({"Cargo.toml": manifest, "Cargo.lock": lock}), [])

    def test_whatsapp_exception_does_not_allow_other_sources(self):
        for url in (
            "https://github.com/oxidezap/other-repository",
            "https://github.com/oxidezap/whatsapp-rust-fork",
            "https://github.com/other-owner/whatsapp-rust",
            "https://github.com/oxidezap/whatsapp-rust/extra",
            "https://github.com/oxidezap/%77hatsapp-rust",
            "https://github.com/oxidezap/../other-owner/whatsapp-rust",
            "https://gitlab.com/oxidezap/whatsapp-rust",
            "http://github.com/oxidezap/whatsapp-rust",
        ):
            manifest = f'[dependencies]\nwhatsapp-rust = {{ git = "{url}" }}\n'
            lock = LOCK.format(source=f"git+{url}?rev=abc#abc").replace("librespot-core", "whatsapp-rust")
            self.assertEqual(
                flagged(sources.problems({"Cargo.toml": manifest, "Cargo.lock": lock})),
                ["Cargo.lock", "Cargo.toml"],
                url,
            )

    def test_lookalike_owners_and_paths_out_of_crmne_fail(self):
        for url in (
            "https://github.com/crmne-fork/librespot",
            "https://github.com/crmne/../dennisgr7/librespot",
            "https://github.com/crmne/%2e%2e/dennisgr7/librespot",
            "https://gitlab.com/crmne/librespot",
            "http://github.com/crmne/librespot",
            "ssh://git@github.com/crmne/librespot",
            "https://github.com/crmne",
        ):
            found = sources.problems({"Cargo.toml": f'[dependencies]\nlibrespot-core = {{ git = "{url}" }}\n'})
            self.assertEqual(flagged(found), ["Cargo.toml"], url)

    def test_patches_from_a_path_or_another_registry_fail(self):
        manifest = """
[patch.crates-io]
egui = { path = "../egui/crates/egui" }
winit = { version = "0.30", registry = "mirror" }

[replace]
"rustls:0.23.0" = { path = "vendor/rustls" }
"""
        found = sources.problems({"Cargo.toml": manifest})
        self.assertEqual(len(found), 3)

    def test_other_registries_and_source_replacement_fail(self):
        lock = LOCK.format(source="registry+https://example.com/index")
        config = '[source.crates-io]\nreplace-with = "mirror"\n\n[source.mirror]\nregistry = "https://example.com/index"\n'
        found = sources.problems({"Cargo.lock": lock, ".cargo/config.toml": config})
        self.assertEqual(flagged(found), [".cargo/config.toml", "Cargo.lock"])


def asset_files(**extra):
    files = {
        "docs/_config.yml": b"logo: /assets/images/logo.svg\nimage: /screenshot.png\n",
        "docs/_guide/winamp.md": b"![The mini player](/assets/images/winamp.png)\n",
        "README.md": b'<img src="docs/assets/images/milkdrop-poster.jpg">\n',
        "docs/assets/images/logo.svg": b"<svg/>",
        "docs/assets/images/winamp.png": b"\x89PNG\0",
        "docs/assets/images/milkdrop-poster.jpg": b"\xff\xd8\0",
        "docs/screenshot.png": b"\x89PNG\0",
        "src/app.rs": b"// Before the queue moves, the cursor stays put.\n",
        "packaging/release-notes/v1.0.0/icon.png": b"\x89PNG\0",
    }
    files.update(extra)
    return files


class ReviewEvidenceTest(unittest.TestCase):
    def test_files_the_documentation_uses_pass(self):
        self.assertEqual(evidence.problems(asset_files()), [])

    def test_a_review_folder_fails_even_with_its_own_page(self):
        found = evidence.problems(
            asset_files(
                **{
                    "docs/assets/sharp-covers/README.md": b"![](after-dark-narrow.png)\n",
                    "docs/assets/sharp-covers/review.html": b'<img src="after-dark-narrow.png">',
                    "docs/assets/sharp-covers/after-dark-narrow.png": b"\x89PNG\0",
                    "docs/assets/prerelease-review/dark.png": b"\x89PNG\0",
                }
            )
        )
        self.assertEqual(
            flagged(found),
            [
                "docs/assets/prerelease-review/dark.png",
                "docs/assets/sharp-covers/README.md",
                "docs/assets/sharp-covers/after-dark-narrow.png",
                "docs/assets/sharp-covers/review.html",
            ],
        )

    def test_code_and_ci_naming_an_asset_do_not_count_as_documentation(self):
        found = evidence.problems(
            asset_files(
                **{
                    "docs/assets/cover-flight/t0016.jpg": b"\xff\xd8\0",
                    "src/demo.rs": b'const SHOT: &str = "docs/assets/cover-flight/t0016.jpg";\n',
                    ".github/scripts/test.py": b'"docs/assets/cover-flight/t0016.jpg"\n',
                }
            )
        )
        self.assertEqual(flagged(found), ["docs/assets/cover-flight/t0016.jpg"])

    def test_a_capture_dumped_beside_the_site_fails(self):
        found = evidence.problems(asset_files(**{"docs/captures/home-dark.png": b"\x89PNG\0"}))
        self.assertEqual(flagged(found), ["docs/captures/home-dark.png"])

    def test_review_named_media_fails_anywhere(self):
        names = [
            "review/index.html",
            "screenshots/before-dark-narrow.png",
            "assets/compare.html",
            ".github/comparison-light.webp",
            "packaging/release-notes/v1.0.0/queue-after.jpg",
            "src/testdata/after_t0016.mp4",
        ]
        found = evidence.problems(asset_files(**{name: b"\0" for name in names}))
        self.assertEqual(flagged(found), sorted(names))

    def test_review_words_inside_other_words_pass(self):
        names = ["assets/icons/crafter.svg", "docs/assets/images/afterglow.png", "src/reviewer.html"]
        files = asset_files(**{name: b"\0" for name in names})
        files["docs/_guide/glow.md"] = b"![Afterglow](/assets/images/afterglow.png)\n"
        self.assertEqual(evidence.problems(files), [])


CHECKOUT = "3d3c42e5aac5ba805825da76410c181273ba90b1"


class ActionPinsTest(unittest.TestCase):
    def test_a_full_commit_passes_with_or_without_its_tag_comment(self):
        workflow = (
            "steps:\n"
            f"  - uses: actions/checkout@{CHECKOUT} # v7\n"
            '  - uses: "actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9"\n'
        )
        self.assertEqual(pins.problems({".github/workflows/ci.yml": workflow}), [])

    def test_a_tag_fails_with_its_file_line_and_ref(self):
        workflow = "jobs:\n  build:\n    steps:\n      - uses: actions/checkout@v7\n"
        self.assertEqual(
            pins.problems({".github/workflows/ci.yml": workflow}),
            [(".github/workflows/ci.yml", 4, "actions/checkout@v7")],
        )

    def test_a_branch_fails(self):
        workflow = "steps:\n  - uses: dtolnay/rust-toolchain@stable\n  - uses: ruby/setup-ruby@v1\n"
        found = pins.problems({".github/workflows/ci.yml": workflow})
        self.assertEqual(
            [(line, ref) for _path, line, ref in found],
            [(2, "dtolnay/rust-toolchain@stable"), (3, "ruby/setup-ruby@v1")],
        )

    def test_a_local_action_passes(self):
        workflow = "steps:\n  - uses: ./.github/actions/build\n  - uses: ./packaging\n"
        self.assertEqual(pins.problems({".github/workflows/ci.yml": workflow}), [])

    def test_a_reusable_workflow_is_checked_the_same_way(self):
        mutable = "jobs:\n  settle:\n    uses: crmne/copilot-triage/.github/workflows/settle.yml@v0\n"
        self.assertEqual(
            pins.problems({".github/workflows/released-fixes.yml": mutable}),
            [
                (
                    ".github/workflows/released-fixes.yml",
                    3,
                    "crmne/copilot-triage/.github/workflows/settle.yml@v0",
                )
            ],
        )
        pinned = f"    uses: crmne/copilot-triage/.github/workflows/settle.yml@{CHECKOUT} # v0\n"
        self.assertEqual(pins.problems({".github/workflows/released-fixes.yml": pinned}), [])

    def test_only_forty_lowercase_hex_digits_pin(self):
        for ref in (
            f"actions/checkout@{CHECKOUT[:-1]}",
            f"actions/checkout@{CHECKOUT}0",
            f"actions/checkout@{CHECKOUT.upper()}",
            f"actions/checkout@v7@{CHECKOUT}",
            "actions/checkout@main",
            "actions/checkout@3d3c42e",
        ):
            with self.subTest(ref=ref):
                self.assertEqual(pins.problems({"w.yml": f"      - uses: {ref}\n"}), [("w.yml", 1, ref)])

    def test_a_uses_inside_a_script_is_not_a_step(self):
        workflow = (
            "steps:\n"
            "  - name: Explain the pin\n"
            "    run: |\n"
            "      cat <<'EOF'\n"
            "      uses: actions/checkout@v7\n"
            "      EOF\n"
            f"  - uses: actions/checkout@{CHECKOUT} # v7\n"
        )
        self.assertEqual(pins.problems({"w.yml": workflow}), [])

    def test_a_quoted_ref_and_a_comment_are_read(self):
        self.assertEqual(
            pins.problems({"w.yml": "      - uses: 'actions/checkout@v7' # v7\n"}),
            [("w.yml", 1, "actions/checkout@v7")],
        )

    def test_a_step_written_as_a_flow_mapping_is_checked(self):
        workflow = "steps:\n  - {uses: actions/checkout@v7}\n  - {uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1}\n"
        self.assertEqual(pins.problems({"w.yml": workflow}), [("w.yml", 2, "actions/checkout@v7")])

    def test_every_workflow_file_is_checked_in_order(self):
        text = "      - uses: actions/checkout@v7\n"
        found = pins.problems({"b.yml": text, "a.yml": text})
        self.assertEqual([path for path, _line, _ref in found], ["a.yml", "b.yml"])


class ActionPinScriptTest(unittest.TestCase):
    def test_the_script_walks_the_workflow_directory(self):
        with tempfile.TemporaryDirectory(prefix="zapwell-pins-") as temp:
            root = Path(temp).resolve()
            workflows = root / ".github/workflows"
            workflows.mkdir(parents=True)
            (workflows / "ci.yml").write_text("jobs:\n  build:\n    steps:\n      - uses: actions/checkout@v7\n")
            (workflows / "policy.yml").write_text(
                f"jobs:\n  policy:\n    steps:\n      - uses: actions/checkout@{CHECKOUT} # v7\n"
            )
            (workflows / "triage.yaml").write_text("jobs:\n  triage:\n    steps:\n      - uses: crmne/copilot-triage@v0\n")
            scripts = root / ".github/scripts"
            scripts.mkdir(parents=True)
            shutil.copy2(ROOT / ".github/scripts/check-action-pins.py", scripts / "check-action-pins.py")
            result = subprocess.run(
                [sys.executable, str(scripts / "check-action-pins.py")],
                cwd=root,
                capture_output=True,
                text=True,
                env={key: value for key, value in os.environ.items() if key != "GITHUB_ACTIONS"},
            )
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn(".github/workflows/ci.yml:4: actions/checkout@v7", result.stdout)
        self.assertIn(".github/workflows/triage.yaml:4: crmne/copilot-triage@v0", result.stdout)
        self.assertNotIn("policy.yml", result.stdout)

    def test_the_script_exits_zero_when_everything_is_pinned(self):
        with tempfile.TemporaryDirectory(prefix="zapwell-pins-") as temp:
            root = Path(temp).resolve()
            workflows = root / ".github/workflows"
            workflows.mkdir(parents=True)
            (workflows / "ci.yml").write_text(
                f"jobs:\n  build:\n    steps:\n      - uses: actions/checkout@{CHECKOUT} # v7\n"
                "      - uses: ./.github/actions/build\n"
            )
            scripts = root / ".github/scripts"
            scripts.mkdir(parents=True)
            shutil.copy2(ROOT / ".github/scripts/check-action-pins.py", scripts / "check-action-pins.py")
            result = subprocess.run(
                [sys.executable, str(scripts / "check-action-pins.py")],
                cwd=root,
                capture_output=True,
                text=True,
                env={key: value for key, value in os.environ.items() if key != "GITHUB_ACTIONS"},
            )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(result.stdout, "")


def version_files(version="0.21.3", **extra):
    files = {
        "Cargo.toml": f'[package]\nname = "zapwell"\nversion = "{version}"\n',
        "Cargo.lock": (
            '[[package]]\n'
            'name = "something-else"\n'
            'version = "9.9.9"\n'
            '\n'
            '[[package]]\n'
            'name = "zapwell"\n'
            f'version = "{version}"\n'
        ),
        "docs/_config.yml": f'zapwell_version: "{version}"\n',
        "docs/_data/versions.yml": (
            f"current: v{version}\n"
            "items:\n"
            f"  - id: v{version}\n"
            f"    title: v{version}\n"
            "    url: /download/\n"
            "  - title: Changelog\n"
            "    url: https://example.invalid/releases\n"
            "    external: true\n"
        ),
        "packaging/flatpak/app.zapwell.ZapWell.metainfo.xml": (
            "<component>\n  <releases>\n"
            f'    <release version="{version}" date="2026-01-01">\n'
            f"      <url>https://example.invalid/tag/v{version}</url>\n"
            "    </release>\n"
            f'    <release version="0.0.1" date="2025-01-01">\n'
            "    </release>\n"
            "  </releases>\n</component>\n"
        ),
        f"packaging/release-notes/v{version}.md": "",
    }
    files.update(extra)
    return files


class VersionReferencesTest(unittest.TestCase):
    def test_matching_references_pass(self):
        self.assertEqual(version_references.problems(version_files()), [])

    def test_docs_and_the_version_menu_must_agree(self):
        found = version_references.problems(
            version_files(
                **{
                    "docs/_config.yml": 'zapwell_version: "0.21.2"\n',
                    "docs/_data/versions.yml": "current: v0.21.1\nitems:\n  - id: v0.21.0\n    title: v0.20.9\n",
                }
            )
        )
        self.assertEqual(
            flagged(found),
            ["docs/_config.yml", "docs/_data/versions.yml", "docs/_data/versions.yml", "docs/_data/versions.yml"],
        )
        self.assertIn("0.21.2", found[0][1])

    def test_the_newest_flatpak_release_must_agree(self):
        files = version_files()
        files["packaging/flatpak/app.zapwell.ZapWell.metainfo.xml"] = (
            '<releases>\n  <release version="0.22.0" date="2026-01-01">\n  </release>\n</releases>\n'
        )
        found = version_references.problems(files)
        self.assertEqual(flagged(found), ["packaging/flatpak/app.zapwell.ZapWell.metainfo.xml"])
        self.assertIn("0.22.0", found[0][1])

    def test_release_notes_are_named_for_the_version(self):
        files = version_files()
        files.pop("packaging/release-notes/v0.21.3.md")
        found = version_references.problems(files)
        self.assertEqual(flagged(found), ["packaging/release-notes/v0.21.3.md"])

    def test_quoted_yaml_values_still_agree(self):
        files = version_files()
        files["docs/_config.yml"] = "zapwell_version: 0.21.3\n"
        files["docs/_data/versions.yml"] = 'current: "v0.21.3"\nitems:\n  - id: "v0.21.3"\n    title: v0.21.3\n'
        self.assertEqual(version_references.problems(files), [])

    def test_a_manifest_without_a_package_version_fails_alone(self):
        files = version_files()
        files["Cargo.toml"] = '[package]\nname = "zapwell"\n'
        found = version_references.problems(files)
        self.assertEqual(flagged(found), ["Cargo.toml"])

    def test_the_lockfile_must_name_the_same_version(self):
        files = version_files()
        files["Cargo.lock"] = (
            '[[package]]\nname = "zapwell"\nversion = "0.21.2"\n'
        )
        found = version_references.problems(files)
        self.assertEqual(flagged(found), ["Cargo.lock"])
        self.assertIn("0.21.2", found[0][1])

    def test_the_lockfile_must_list_the_zapwell_package(self):
        files = version_files()
        files["Cargo.lock"] = '[[package]]\nname = "something-else"\nversion = "0.21.3"\n'
        found = version_references.problems(files)
        self.assertEqual(flagged(found), ["Cargo.lock"])
        self.assertIn("missing", found[0][1])

    def test_a_newer_flatpak_release_below_the_first_fails(self):
        files = version_files()
        files["packaging/flatpak/app.zapwell.ZapWell.metainfo.xml"] = (
            "<releases>\n"
            '  <release version="0.21.3" date="2026-01-01">\n  </release>\n'
            '  <release version="0.22.0" date="2026-02-01">\n  </release>\n'
            "</releases>\n"
        )
        found = version_references.problems(files)
        self.assertEqual(flagged(found), ["packaging/flatpak/app.zapwell.ZapWell.metainfo.xml"])
        self.assertIn("0.22.0", found[0][1])

    def test_an_older_flatpak_release_below_the_first_passes(self):
        files = version_files()
        files["packaging/flatpak/app.zapwell.ZapWell.metainfo.xml"] = (
            "<component>\n  <releases>\n"
            '    <release date="2026-01-01" version="0.21.3">\n    </release>\n'
            '    <release version="0.21.2" date="2025-12-01">\n    </release>\n'
            "  </releases>\n</component>\n"
        )
        self.assertEqual(version_references.problems(files), [])

    def test_the_first_version_menu_item_must_agree(self):
        files = version_files()
        files["docs/_data/versions.yml"] = (
            "current: v0.21.3\n"
            "items:\n"
            "  - id: v0.21.2\n"
            "    title: v0.21.2\n"
            "    url: /download/\n"
        )
        found = version_references.problems(files)
        self.assertEqual(flagged(found), ["docs/_data/versions.yml", "docs/_data/versions.yml"])
        self.assertIn("0.21.2", found[0][1])

    def test_a_prerelease_passes_every_reference(self):
        self.assertEqual(version_references.problems(version_files("0.22.0-rc.1")), [])

    def test_a_package_version_that_is_not_a_release_is_refused(self):
        for version in ("0.22", "0.22.0+local", "0.22.0-01"):
            with self.subTest(version=version):
                found = version_references.problems(version_files(version))
                self.assertEqual(flagged(found), ["Cargo.toml"])

    def test_prerelease_ordering_is_semver_order(self):
        order = version_references.release_order
        self.assertLess(order("0.21.3"), order("0.22.0-rc.1"))
        self.assertLess(order("0.22.0-rc.1"), order("0.22.0-rc.2"))
        self.assertLess(order("0.22.0-rc.9"), order("0.22.0-rc.10"))
        self.assertLess(order("0.22.0-alpha"), order("0.22.0-alpha.1"))
        self.assertLess(order("0.22.0-rc.1"), order("0.22.0"))
        self.assertIsNone(order("0.22"))
        self.assertIsNone(order("0.22.0+local"))

    def test_a_prerelease_below_its_release_is_not_newer(self):
        files = version_files("0.22.0")
        files["packaging/flatpak/app.zapwell.ZapWell.metainfo.xml"] = (
            "<releases>\n"
            '  <release version="0.22.0" date="2026-02-01">\n  </release>\n'
            '  <release version="0.22.0-rc.1" date="2026-01-15">\n  </release>\n'
            '  <release version="0.21.3" date="2025-11-17">\n  </release>\n'
            "</releases>\n"
        )
        self.assertEqual(version_references.problems(files), [])


# The bump tests run the real script in a throwaway checkout, with a cargo that
# only refreshes the lockfile: the script's own steps, the checker it calls and
# the trap that restores the tree are the ones under test, without a build.
CARGO_STUB = r'''#!/usr/bin/env bash
set -euo pipefail
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
awk -v v="$version" '
  /^name = "zapwell"$/ { found = 1; print; next }
  found && /^version = "/ {
    sub(/^version = "[^"]*"/, "version = \"" v "\"")
    found = 0
  }
  { print }
' Cargo.lock >Cargo.lock.bump
mv Cargo.lock.bump Cargo.lock
'''

METAINFO_PATH = "packaging/flatpak/app.zapwell.ZapWell.metainfo.xml"


@contextlib.contextmanager
def bump_checkout(files):
    """A committed throwaway checkout with the bump script, its checker and a stub cargo."""
    with tempfile.TemporaryDirectory(prefix="zapwell-bump-") as temp:
        base = Path(temp).resolve()
        repo = base / "repo"
        tools = base / "bin"
        for path, text in files.items():
            target = repo / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text)
        (repo / "packaging").mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / "packaging/bump-version.sh", repo / "packaging/bump-version.sh")
        (repo / ".github/scripts").mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / ".github/scripts/check-version.py", repo / ".github/scripts/check-version.py")
        tools.mkdir()
        cargo = tools / "cargo"
        cargo.write_text(CARGO_STUB)
        cargo.chmod(0o755)
        env = dict(os.environ, PATH=f"{tools}:{os.environ.get('PATH', '')}")
        subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
        subprocess.run(["git", "add", "-A"], cwd=repo, check=True)
        subprocess.run(
            [
                "git",
                "-c",
                "user.name=ZapWell policy test",
                "-c",
                "user.email=policy@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "fixture",
            ],
            cwd=repo,
            check=True,
        )
        yield repo, env


def run_bump(repo, env, *arguments):
    return subprocess.run(
        ["bash", "packaging/bump-version.sh", *arguments],
        cwd=repo,
        env=env,
        capture_output=True,
        text=True,
    )


def git_status(repo):
    return subprocess.run(
        ["git", "status", "--porcelain"],
        cwd=repo,
        capture_output=True,
        text=True,
        check=True,
    ).stdout


class BumpVersionTest(unittest.TestCase):
    def test_a_downgrade_is_refused_and_nothing_changes(self):
        for version in ("0.21.2", "0.21.3"):
            with self.subTest(version=version), bump_checkout(version_files()) as (repo, env):
                notes = sorted(os.listdir(repo / "packaging/release-notes"))
                result = run_bump(repo, env, version)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("a bump must name a newer release", result.stderr)
                self.assertEqual(git_status(repo), "")
                self.assertEqual(sorted(os.listdir(repo / "packaging/release-notes")), notes)

    def test_a_failed_edit_restores_every_file(self):
        files = version_files()
        files[METAINFO_PATH] = "<component></component>\n"
        before = dict(files)
        with bump_checkout(files) as (repo, env):
            result = run_bump(repo, env, "0.22.0")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("does not have the line this script updates", result.stderr)
            self.assertEqual({path: (repo / path).read_text() for path in before}, before)
            self.assertEqual(git_status(repo), "")
            self.assertFalse((repo / "packaging/release-notes/v0.22.0.md").exists())

    def test_a_failed_final_check_restores_every_file_and_removes_the_note(self):
        files = version_files()
        files[METAINFO_PATH] = (
            "<component>\n  <releases>\n"
            '    <release version="0.21.3" date="2025-11-17">\n    </release>\n'
            '    <release version="0.23.0" date="2026-02-01">\n    </release>\n'
            "  </releases>\n</component>\n"
        )
        before = dict(files)
        with bump_checkout(files) as (repo, env):
            result = run_bump(repo, env, "0.22.0")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("the version references still disagree", result.stderr)
            self.assertEqual({path: (repo / path).read_text() for path in before}, before)
            self.assertEqual(git_status(repo), "")
            self.assertFalse((repo / "packaging/release-notes/v0.22.0.md").exists())

    def test_a_prerelease_bumps_every_reference(self):
        with bump_checkout(version_files()) as (repo, env):
            result = run_bump(repo, env, "0.22.0-rc.1")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn('version = "0.22.0-rc.1"', (repo / "Cargo.toml").read_text())
            self.assertIn('version = "0.22.0-rc.1"', (repo / "Cargo.lock").read_text())
            self.assertIn('zapwell_version: "0.22.0-rc.1"', (repo / "docs/_config.yml").read_text())
            self.assertIn("current: v0.22.0-rc.1", (repo / "docs/_data/versions.yml").read_text())
            metainfo = (repo / METAINFO_PATH).read_text()
            self.assertIn('<release version="0.22.0-rc.1"', metainfo)
            self.assertTrue((repo / "packaging/release-notes/v0.22.0-rc.1.md").is_file())
            checked = run_bump(repo, env, "--check")
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)


if __name__ == "__main__":
    unittest.main()
