#!/bin/sh
# Installs mapout once per user in ~/.local/bin. Use --local for a single project.
#
#   curl -fsSL https://raw.githubusercontent.com/ITACHI0304/agentic_mapout/main/install.sh | sh
#
# Options (after `sh -s --` when piped):
#   --offline   use the archive and checksum beside this script
#   --local     install only to .mapout/bin in this project
#   --no-init   do not run `mapout init` afterwards
#
# MAPOUT_BASE_URL replaces the release address, for mirrors and tests.

set -eu

BASE_URL="${MAPOUT_BASE_URL:-https://github.com/ITACHI0304/agentic_mapout/releases/latest/download}"
work=""

fail() {
    printf 'mapout: %s\n' "$1" >&2
    exit 1
}

clean_up() {
    if [ -n "$work" ]; then rm -rf "$work"; fi
}

no_build() {
    fail "there is no ready-made build for $1.
With Rust installed you can build it: cargo install --git https://github.com/ITACHI0304/agentic_mapout --root .mapout --locked"
}

find_target() {
    os=$(uname -s)
    arch=$(uname -m)
    case "$arch" in
        x86_64 | amd64) arch=x86_64 ;;
        arm64 | aarch64) arch=aarch64 ;;
        *) no_build "$os $arch" ;;
    esac
    case "$os" in
        Darwin)
            # A shell running under Rosetta reports x86_64 on Apple silicon.
            if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then
                arch=aarch64
            fi
            target="$arch-apple-darwin"
            ;;
        Linux)
            target="$arch-unknown-linux-musl"
            ;;
        MINGW* | MSYS* | CYGWIN*)
            [ "$arch" = x86_64 ] || no_build "Windows $arch"
            target="$arch-pc-windows-msvc"
            exe=".exe"
            ;;
        *) no_build "$os $arch" ;;
    esac
}

download() {
    if [ -n "$offline_dir" ]; then
        asset="$offline_dir/${1##*/}"
        [ -f "$asset" ] || fail "missing offline asset: $asset"
        cp "$asset" "$2" || fail "cannot copy $asset"
        return
    fi
    if command -v curl >/dev/null 2>&1; then
        if [ -n "${MAPOUT_BASE_URL:-}" ]; then
            curl -fsSL -o "$2" "$1"
        else
            curl -fsSL --proto '=https' --proto-redir '=https' -o "$2" "$1"
        fi
    elif command -v wget >/dev/null 2>&1; then
        wget -q -O "$2" "$1"
    else
        fail "curl or wget is needed"
    fi && [ -s "$2" ]
}

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum <"$1"
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 <"$1"
    else
        fail "sha256sum or shasum is needed to check the download"
    fi | cut -d ' ' -f 1
}

check_target() {
    if [ -L "$1" ] || [ -d "$1" ]; then
        fail "$1 is a symbolic link or directory"
    fi
}

main() {
    global=yes
    offline_dir=""
    run_init=yes
    for option in "$@"; do
        case "$option" in
            --help|-h)
                printf '%s\n' 'Usage: sh install.sh [--local | --global] [--no-init] [--offline]' \
                    'Default: install to ~/.local/bin and register with detected agents.' \
                    '--offline  use archive and checksum beside install.sh' \
                    '--local    install in the current project only' \
                    '--no-init  skip agent configuration'
                return 0
                ;;
            --offline) offline_dir=$(CDPATH= cd "$(dirname "$0")" && pwd -P) ;;
            --global) global=yes ;;
            --local) global=no ;;
            --no-init) run_init=no ;;
            *) fail "unknown option: $option (known: --local, --global, --no-init, --offline)" ;;
        esac
    done

    project=$(pwd -P)
    home=$(CDPATH= cd "${HOME:-/nonexistent}" 2>/dev/null && pwd -P || true)
    in_project=yes
    if [ "$project" = "$home" ] || [ "$project" = / ]; then in_project=no; fi

    if [ "$global" = yes ]; then
        [ -n "$home" ] && [ "$home" != / ] || fail "HOME must be a user folder"
        if [ -L "$home/.local" ] || [ -L "$home/.local/bin" ]; then
            fail "refusing to install through a symbolic link"
        fi
        dir="$home/.local/bin"
    else
        [ "$in_project" = yes ] || fail "run this inside a project folder, or use --global"
        if [ -L .mapout ] || [ -L .mapout/bin ]; then
            fail ".mapout is a symbolic link; not writing through it"
        fi
        dir="$project/.mapout/bin"
    fi

    exe=""
    find_target
    check_target "$dir/mapout$exe"
    if [ "$global" = no ]; then check_target .mapout/.gitignore; fi
    archive="mapout-$target.tar.gz"

    trap clean_up EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM HUP

    # The work folder is next to the final place, so the last step is a rename.
    mkdir -p "$dir"
    if [ "$global" = no ] && [ ! -e .mapout/.gitignore ]; then
        printf '*\n' >.mapout/.gitignore
    fi
    work=$(mktemp -d "$dir/.mapout-install.XXXXXX")

    printf 'Preparing %s\n' "$archive"
    download "$BASE_URL/$archive" "$work/$archive" ||
        fail "could not download $BASE_URL/$archive
Check your connection or use --offline with the $target archive and checksum. Nothing was installed."
    download "$BASE_URL/$archive.sha256" "$work/sum" ||
        fail "could not download the checksum. Nothing was installed."

    expected=$(cut -d ' ' -f 1 <"$work/sum" | tr -d '\r\n')
    actual=$(sha256 "$work/$archive")
    [ "${#expected}" -eq 64 ] || fail "the checksum file is damaged. Nothing was installed."
    [ "$expected" = "$actual" ] ||
        fail "the checksum does not match, so the download was thrown away. Nothing was installed."

    # Only the one expected file is taken out of the archive.
    (cd "$work" && tar -xzf "$archive" "mapout$exe") || fail "could not unpack $archive"
    if [ ! -f "$work/mapout$exe" ] || [ -L "$work/mapout$exe" ]; then
        fail "$archive does not hold the mapout program"
    fi
    chmod 755 "$work/mapout$exe"
    check_target "$dir/mapout$exe"
    mv -f "$work/mapout$exe" "$dir/mapout$exe"
    printf 'Installed %s\n' "$dir/mapout$exe"

    if [ "$global" = yes ]; then
        case ":${PATH:-}:" in
            *":$dir:"*) ;;
            *) printf 'Note: %s is not on your PATH. Add it to use the mapout command.\n' "$dir" ;;
        esac
    fi

    "$dir/mapout$exe" --version
    if [ "$run_init" = no ]; then
        return
    fi
    if [ "$global" = yes ]; then
        "$dir/mapout$exe" init --global || fail "installed, but some clients could not be configured. Run $dir/mapout$exe doctor"
        printf 'Try "$HOME/.local/bin/mapout%s" map --limit 400 inside a project.\n' "$exe"
        return
    fi
    "$dir/mapout$exe" init || fail "installed, but mapout init failed"
    printf '%s\n' 'Restart your agent if it is open. Ask it to use Mapout to find the entry points.'
    if [ "$global" = no ]; then
        printf 'Try ./.mapout/bin/mapout%s map --limit 400\n' "$exe"
    fi
}

# The braces are on purpose: a script cut off on the way does nothing.
{ main "$@"; }
