#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Verify externally obtained launch corpus files without downloading or executing them.

For vanilla versions the script hashes each pinned version document against the
corpus SHA-256 and checks the identity, entry point, Java major and asset-index
identity declared inside that document. It does not hash asset-index bytes.
Byte-level index evidence is optional: supply `<version>.index.json` for the
canonical revision and `<version>.<sha1>.index.json` for a legacy revision to
verify the index bytes against the declared SHA-1 and size.

Each still-accepted legacy revision must be supplied as `<version>.<sha1>.json`
with the legacy SHA-256 from the corpus and the legacy asset-index SHA-1; the
script prints a warning when such a file is absent. Pass `--vanilla-only` to
limit the run to the vanilla corpus and skip the 1.8.9/Forge comparison inputs.
"""
import argparse
import hashlib
import json
from pathlib import Path
import sys
from zipfile import ZipFile


def require(condition, message):
    if not condition:
        raise ValueError(message)


def check_hash(path, digest, algorithm="sha256"):
    with path.open("rb") as file:
        actual = hashlib.file_digest(file, algorithm).hexdigest()
    require(actual == digest, f"{path.name} has an unexpected {algorithm.upper()}")


def check_optional_index(inputs, name, sha1, size):
    path = inputs / name
    if not path.is_file():
        return
    check_hash(path, sha1, "sha1")
    require(size is None or path.stat().st_size == size, f"{path.name} has an unexpected size")
    print(f"{name}: index bytes verified")


def check_vanilla(inputs, pins):
    for pin in pins:
        version = pin["version"]
        path = inputs / f"{version}.json"
        check_hash(path, pin["sha256"])
        data = json.loads(path.read_bytes())
        require(data["id"] == version, "Unexpected vanilla version")
        require(data["mainClass"] == "net.minecraft.client.main.Main", "Unexpected entry point")
        require(data["javaVersion"]["majorVersion"] == pin["javaMajor"], "Unexpected Java major")
        index = data["assetIndex"]
        require(index["id"] == pin["assetIndex"] and index["sha1"] == pin["assetIndexSha1"],
                "Unexpected asset index")
        check_optional_index(inputs, f"{version}.index.json", pin["assetIndexSha1"], index["size"])
        for revision in pin.get("legacyRevisions", []):
            require(revision["sha256"] != pin["sha256"], "A legacy revision repeats the canonical digest")
            legacy_path = inputs / f"{version}.{revision['sha1']}.json"
            if not legacy_path.is_file():
                print(f"warning: {version}: legacy revision {revision['sha1']} is absent; the "
                      "admission evidence must supply both revisions")
                continue
            check_hash(legacy_path, revision["sha256"])
            legacy = json.loads(legacy_path.read_bytes())
            require(legacy["id"] == version, "Unexpected legacy vanilla version")
            require(legacy["mainClass"] == data["mainClass"], "Unexpected legacy entry point")
            require(legacy["javaVersion"]["majorVersion"] == pin["javaMajor"],
                    "Unexpected legacy Java major")
            legacy_index = legacy["assetIndex"]
            require(legacy_index["id"] == index["id"], "Unexpected legacy asset index id")
            require(legacy_index["sha1"] == revision["assetIndexSha1"]
                    and legacy_index["sha1"] != index["sha1"], "Unexpected legacy asset index")
            check_optional_index(inputs, f"{version}.{revision['sha1']}.index.json",
                                 revision["assetIndexSha1"], legacy_index["size"])
            print(f"{version}: legacy revision {revision['sha1']} verified "
                  f"(Java {pin['javaMajor']}, asset index {legacy_index['id']})")
        print(f"{version}: modern manifest, Java {pin['javaMajor']}, asset index {index['id']}")


def check_comparison(inputs, pins):
    legacy = pins["legacy"]
    path = inputs / f"{legacy['id']}.json"
    check_hash(path, legacy["sha256"])
    data = json.loads(path.read_bytes())
    require(data["id"] == legacy["id"] and data["mainClass"] == legacy["mainClass"],
            "Unexpected legacy metadata")
    require(data["javaVersion"]["majorVersion"] == legacy["javaMajor"], "Unexpected legacy Java")
    require(data["assetIndex"]["id"] == legacy["assetIndex"], "Unexpected legacy asset index")
    require(isinstance(data.get("minecraftArguments"), str) == legacy["legacyArguments"],
            "Expected a legacy argument string")
    print(f"{legacy['id']}: legacy argument string and Java {legacy['javaMajor']}")

    forge = pins["forge"]
    path = inputs / f"forge-{forge['id']}-installer.jar"
    check_hash(path, forge["sha256"])
    with ZipFile(path) as jar:
        item = jar.getinfo(forge["entry"])
        require(item.file_size <= 1024 * 1024, "Forge profile exceeds the metadata size limit")
        data = json.loads(jar.read(item))
    require(data["minecraft"] == forge["minecraft"], "Unexpected Forge Minecraft version")
    processors = [proc["jar"] for proc in data["processors"]
                  if "sides" not in proc or "client" in proc["sides"]]
    require(processors == forge["clientProcessorArtifacts"], "Unexpected Forge client processors")
    print(f"Forge {forge['id']}: {len(processors)} client processors inspected as data")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", type=Path)
    parser.add_argument("--vanilla-only", action="store_true",
                        help="verify only the vanilla corpus pins and skip the 1.8.9/Forge "
                             "comparison inputs")
    args = parser.parse_args()
    corpus = Path(__file__).resolve().parents[1] / "fixtures" / "launch-corpus"
    try:
        check_vanilla(args.inputs, json.loads((corpus / "vanilla.json").read_bytes()))
        if not args.vanilla_only:
            check_comparison(args.inputs, json.loads((corpus / "comparison.json").read_bytes()))
    except (KeyError, OSError, ValueError) as error:
        parser.exit(1, f"Corpus verification failed: {error}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
