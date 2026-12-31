"""Install the pinned Bun binary on an x64 GitHub Actions runner."""
import base64
import hashlib
import io
import os
import subprocess
import sys
import tarfile
import urllib.request
from pathlib import Path

VERSION = "1.4.2"
# npm dist.integrity of the platform archives, checked before unpacking.
PACKAGES = {
    "linux": ("linux-x64", "9/E/UXOTpSo3YsV5g+FhtTd/qTpiWoKuxS12cqtuYA1ssu9fRAoPQnipFgGyck3tWO63iUdxBiygq+kELFawng=="),
    "win32": ("windows-x64", "+bN6OuVld/9diT/RLSXSW7JE6CvNE3gL9XsAEjULi1nUsXd6DNO6GuA9jNdNb3r8PdJFnYHr5aypNV1Oj3Rd9g=="),
}


def install(platform, directory):
    target, digest = PACKAGES[platform]
    name = "bun-" + target
    url = f"https://registry.npmjs.org/@oven/{name}/-/{name}-{VERSION}.tgz"
    with urllib.request.urlopen(url, timeout=90) as response:
        data = response.read(100 * 1024 * 1024)
    if hashlib.sha512(data).digest() != base64.b64decode(digest):
        raise ValueError("Unexpected Bun archive digest")
    binary = directory / ("bun.exe" if platform == "win32" else "bun")
    directory.mkdir()
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        member = archive.getmember("package/bin/" + binary.name)
        if not member.isfile():
            raise ValueError("Expected a regular Bun executable")
        binary.write_bytes(archive.extractfile(member).read())
    binary.chmod(0o755)
    return binary


if __name__ == "__main__":
    binary = install(sys.platform, Path(os.environ["RUNNER_TEMP"]) / "desktop-bun")
    if subprocess.check_output([binary, "--version"], text=True).strip() != VERSION:
        raise ValueError("Unexpected Bun version")
    with open(os.environ["GITHUB_PATH"], "a", encoding="utf-8") as path:
        print(binary.parent, file=path)
