#!/usr/bin/env sh
# Install the prebuilt Whagons CLI & MCP server (whagons-mcp) for macOS or Linux.
# Verifies the SHA-256 digest against the release's SHA256SUMS.txt before installing.
set -eu

REPO="${WHAGONS_MCP_REPO:-Whagons-International/whagons-cli}"
TAG="${WHAGONS_MCP_TAG:-whagons-mcp-v0.1.0}"
INSTALL_DIR="${WHAGONS_MCP_INSTALL_DIR:-$HOME/.local/bin}"

os="$(uname -s)"
arch="$(uname -m)"

case "$os" in
  Darwin) os_part="darwin" ;;
  Linux)  os_part="linux" ;;
  *) echo "Unsupported OS: $os" >&2; exit 1 ;;
esac

case "$arch" in
  x86_64|amd64)  arch_part="x86_64" ;;
  arm64|aarch64) arch_part="arm64" ;;
  *) echo "Unsupported architecture: $arch" >&2; exit 1 ;;
esac

asset="whagons-mcp-${os_part}-${arch_part}.tar.gz"
base_url="https://github.com/${REPO}/releases/download/${TAG}"

tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT

echo "Downloading ${asset} (${TAG})..."
curl -fsSL "${base_url}/${asset}" -o "${tmp_dir}/${asset}"
curl -fsSL "${base_url}/SHA256SUMS.txt" -o "${tmp_dir}/SHA256SUMS.txt"

expected="$(awk -v f="$asset" '$2 == f { print $1 }' "${tmp_dir}/SHA256SUMS.txt")"
if [ -z "$expected" ]; then
  echo "Checksum entry for ${asset} not found in SHA256SUMS.txt" >&2
  exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "${tmp_dir}/${asset}" | awk '{ print $1 }')"
elif command -v shasum >/dev/null 2>&1; then
  actual="$(shasum -a 256 "${tmp_dir}/${asset}" | awk '{ print $1 }')"
else
  echo "Neither sha256sum nor shasum found; cannot verify download." >&2
  exit 1
fi

if [ "$expected" != "$actual" ]; then
  echo "Checksum mismatch for ${asset}! Expected ${expected}, got ${actual}." >&2
  exit 1
fi

tar -xzf "${tmp_dir}/${asset}" -C "${tmp_dir}"
mkdir -p "${INSTALL_DIR}"
install -m 0755 "${tmp_dir}/whagons-mcp" "${INSTALL_DIR}/whagons-mcp"

echo "Installed whagons-mcp to ${INSTALL_DIR}/whagons-mcp"
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *) echo "Note: add ${INSTALL_DIR} to your PATH (e.g. export PATH=\"${INSTALL_DIR}:\$PATH\")" ;;
esac
"${INSTALL_DIR}/whagons-mcp" --version
