#!/bin/sh
# Lance cargo dans wp-maint/src-tauri. Les arguments sont passés tels quels
# (`sh scripts/cargo.sh test`).
#
# Sur un Mac où Xcode est cassé, xcrun échoue et l'éditeur de liens Rust ne
# trouve plus le SDK. On se rabat alors sur les Command Line Tools.
set -e
if [ "$(uname)" = "Darwin" ] && ! xcrun --sdk macosx --show-sdk-path >/dev/null 2>&1 \
  && [ -d /Library/Developer/CommandLineTools ]; then
  export DEVELOPER_DIR=/Library/Developer/CommandLineTools
fi
cd "$(dirname "$0")/../wp-maint/src-tauri"
exec cargo "$@"
