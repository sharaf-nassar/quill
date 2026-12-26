#!/bin/sh
# Quill installer for Linux (x86_64 or aarch64 AppImage).
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/sharaf-nassar/quill/refs/heads/main/install.sh | sh
#
# Browsers save downloads non-executable, so a raw AppImage download otherwise
# needs a manual `chmod +x` before it runs. This script removes that step: it
# fetches the latest Quill AppImage, marks it executable, installs it to
# ~/Applications/Quill.AppImage, and launches it. On first launch Quill offers
# to add itself to your applications menu (with an icon) and updates in place
# afterward: one click per release, or automatically once enabled in Settings.
set -eu

REPO="sharaf-nassar/quill"
DEST_DIR="${HOME}/Applications"
DEST="${DEST_DIR}/Quill.AppImage"

info() { printf 'quill-install: %s\n' "$1"; }
err() {
  printf 'quill-install: error: %s\n' "$1" >&2
  exit 1
}

# --- preconditions -------------------------------------------------------
[ "$(uname -s)" = "Linux" ] ||
  err "the AppImage is Linux-only (this is $(uname -s)); see the releases page for macOS/Windows."
case "$(uname -m)" in
x86_64) arch=amd64 ;;
aarch64 | arm64) arch=aarch64 ;;
*) err "only x86_64 and aarch64 Linux are built (this is $(uname -m))." ;;
esac
command -v curl >/dev/null 2>&1 || err "curl is required but not installed."

# The AppImage runtime is static (no libfuse2 needed) but mounts through the
# system fusermount helper, which the fuse3 package provides.
as_root() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi; }
if ! command -v fusermount3 >/dev/null 2>&1 && ! command -v fusermount >/dev/null 2>&1; then
  command -v apt-get >/dev/null 2>&1 ||
    err "FUSE is required: install your distribution's fuse3 package, then re-run."
  info "Installing fuse3 (required to run AppImages)..."
  { as_root apt-get update -qq && as_root apt-get install -y fuse3; } ||
    err "could not install fuse3; run 'sudo apt-get install fuse3' and re-run."
fi

# --- resolve the latest AppImage URL ------------------------------------
info "Finding the latest Quill release..."
url="$(
  curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" |
    grep '"browser_download_url"' |
    grep "_linux_${arch}\\.AppImage\"" |
    head -n 1 |
    cut -d '"' -f 4
)"
[ -n "$url" ] || err "could not find a ${arch} Linux AppImage in the latest release."

# --- download atomically and install ------------------------------------
mkdir -p "$DEST_DIR"
tmp="$(mktemp "${DEST_DIR}/.Quill.AppImage.XXXXXX")"
trap 'rm -f "$tmp"' EXIT INT TERM
info "Downloading $(basename "$url")..."
curl -fSL --progress-bar "$url" -o "$tmp"
chmod +x "$tmp"
mv -f "$tmp" "$DEST"
trap - EXIT INT TERM
info "Installed to ${DEST}"

# --- launch so first-run integration can add the menu entry -------------
if [ -n "${DISPLAY:-}" ] || [ -n "${WAYLAND_DISPLAY:-}" ]; then
  info "Launching Quill - accept the prompt to add it to your applications menu."
  if command -v setsid >/dev/null 2>&1; then
    setsid "$DEST" >/dev/null 2>&1 </dev/null &
  else
    nohup "$DEST" >/dev/null 2>&1 </dev/null &
  fi
else
  info "No graphical session detected - run ${DEST} once to finish setup."
fi
