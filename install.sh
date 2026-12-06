#!/bin/sh
# Installs the `octet` command on Linux and macOS.
#
# It downloads the newest release of Octet to a temporary folder, lets that
# program set itself up (`octet install --add-to-path`: everything goes into
# ~/.octet, nothing needs sudo) and removes the download again.
#
#   OCTET_VERSION=v1.0.0   install that release instead of the newest one
#   OCTET_TOKEN=...        optional GitHub token (only needed if you hit
#                          GitHub API rate limits; GH_TOKEN is also accepted)
#   OCTET_INSTALL_DRY_RUN=1  only say what would be done
set -eu

REPO="AceRifle/octet"
API="https://api.github.com/repos/$REPO"

say() { printf '%s\n' "$*"; }
fail() {
    printf 'install: %s\n' "$*" >&2
    exit 1
}

os="$(uname -s 2>/dev/null || echo unknown)"
arch="$(uname -m 2>/dev/null || echo unknown)"
case "$os" in
    Linux)
        case "$arch" in
            x86_64 | amd64) ASSET="octet-x86_64-unknown-linux-gnu" ;;
            aarch64 | arm64) ASSET="octet-aarch64-unknown-linux-gnu" ;;
            *) fail "Octet is built for 64-bit x86_64 and ARM64 Linux computers; this one is $arch." ;;
        esac
        ;;
    Darwin)
        case "$arch" in
            arm64 | aarch64) ASSET="octet-aarch64-apple-darwin" ;;
            x86_64) ASSET="octet-x86_64-apple-darwin" ;;
            *) fail "Octet is built for Apple Silicon (arm64) and Intel (x86_64) Macs; this one is $arch." ;;
        esac
        ;;
    *)
        fail "this script installs Octet on Linux and macOS only (this is $os). On Windows use install.ps1, or the desktop app."
        ;;
esac

TOKEN="${OCTET_TOKEN:-${GH_TOKEN:-}}"
VERSION="${OCTET_VERSION:-}"
if [ -n "$VERSION" ]; then
    case "$VERSION" in
        v*) ;;
        *) VERSION="v$VERSION" ;;
    esac
    release_url="$API/releases/tags/$VERSION"
    wanted="release $VERSION"
else
    release_url="$API/releases/latest"
    wanted="the newest release"
fi

if command -v curl >/dev/null 2>&1; then
    tool=curl
elif command -v wget >/dev/null 2>&1; then
    tool=wget
else
    fail "this needs curl or wget, and neither is installed."
fi

if [ "${OCTET_INSTALL_DRY_RUN:-}" = "1" ]; then
    say "Would look up $wanted of $REPO at $release_url (with $tool)"
    if [ -n "$TOKEN" ]; then say "Would send your access token with the requests"; fi
    say "Would download $ASSET to a temporary folder and run: $ASSET install --add-to-path"
    say "Nothing was downloaded or changed."
    exit 0
fi

tmp="$(mktemp -d 2>/dev/null || mktemp -d -t octet-install)"
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' INT TERM HUP

# The token is handed over in a file only this user can read, never on a
# command line (where other programs could see it), and is never printed.
umask 077
if [ -n "$TOKEN" ]; then
    printf 'Authorization: Bearer %s\n' "$TOKEN" >"$tmp/auth"
    printf 'header = Authorization: Bearer %s\n' "$TOKEN" >"$tmp/wgetrc"
fi

# fetch <url> <accept> <file>: download, and leave the answer's number
# (200, 404, ...) in $status.
fetch() {
    status=000
    if [ "$tool" = curl ]; then
        if [ -n "$TOKEN" ]; then
            status="$(curl -sSL -o "$3" -w '%{http_code}' -H "Accept: $2" -H "X-GitHub-Api-Version: 2022-11-28" -H @"$tmp/auth" "$1")" || status=000
        else
            status="$(curl -sSL -o "$3" -w '%{http_code}' -H "Accept: $2" -H "X-GitHub-Api-Version: 2022-11-28" "$1")" || status=000
        fi
    else
        if [ -n "$TOKEN" ]; then
            WGETRC="$tmp/wgetrc" wget -q -S -O "$3" --header="Accept: $2" "$1" 2>"$tmp/answer" || true
        else
            wget -q -S -O "$3" --header="Accept: $2" "$1" 2>"$tmp/answer" || true
        fi
        status="$(awk '$1 ~ /^HTTP\// { code = $2 } END { print code ? code : "000" }' "$tmp/answer")"
    fi
}

explain() {
    case "$status" in
        404)
            fail "$1 (answer 404). Check that ${VERSION:+release $VERSION exists in }$REPO."
            ;;
        401 | 403)
            if [ -z "$TOKEN" ]; then
                fail "$1 (answer $status). GitHub rate-limited the request; try again shortly or set OCTET_TOKEN."
            fi
            fail "$1 (answer $status). Check that your GitHub token is valid."
            ;;
        000) fail "$1: no answer from GitHub. Check the internet connection and try again." ;;
        *) fail "$1 (answer $status)." ;;
    esac
}

say "Looking up $wanted of Octet..."
fetch "$release_url" "application/vnd.github+json" "$tmp/release.json"
[ "$status" = 200 ] || explain "Could not find $wanted"

# Each file of a release is described as {"url": ..., "name": ..., ...}.
# Put every `{` on a line of its own and take the address from the line
# that names the file wanted.
asset_url="$(tr -d '\r\n' <"$tmp/release.json" | tr '{' '\n' |
    grep "\"name\": *\"$ASSET\"" |
    sed -n 's/.*"url": *"\([^"]*\/releases\/assets\/[0-9][0-9]*\)".*/\1/p' | head -n 1)"
tag="$(tr -d '\r\n' <"$tmp/release.json" | sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)"
if [ -z "$asset_url" ]; then
    fail "the release ${tag:-found} has no file called $ASSET."
fi

say "Downloading Octet ${tag:-}..."
fetch "$asset_url" "application/octet-stream" "$tmp/$ASSET"
[ "$status" = 200 ] || explain "Could not download $ASSET"
[ -s "$tmp/$ASSET" ] || fail "the download of $ASSET is empty."

chmod +x "$tmp/$ASSET"
"$tmp/$ASSET" install --add-to-path
