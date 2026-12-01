#!/usr/bin/env bash
# gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
#
# SPDX-License-Identifier: MIT
#
# Install the program and the part it loads at run time: the (gagn config)
# settings language, the (gagn theme) module and the documentation.  The Rust
# library is built by the host from source.
set -euo pipefail
unset CDPATH

cd "$(dirname "${BASH_SOURCE[0]}")/.."
source_root=$PWD

usage() {
  cat <<'EOF'
Usage: scripts/install.sh [--prefix DIR] [--destdir DIR] [--binary PATH]
                          [--no-build]

  --prefix DIR   install prefix (default: /usr/local)
  --destdir DIR  staging root, as used by package recipes (or $DESTDIR)
  --binary PATH  install this gagn instead of building one
  --no-build     install the target/release/gagn already built
EOF
}

prefix=/usr/local
destdir=${DESTDIR:-}
binary=
build=1

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix)
      [[ $# -ge 2 ]] || { usage >&2; exit 2; }
      prefix=$2
      shift 2
      ;;
    --prefix=*)
      prefix=${1#--prefix=}
      shift
      ;;
    --destdir)
      [[ $# -ge 2 ]] || { usage >&2; exit 2; }
      destdir=$2
      shift 2
      ;;
    --destdir=*)
      destdir=${1#--destdir=}
      shift
      ;;
    --binary)
      [[ $# -ge 2 ]] || { usage >&2; exit 2; }
      binary=$2
      build=0
      shift 2
      ;;
    --binary=*)
      binary=${1#--binary=}
      build=0
      shift
      ;;
    --no-build)
      build=0
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'install: unknown option %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ $build -eq 1 ]]; then
  cargo build --locked --release --bins --lib
fi

if [[ -n "$binary" ]]; then
  [[ $binary = /* ]] || binary=$source_root/$binary
else
  binary=$source_root/target/release/gagn
fi

[[ -x "$binary" ]] || {
  printf 'install: %s is missing; run without --no-build first\n' "$binary" >&2
  exit 1
}

if [[ -n "$destdir" ]]; then
  root=$destdir${prefix}
else
  root=$prefix
fi

install -d "$root/bin" "$root/share/guile/site/3.0"
install -Dm755 "$binary" "$root/bin/gagn"
# The settings language and the theme are two modules of one directory, so the
# whole directory is staged: an install that staged one and not the other
# would draw its cards with the built-in everything.
cp -R "$source_root/scheme/gagn" "$root/share/guile/site/3.0/gagn"
install -Dm644 "$source_root/README.org" \
  "$root/share/doc/gagn/README.org"
# The banner and the desktop screenshot keep their paths, because the README
# names them relatively.
install -Dm644 "$source_root/docs/gagn-banner.svg" \
  "$root/share/doc/gagn/docs/gagn-banner.svg"
install -Dm644 "$source_root/docs/desktop.png" \
  "$root/share/doc/gagn/docs/desktop.png"
install -Dm644 "$source_root/docs/demo.gif" \
  "$root/share/doc/gagn/docs/demo.gif"
install -Dm644 "$source_root/docs/widgets.org" \
  "$root/share/doc/gagn/widgets.org"
install -Dm644 "$source_root/NEWS.org" \
  "$root/share/doc/gagn/NEWS.org"
install -Dm644 "$source_root/LICENSE" \
  "$root/share/licenses/gagn/LICENSE"

printf 'installed gagn to %s/bin/gagn\n' "$root"
printf 'installed (gagn config) and (gagn theme) to %s\n' \
  "$root/share/guile/site/3.0/gagn"
