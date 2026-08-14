#!/usr/bin/env bash
# Assemble and sign "Wifitui Scanner.app".
#
# macOS will not attribute a Location Services request to a binary run from a
# terminal, so the CoreWLAN scan lives in this bundle instead (see the macOS
# section of the README). Used by both `make bundle` and the release workflow so
# the two can't drift apart.
#
# Usage: macos-bundle.sh --binary <wifitui-scanner> --dest <dir> [--identity <id>]
#
#   --identity  signing identity; defaults to the first Developer ID / Apple
#               Development identity in the keychain, falling back to ad-hoc.
set -euo pipefail

binary=""
dest=""
identity="${MACOS_SIGN_IDENTITY:-}"

while [ $# -gt 0 ]; do
	case "$1" in
		--binary) binary="$2"; shift 2 ;;
		--dest) dest="$2"; shift 2 ;;
		--identity) identity="$2"; shift 2 ;;
		*) echo "unknown argument: $1" >&2; exit 2 ;;
	esac
done

if [ -z "$binary" ] || [ -z "$dest" ]; then
	echo "usage: $0 --binary <wifitui-scanner> --dest <dir> [--identity <id>]" >&2
	exit 2
fi
if [ ! -x "$binary" ]; then
	echo "no scanner binary at $binary" >&2
	exit 1
fi

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
app="$dest/Wifitui Scanner.app"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$here/macos/Scanner-Info.plist" "$app/Contents/Info.plist"
cp "$binary" "$app/Contents/MacOS/wifitui-scanner"

# Pick an identity if one wasn't forced. A real identity keys the Location
# Services grant to the bundle id + team, so it survives upgrades; an ad-hoc
# signature keys it to the binary's hash, so every new build asks again.
if [ -z "$identity" ]; then
	identity="$(security find-identity -v -p codesigning 2>/dev/null \
		| grep -oE '"(Developer ID Application[^"]*)"' | head -1 | tr -d '"' || true)"
fi
if [ -z "$identity" ]; then
	identity="$(security find-identity -v -p codesigning 2>/dev/null \
		| grep -oE '"(Apple Develop(er|ment)[^"]*)"' | head -1 | tr -d '"' || true)"
fi
[ -z "$identity" ] && identity="-"

# The entitlement is not optional: under the hardened runtime CoreLocation is
# denied without it, silently, and the permission prompt never appears.
codesign --force --options runtime \
	--entitlements "$here/macos/Scanner.entitlements" \
	-s "$identity" "$app" >/dev/null

if [ "$identity" = "-" ]; then
	echo "built $app (ad-hoc signed: macOS will ask for permission again after each upgrade)"
else
	echo "built $app (signed as $identity)"
fi
