#!/bin/sh
# Installs the published GraphHelm program for this user, after checking its SHA-256.
#
#   curl -fsSL https://raw.githubusercontent.com/stabem/GraphHelm/main/install/get.sh | sh
#
# Variables: GRAPHHELM_VERSION (a release tag; default: the latest release), GRAPHHELM_BASE_URL,
# GRAPHHELM_INSTALL_DIR, GRAPHHELM_NO_MODIFY_PATH=1, GRAPHHELM_DOWNLOAD_TIMEOUT (seconds).
# Everything is inside functions and the last line starts them, so a cut download runs nothing.

say() { printf '%s\n' "$*"; }
die() { printf 'GraphHelm was not installed: %s\n' "$*" >&2; exit 1; }

# https, or plain http to this machine only.
allowed() {
  case $1 in
    https://*) return 0 ;;
    http://*)
      host=${1#http://}
      case ${host%%/*} in
        *@*) return 1 ;;
        127.0.0.1 | 127.0.0.1:* | localhost | localhost:*) return 0 ;;
      esac ;;
  esac
  return 1
}

# fetch URL FILE: redirects may only lead to https, and every download has a deadline.
fetch() {
  if command -v curl >/dev/null 2>&1; then
    protocols='=https'
    case $1 in http://*) protocols='=http,https' ;; esac
    curl -fsSL --proto "$protocols" --proto-redir '=https' --connect-timeout 20 \
      --max-time "$seconds" -o "$2" "$1" 2>"$work/error" && return 0
  else
    # wget cannot limit redirects to https itself, so each one is followed here.
    url=$1
    hops=0
    while [ "$hops" -le 5 ]; do
      $bounded wget -S --tries=1 --timeout="$seconds" --max-redirect=0 -O "$2" "$url" \
        2>"$work/error" && return 0
      url=$(sed -n 's/^ *[Ll]ocation: *\([^ ]*\).*/\1/p' "$work/error" | tail -n 1 | tr -d '\r')
      case $url in https://*) ;; *) break ;; esac
      hops=$((hops + 1))
    done
  fi
  die "could not download $1 (no network, or no such release is published); you can $source_build"
}

cleanup() {
  if [ -z "$finished" ]; then
    [ -z "$placed" ] || rm -rf "$dir"
    if [ -e "$work/old" ] && ! mv "$work/old" "$dir"; then
      say "Your previous install is in $work/old." >&2
      return
    fi
  fi
  rm -rf "$work"
}

add_line() {
  grep -qF 'added by the GraphHelm installer' "$1" 2>/dev/null && return 0
  printf '\n%s\n' "$line" >>"$1"
}

set_path() {
  first=$(command -v graphhelm || true)
  case ":$PATH:" in
    *":$bin:"*)
      [ "$first" = "$launcher" ] ||
        say "Another graphhelm comes earlier on PATH and is the one that runs: $first"
      return 0 ;;
  esac
  line='case ":$PATH:" in *":$HOME/.local/bin:"*) ;; *) export PATH="$HOME/.local/bin:$PATH" ;; esac # added by the GraphHelm installer'
  if [ "${GRAPHHELM_NO_MODIFY_PATH:-}" != 1 ]; then
    login=$HOME/.profile
    [ ! -f "$HOME/.bash_profile" ] || login=$HOME/.bash_profile
    case ${SHELL:-/bin/sh} in
      */bash) add_line "$HOME/.bashrc" && add_line "$login" && added=1 ;;
      */zsh) add_line "${ZDOTDIR:-$HOME}/.zshrc" && added=1 ;;
      */sh | */dash) add_line "$HOME/.profile" && added=1 ;;
    esac
    if [ -n "${added:-}" ]; then
      [ -z "$first" ] || say "This terminal still runs $first; a new one runs $launcher."
      say "Open a new terminal to use graphhelm."
      return 0
    fi
  fi
  [ -z "$first" ] || say "graphhelm still runs $first."
  say "Add this line to your shell profile: export PATH=\"$bin:\$PATH\""
}

main() {
  set -eu
  source_build='build from source: https://github.com/stabem/GraphHelm/blob/main/docs/install/GETTING_STARTED.md'
  supported="a ready program exists for Windows x86_64 and Ubuntu 24.04-compatible Linux x86_64; elsewhere, $source_build"
  { [ "$(uname -s)" = Linux ] && [ "$(uname -m)" = x86_64 ]; } || die "nothing was changed: $supported"

  dir=${GRAPHHELM_INSTALL_DIR:-$HOME/.local/share/graphhelm}
  dir=${dir%/}
  case $dir in /?*) ;; *) die "GRAPHHELM_INSTALL_DIR must be a full path to a folder." ;; esac
  bin=$HOME/.local/bin
  launcher=$bin/graphhelm
  if [ -e "$dir" ] && [ ! -f "$dir/.graphhelm-install" ] && [ -n "$(ls -A "$dir")" ]; then
    die "$dir holds files this installer did not put there."
  fi
  if [ -e "$launcher" ] && ! grep -qF 'written by the GraphHelm installer' "$launcher" 2>/dev/null; then
    die "$launcher exists and this installer did not write it; move it away first."
  fi

  version=${GRAPHHELM_VERSION:-latest}
  case $version in
    *[!A-Za-z0-9._-]*) die "GRAPHHELM_VERSION is not a release tag." ;;
    latest) release=latest/download ;;
    v*) release=download/$version ;;
    *) release=download/v$version ;;
  esac
  base=${GRAPHHELM_BASE_URL:-https://github.com/stabem/GraphHelm/releases}
  base=${base%/}
  allowed "$base" || die "the download address must use https."
  seconds=${GRAPHHELM_DOWNLOAD_TIMEOUT:-600}
  bounded=
  checked=
  if command -v timeout >/dev/null 2>&1; then
    bounded="timeout $seconds"
    checked="timeout 30"
  fi
  stem=graphhelm-ubuntu-24.04-x86_64
  name=$stem.tar.gz

  mkdir -p "$(dirname "$dir")"
  # An interrupted run leaves its work folder behind. Its `old` may be the only copy of an
  # install, so it stays while there is none.
  for left in "$(dirname "$dir")"/.graphhelm-get.[A-Za-z0-9][A-Za-z0-9][A-Za-z0-9][A-Za-z0-9][A-Za-z0-9][A-Za-z0-9]; do
    [ -d "$left" ] && [ ! -L "$left" ] || continue
    [ ! -e "$left/old" ] || [ -e "$dir" ] || continue
    rm -rf "$left" || say "Temporary files were left in $left."
  done
  work=$(mktemp -d "$(dirname "$dir")/.graphhelm-get.XXXXXX")
  finished=
  placed=
  trap cleanup EXIT
  trap 'exit 1' HUP INT TERM

  fetch "$base/$release/$name" "$work/$name"
  fetch "$base/$release/SHA256SUMS.txt" "$work/sums"
  expected=$(awk -v name="$name" '{ file = $2; sub(/\r$/, "", file); sub(/^\*/, "", file)
    if (file == name) print tolower($1) }' "$work/sums")
  [ "${#expected}" -eq 64 ] || die "SHA256SUMS.txt does not have exactly one hash for $name."
  actual=$(sha256sum "$work/$name" | awk '{ print tolower($1) }')
  [ "$actual" = "$expected" ] || die "the SHA-256 of $name does not match SHA256SUMS.txt."

  tar -tzf "$work/$name" >"$work/names" || die "$name is not a readable archive."
  awk -v stem="$stem" '!($0 == stem || index($0, stem "/") == 1) || /(^|\/)\.\.(\/|$)/ { bad = 1 }
    END { exit bad }' "$work/names" || die "$name holds a path outside its own folder."
  if tar -tvzf "$work/$name" | grep -q '^[lh]'; then
    die "$name holds a link, which could lead outside its own folder."
  fi
  mkdir "$work/new"
  tar -xzf "$work/$name" -C "$work/new" || die "$name could not be unpacked."
  new=$work/new/$stem
  chmod +x "$new/graphhelm"
  $checked "$new/graphhelm" --version >/dev/null 2>&1 ||
    die "the downloaded program does not run on this system; $supported"
  : >"$new/.graphhelm-install"

  [ ! -e "$dir" ] || mv "$dir" "$work/old"
  mv "$new" "$dir"
  placed=1
  mkdir -p "$bin"
  quoted=$(printf '%s' "$dir" | sed "s/'/'\\\\''/g")
  printf "#!/bin/sh\n# written by the GraphHelm installer\nexec '%s/graphhelm' \"\$@\"\n" "$quoted" >"$work/launcher"
  chmod 755 "$work/launcher"
  mv -f "$work/launcher" "$launcher"
  installed=$($checked "$launcher" --version) || die "the installed program does not start."
  finished=1

  say "Installed in $dir"
  say "$installed"
  set_path || say "PATH was not changed; add $bin to it yourself."
}

main "$@"
