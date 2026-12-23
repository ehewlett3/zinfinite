#!/bin/sh
# Installs Zinfinite on Linux or macOS, for this user only:
#   curl -fsSL https://raw.githubusercontent.com/ehewlett3/zinfinite/main/install.sh | sh
# Run it again to update. ZINFINITE_BIN is the folder it goes into (~/.local/bin); ZINFINITE_VERSION picks a release,
# such as v0.1.0; ZINFINITE_FROM takes the files from another address or folder.
set -eu

say() { printf '%s\n' "$*"; }
fail() { say "zinfinite: $*" >&2; exit 1; }

main() {
  repo=ehewlett3/zinfinite
  bin="${ZINFINITE_BIN:-$HOME/.local/bin}"
  case "$(uname -s)" in
    Linux) system=unknown-linux-musl ;;
    Darwin) system=apple-darwin ;;
    *) fail "this installer is for Linux and macOS. On Windows use install.ps1; see the README." ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) machine=x86_64 ;;
    arm64 | aarch64) machine=aarch64 ;;
    *) fail "there is no ready-made program for $(uname -m). The README says how to build it." ;;
  esac
  file="zinfinite-$machine-$system.tar.gz"
  if [ -n "${ZINFINITE_FROM:-}" ]; then
    from="$ZINFINITE_FROM"
  elif [ -n "${ZINFINITE_VERSION:-}" ]; then
    from="https://github.com/$repo/releases/download/$ZINFINITE_VERSION"
  else
    from="https://github.com/$repo/releases/latest/download"
  fi

  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  say "Fetching $file"
  get "$from/$file" "$tmp/$file"
  get "$from/SHA256SUMS" "$tmp/SHA256SUMS"
  want="$(awk -v f="$file" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")"
  if command -v sha256sum > /dev/null; then
    have="$(sha256sum "$tmp/$file")"
  else
    have="$(shasum -a 256 "$tmp/$file")"
  fi
  [ -n "$want" ] && [ "$want" = "${have%% *}" ] || fail "the download is damaged (its checksum is wrong). Try again."

  tar -xzf "$tmp/$file" -C "$tmp"
  mkdir -p "$bin"
  # Moved into place, so that a game being played is not disturbed.
  cp "$tmp/zinfinite/zinfinite" "$bin/.zinfinite.new"
  chmod 755 "$bin/.zinfinite.new"
  mv -f "$bin/.zinfinite.new" "$bin/zinfinite"
  "$bin/zinfinite" --version > /dev/null || fail "it was installed in $bin, but does not run on this system."
  say "Installed in $bin."
  case ":$PATH:" in
    *":$bin:"*) say "Type zinfinite to play." ;;
    *)
      say "Type $bin/zinfinite to play."
      say "For plain \"zinfinite\", add this line to ~/.profile (~/.zprofile on a Mac) and open a new terminal:"
      say "  export PATH=\"$bin:\$PATH\""
      ;;
  esac
}
get() {
  case "$1" in
    http*)
      if command -v curl > /dev/null; then
        curl -fsSL --retry 3 -o "$2" "$1" || fail "could not fetch $1"
      elif command -v wget > /dev/null; then
        wget -qO "$2" "$1" || fail "could not fetch $1"
      else
        fail "this needs curl or wget."
      fi
      ;;
    *) cp "$1" "$2" || fail "could not read $1" ;;
  esac
}

# Called on the last line, so that half a download does nothing.
main
