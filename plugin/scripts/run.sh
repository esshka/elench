#!/bin/sh
# Usage: run.sh elench-mcp|elench [arguments], or run.sh hook
# The first use downloads the programs of this plugin version. Stdout is for the MCP protocol only.
# A hook downloads nothing, and its exit code is always 0: a different code can stop the agent.
set -u
program=$1
shift
is_hook=
if [ "$program" = hook ]; then
  is_hook=1
  program=elench
fi
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' "$root/.claude-plugin/plugin.json")
home=${XDG_DATA_HOME:-$HOME/.local/share}/elench
base=${ELENCH_DOWNLOAD_URL:-https://github.com/esshka/elench/releases/download}

download() {
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) target=macos-arm64 ;;
    Darwin-x86_64) target=macos-x86_64 ;;
    Linux-aarch64 | Linux-arm64) target=linux-arm64 ;;
    Linux-x86_64) target=linux-x86_64 ;;
    *) return 1 ;;
  esac
  echo "elench: downloading version $version for $target" >&2
  mkdir -p "$home" && new=$(mktemp -d "$home/new.XXXXXX") || return 1
  trap 'rm -rf "$new"' EXIT
  trap 'exit 1' HUP INT TERM
  curl -fsSL --connect-timeout 10 --retry 2 "$base/v$version/elench-$target.tar.gz" |
    tar -xzf - -C "$new" >&2 || return 1
  # A program for a different C library does not start.
  "$new/elench-mcp" --help >/dev/null 2>&1 && [ -x "$new/elench" ] || return 1
  # Two sessions can do this at the same time: each rename is atomic.
  mkdir -p "$home/$version" && mv -f "$new/elench" "$new/elench-mcp" "$home/$version/"
}

# One memory for each project: a session in a subfolder uses the root of its repository.
# A repository in the home folder is not a project.
cd "${CLAUDE_PROJECT_DIR:-.}" || exit 1
dir=$(pwd)
while [ "$dir" != / ] && [ "$dir" != "$HOME" ]; do
  if [ -e "$dir/.git" ]; then
    cd "$dir" || exit 1
    break
  fi
  dir=$(dirname "$dir")
done

# The memory can have private data, so git must ignore it.
if [ "$program" = elench-mcp ] && [ ! -e .elench ]; then
  mkdir .elench && echo '*' >.elench/.gitignore
fi

if [ -n "$is_hook" ]; then
  [ -x "$home/$version/$program" ] && program=$home/$version/$program
  command -v "$program" >/dev/null && "$program" hook --store .elench/local.redb
  exit 0
fi

if [ -x "$home/$version/$program" ] || (download); then
  exec "$home/$version/$program" "$@"
fi
if command -v "$program" >/dev/null; then
  exec "$program" "$@"
fi
echo "elench: cannot download $program $version for this computer. Install it with:" >&2
echo "  cargo install --locked elench-cli elench-mcp --version $version" >&2
exit 1
