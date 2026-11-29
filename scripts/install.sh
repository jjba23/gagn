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
Usage: scripts/install.sh [--prefix DIR] [--destdir DIR] [--no-build]

  --prefix DIR   install prefix (default: /usr/local)
  --destdir DIR  staging root, as used by package recipes (or $DESTDIR)
  --no-build     install the target/release/gagn already built
EOF
}

prefix=/usr/local
destdir=${DESTDIR:-}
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

if [[ -n "$destdir" ]]; then
  root=$destdir${prefix}
else
  root=$prefix
fi

install -d "$root/bin" "$root/share/guile/site/3.0"
install -Dm755 "$source_root/target/release/gagn" "$root/bin/gagn"
# The settings language and the theme are two modules of one directory, so the
# whole directory is staged: an install that staged one and not the other
# would draw its cards with the built-in everything.
cp -R "$source_root/scheme/gagn" "$root/share/guile/site/3.0/gagn"
install -Dm644 "$source_root/README.org" \
  "$root/share/doc/gagn/README.org"
# The banner keeps its path, because the README names it relatively.
install -Dm644 "$source_root/docs/gagn-banner.svg" \
  "$root/share/doc/gagn/docs/gagn-banner.svg"
install -Dm644 "$source_root/docs/widgets.org" \
  "$root/share/doc/gagn/widgets.org"
install -Dm644 "$source_root/NEWS.org" \
  "$root/share/doc/gagn/NEWS.org"
install -Dm644 "$source_root/LICENSE" \
  "$root/share/licenses/gagn/LICENSE"

printf 'installed gagn to %s/bin/gagn\n' "$root"
printf 'installed (gagn config) and (gagn theme) to %s\n' \
  "$root/share/guile/site/3.0/gagn"
