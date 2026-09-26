#!/bin/sh
# Install the whagons CLI on macOS or Linux:
#
#   curl -fsSL https://docs.staging.whagons.com/install.sh | sh
#
# Options (environment variables):
#   WHAGONS_VERSION      version to install (default: latest)
#   WHAGONS_INSTALL_DIR  target directory (default: ~/.local/bin)
#   WHAGONS_NPM_REGISTRY registry mirror (default: https://registry.npmjs.org)
#
# The binary comes from the whagons-cli-<os>-<arch> npm package and is checked
# against the registry's sha512 integrity hash before it is installed.
set -eu

VERSION="${WHAGONS_VERSION:-latest}"
INSTALL_DIR="${WHAGONS_INSTALL_DIR:-$HOME/.local/bin}"
REGISTRY="${WHAGONS_NPM_REGISTRY:-https://registry.npmjs.org}"

say() { printf '%s\n' "$*" >&2; }
fail() { say "whagons install: $*"; exit 1; }

case "$(uname -s)" in
  Linux) os=linux ;;
  Darwin) os=darwin ;;
  *) fail "unsupported OS $(uname -s); on Windows run: irm https://docs.staging.whagons.com/install.ps1 | iex" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x64 ;;
  arm64 | aarch64) arch=arm64 ;;
  *) fail "unsupported CPU $(uname -m)" ;;
esac
# Rosetta: prefer the native arm64 build on Apple silicon.
if [ "$os" = darwin ] && [ "$arch" = x64 ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
  arch=arm64
fi
pkg="whagons-cli-$os-$arch"

fetch() {
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 3 "$1"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO- "$1"
  else
    fail "curl or wget is required"
  fi
}

if [ "$VERSION" = latest ]; then
  VERSION=$(fetch "$REGISTRY/whagons/latest" | grep -o '"version":"[^"]*"' | head -1 | cut -d'"' -f4)
  [ -n "$VERSION" ] || fail "could not find the latest version"
fi

meta=$(fetch "$REGISTRY/$pkg/$VERSION") || fail "$pkg@$VERSION not found"
tarball=$(printf '%s' "$meta" | grep -o '"tarball":"[^"]*"' | head -1 | cut -d'"' -f4)
integrity=$(printf '%s' "$meta" | grep -o '"integrity":"sha512-[^"]*"' | head -1 | cut -d'"' -f4 | sed 's/^sha512-//')
[ -n "$tarball" ] || fail "no download for $pkg@$VERSION"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM
say "Downloading whagons $VERSION for $os-$arch…"
fetch "$tarball" >"$tmp/pkg.tgz" || fail "download failed"

if [ -n "$integrity" ]; then
  if command -v openssl >/dev/null 2>&1; then
    actual=$(openssl dgst -sha512 -binary "$tmp/pkg.tgz" | openssl base64 -A)
  elif command -v sha512sum >/dev/null 2>&1 && command -v base64 >/dev/null 2>&1 && command -v xxd >/dev/null 2>&1; then
    actual=$(sha512sum "$tmp/pkg.tgz" | cut -d' ' -f1 | xxd -r -p | base64 | tr -d '\n')
  else
    actual=""
    say "warning: openssl not found; skipping the integrity check"
  fi
  if [ -n "$actual" ] && [ "$actual" != "$integrity" ]; then
    fail "integrity check failed for $pkg@$VERSION"
  fi
fi

tar -xzf "$tmp/pkg.tgz" -C "$tmp"
mkdir -p "$INSTALL_DIR"
cp "$tmp/package/bin/whagons" "$INSTALL_DIR/whagons.tmp"
chmod 0755 "$INSTALL_DIR/whagons.tmp"
mv -f "$INSTALL_DIR/whagons.tmp" "$INSTALL_DIR/whagons"
# macOS quarantine flag would block an unsigned download.
if [ "$os" = darwin ] && command -v xattr >/dev/null 2>&1; then
  xattr -d com.apple.quarantine "$INSTALL_DIR/whagons" 2>/dev/null || true
fi

say "Installed whagons $VERSION to $INSTALL_DIR/whagons"
case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *)
    say ""
    say "$INSTALL_DIR is not on your PATH. Add it:"
    say "  echo 'export PATH=\"$INSTALL_DIR:\$PATH\"' >> ~/.profile && export PATH=\"$INSTALL_DIR:\$PATH\""
    ;;
esac
say ""
say "Next: whagons auth login"
