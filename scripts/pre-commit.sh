#!/bin/sh
# Le hook pre-commit : vérification TypeScript de wp-maint et tests Rust, en
# parallèle. Les agents de l'usine committent à travers ce hook ; quand il
# refuse un commit, ils corrigent leur travail et recommencent.

logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT

run() {
  name=$1
  shift
  ("$@" >"$logs/$name.log" 2>&1 || touch "$logs/$name.failed") &
}

run typecheck npm run --silent typecheck
run cargo-test npm run --silent test
wait

status=0
for failed in "$logs"/*.failed; do
  [ -e "$failed" ] || continue
  name=$(basename "$failed" .failed)
  echo "✖ $name failed:"
  cat "$logs/$name.log"
  echo
  status=1
done
exit $status
