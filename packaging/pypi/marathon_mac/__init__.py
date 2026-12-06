"""Runs the prebuilt `marathon` command, downloading it on first use.

The release that matches this package's version is fetched from GitHub,
checked against its SHA-256, and cached in ~/Library/Caches/marathon-mac.
"""

import hashlib
import os
import platform
import shutil
import sys
import tarfile
import tempfile
import urllib.request
from importlib.metadata import version as _version
from pathlib import Path

ASSET = "Marathon-macos-arm64.tar.gz"


def _binary() -> Path:
    v = _version("marathon-mac")
    root = Path.home() / "Library" / "Caches" / "marathon-mac" / v
    binary = root / "Marathon.app" / "Contents" / "Helpers" / "marathon"
    if binary.exists():
        return binary
    if sys.platform != "darwin" or platform.machine() != "arm64":
        sys.exit("marathon: Marathon needs an Apple Silicon Mac.")
    url = f"https://github.com/abe238/marathon/releases/download/v{v}/{ASSET}"
    with urllib.request.urlopen(url) as r:
        data = r.read()
    with urllib.request.urlopen(url + ".sha256") as r:
        want = r.read().decode().split()[0]
    got = hashlib.sha256(data).hexdigest()
    if want != got:
        sys.exit(f"marathon: checksum mismatch (expected {want}, got {got})")
    root.parent.mkdir(parents=True, exist_ok=True)
    tmp = Path(tempfile.mkdtemp(dir=root.parent))
    try:
        archive = tmp / ASSET
        archive.write_bytes(data)
        with tarfile.open(archive) as t:
            if sys.version_info >= (3, 12):
                t.extractall(tmp, filter="tar")
            else:
                t.extractall(tmp)
        archive.unlink()
        shutil.rmtree(root, ignore_errors=True)
        tmp.rename(root)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    return binary


def main() -> None:
    binary = str(_binary())
    # Tells `marathon update` which Python tool put it here.
    env = {**os.environ, "MARATHON_VIA": "pypi", "MARATHON_PYTHON": sys.executable}
    os.execve(binary, [binary, *sys.argv[1:]], env)
