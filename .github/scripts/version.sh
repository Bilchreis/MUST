#!/usr/bin/env bash
# Prints the workspace version of the Cargo.toml in the current folder.
set -euo pipefail
version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\([^"]*\)".*/\1/p' Cargo.toml)
if [ -z "$version" ]; then
  echo "no version in [workspace.package] of Cargo.toml" >&2
  exit 1
fi
echo "$version"
