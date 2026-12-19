#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Disposable Linux amd64 fixture. Never run the compiled program or install a package.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
binary="$work/carbon-desktop-gpui"
revision=0123456789abcdef0123456789abcdef01234567
out="$work/out"
mkdir "$out"
deb="$out/carbon-desktop-gpui-smoke_0.0.0+smoke.0123456789ab_amd64.deb"
assemble() {
    python3 scripts/assemble-gpui-smoke-deb.py --binary "$binary" --output-dir "$out" \
        --expect-target x86_64-unknown-linux-gnu --expect-revision "$revision" --expect-sha256 "$1"
}

echo 'int main(void) { return 0; }' | cc -x c -o "$binary" -
sha=$(sha256sum "$binary" | cut -c1-64)
if assemble "$(printf '%064d' 0)" 2>"$work/error"; then exit 1; fi
grep -q DIGEST_MISMATCH "$work/error"
test -z "$(ls -A "$out")"
assemble "$sha"
test "$(dpkg-deb -f "$deb" Package)" = carbon-desktop-gpui-smoke
test "$(dpkg-deb -f "$deb" Version)" = 0.0.0+smoke.0123456789ab
test "$(dpkg-deb -f "$deb" Architecture)" = amd64
dpkg-deb -f "$deb" Depends | grep -qw libc6
dpkg-deb -x "$deb" "$work/extracted"
cmp "$binary" "$work/extracted/usr/bin/carbon-desktop-gpui"
doc="$work/extracted/usr/share/doc/carbon-desktop-gpui-smoke"
cmp design-system/landscapes/NOTICE.md "$doc/notices/landscapes-NOTICE.md"
grep -q "$revision" "$doc/review-manifest.json"

# An occupied destination (including a dangling link) belongs to someone else.
mv "$deb" "$work/checked.deb"
ln -s "$work/absent" "$deb"
if assemble "$sha" 2>"$work/error"; then exit 1; fi
grep -q 'output already exists' "$work/error"
test -L "$deb"
test ! -e "$work/absent"
unlink "$deb"

# A dynamically linked executable can pass the portable header and digest
# checks even when the build host cannot resolve one of its dependencies.
lib="$work/libcarbon-disposable-fixture.so.1"
echo 'int fixture(void) { return 1; }' | cc -x c -shared -fPIC -Wl,-soname,"${lib##*/}" -o "$lib" -
echo 'int fixture(void); int main(void) { return fixture(); }' | cc -x c - -x none "$lib" -o "$binary"
unlink "$lib"
if assemble "$(sha256sum "$binary" | cut -c1-64)" 2>"$work/error"; then exit 1; fi
grep -Fq "${lib##*/}" "$work/error"
test -z "$(ls -A "$out")"
echo "PASS disposable amd64 archive, notice forwarding, digest, occupied path and unresolved library"
