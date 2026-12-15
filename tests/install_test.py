import hashlib
import io
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import unittest


INSTALLER = Path(__file__).resolve().parents[1] / "assets" / "install.sh"


class InstallTest(unittest.TestCase):
    def run_installer(self, platform="Darwin/arm64", failure="", legacy=False,
                      xdg=True, special_path=False, cache_tools=True):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root).resolve()
            commands = root / "commands"
            commands.mkdir()
            destination = root / ('bin "quotes" $cash `ticks` \\slash %field' if special_path else "bin with spaces")
            destination.mkdir()
            binary = destination / "tntop"
            binary.write_text("old")
            target = (
                "aarch64-apple-darwin"
                if platform == "Darwin/arm64"
                else "x86_64-unknown-linux-gnu"
            )
            asset = f"tntop-0.1.0-{target}"
            archive = root / f"{asset}.tar.gz"
            with tarfile.open(archive, "w:gz") as output:
                data = b"new"
                entry = tarfile.TarInfo(f"{asset}/tntop")
                entry.size = len(data)
                output.addfile(entry, io.BytesIO(data))
                if not legacy:
                    for name in ["tntop.desktop", "icon.svg", "icon.png"]:
                        if failure == "icon" and name == "icon.png":
                            continue
                        output.add(INSTALLER.parent / name, arcname=f"{asset}/{name}")
            checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
            if failure == "checksum":
                checksum = "0" * 64
            if failure == "archive":
                archive.write_bytes(b"not an archive")
                checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
            (root / "SHA256SUMS").write_text(f"{checksum}  {archive.name}\n")
            system, machine = platform.split("/")
            (commands / "uname").write_text(
                f'#!/bin/sh\ncase "$1" in -s) echo "{system}";; -m) echo "{machine}";; esac\n'
            )
            (commands / "curl").write_text(
                """#!/bin/sh
case "$*" in
*releases/latest*) echo '{"tag_name":"0.1.0"}'; exit ;;
esac
[ "$FAILURE" != download ] || exit 22
while [ "$#" -gt 0 ]; do
    case "$1" in
    https:*) source=${1##*/} ;;
    -o) shift; destination=$1 ;;
    esac
    shift
done
cp "$FIXTURES/$source" "$destination"
"""
            )
            for name in (["update-desktop-database", "gtk-update-icon-cache"] if cache_tools else []):
                (commands / name).write_text(
                    '#!/bin/sh\nprintf "%s\\n" "$0 $*" >> "$FIXTURES/caches"\n'
                    '[ "$FAILURE" != cache ]\n'
                )
            for command in commands.iterdir():
                command.chmod(0o755)
            if not cache_tools:
                for name in [
                    "sh", "sed", "grep", "awk", "mkdir", "mktemp", "rm",
                    "tar", "gzip", "cp", "chmod", "mv", "install", "sha256sum", "shasum",
                ]:
                    if executable := shutil.which(name):
                        (commands / name).symlink_to(executable)
            result = subprocess.run(
                ["sh", str(INSTALLER), "latest", str(destination)],
                env={
                    **os.environ,
                    "PATH": f"{commands}:{os.environ['PATH']}" if cache_tools else str(commands),
                    "FIXTURES": str(root),
                    "FAILURE": failure,
                    "HOME": str(root / "home"),
                    "XDG_DATA_HOME": str(root / "data with spaces") if xdg else "",
                },
                capture_output=True,
                text=True,
            )
            if failure not in ["", "cache"] or platform == "Linux/aarch64":
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(binary.read_text(), "old")
            else:
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(binary.read_text(), "new")
                self.assertTrue(os.access(binary, os.X_OK))
            self.assertEqual(list(destination.iterdir()), [binary])
            data_home = root / "data with spaces" if xdg else root / "home/.local/share"
            desktop = data_home / "applications/tntop.desktop"
            if platform == "Linux/x86_64" and not legacy and failure in ["", "cache"]:
                fields = dict(line.split("=", 1) for line in desktop.read_text().splitlines() if "=" in line)
                self.assertEqual(fields["Terminal"], "true")
                self.assertEqual(fields["Icon"], "tntop")
                self.assertEqual(fields["TryExec"].replace("\\\\", "\\"), str(binary))
                command = fields["Exec"].replace("\\\\", "\\").replace("%%", "%")
                self.assertEqual(
                    subprocess.check_output(["sh", "-c", 'printf "%s\\n" ' + command], text=True).rstrip("\n"),
                    str(binary),
                )
                for size, extension in [("scalable", "svg"), ("48x48", "png")]:
                    self.assertEqual(
                        (data_home / f"icons/hicolor/{size}/apps/tntop.{extension}").read_bytes(),
                        (INSTALLER.parent / f"icon.{extension}").read_bytes(),
                    )
                if cache_tools:
                    self.assertIn(str(data_home / "applications"), (root / "caches").read_text())
                    self.assertIn(str(data_home / "icons/hicolor"), (root / "caches").read_text())
                else:
                    self.assertFalse((root / "caches").exists())
                if shutil.which("desktop-file-validate"):
                    subprocess.run(["desktop-file-validate", str(desktop)], check=True)
            else:
                self.assertFalse(desktop.exists())

    def test_supported_platforms_replace_existing_binary(self):
        for platform in ["Darwin/arm64", "Linux/x86_64"]:
            with self.subTest(platform=platform):
                self.run_installer(platform)

    def test_unsupported_platform_keeps_existing_binary(self):
        self.run_installer("Linux/aarch64")

    def test_linux_launcher_handles_paths_and_default_data_home(self):
        self.run_installer("Linux/x86_64", xdg=False, special_path=True)

    def test_older_linux_archives_still_install_without_launcher_assets(self):
        self.run_installer("Linux/x86_64", legacy=True)

    def test_missing_icon_keeps_existing_binary(self):
        self.run_installer("Linux/x86_64", failure="icon")

    def test_cache_failure_does_not_fail_installation(self):
        self.run_installer("Linux/x86_64", failure="cache")

    def test_missing_cache_tools_do_not_fail_installation(self):
        self.run_installer("Linux/x86_64", cache_tools=False)

    def test_failed_download_checksum_or_extraction_keeps_existing_binary(self):
        for failure in ["download", "checksum", "archive"]:
            with self.subTest(failure=failure):
                self.run_installer(failure=failure)


if __name__ == "__main__":
    unittest.main()
