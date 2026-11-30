#!/bin/bash
# bash profiles/build-index-bench.sh EMPTY_DIR [optimized library.rs]
set -eu
root=$(git rev-parse --show-toplevel)
cd "$root"
d=$1
mkdir "$d"
git archive 609f10b src-tauri/{Cargo.toml,Cargo.lock,src,build.rs,tauri.conf.json,vendor,icons,capabilities} | tar -x -C "$d"
ln -s "$root/plugins" "$d/plugins"
mkdir "$d/dist"; cp dist/index.html "$d/dist/"
lib=$d/src-tauri/src
if [[ $# -eq 2 ]]; then cp "$2" "$lib/library.rs"; fi
shasum -a 256 "$lib/library.rs" > "$d/library.sha256"
# Only the disposable source snapshot is instrumented. Keep identical wrappers.
python3 - "$lib" "$root/profiles/index-bench.rs" <<'PY'
import sys,pathlib
lib=pathlib.Path(sys.argv[1]); p=lib/'library.rs'; s=p.read_text()
for fn in ['init_schema','index_directory_async']:
    old=f'\nfn {fn}('; assert s.count(old)==1; s=s.replace(old,f'\npub(crate) fn {fn}(')
p.write_text(s); p=lib/'lib.rs'; s=p.read_text(); marker='#[cfg_attr(mobile, tauri::mobile_entry_point)]'; assert s.count(marker)==1
p.write_text(s.replace(marker,pathlib.Path(sys.argv[2]).read_text()+'\n#[cfg(any())]\n'+marker))
PY
export TAURI_CONFIG='{"identifier":"local.benchmark.index609f10b","app":{"windows":[]}}'
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/src-tauri/target}"
cargo build --locked --release --features tracy --manifest-path "$d/src-tauri/Cargo.toml"
cp "$CARGO_TARGET_DIR/release/player" "$d/bench"
