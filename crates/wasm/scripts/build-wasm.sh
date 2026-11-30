#!/usr/bin/env bash
# wasm のビルド、wasm-bindgen によるバインディング生成、wasm-opt の最適化をまとめて実行する。
# CI と Release の wasm のビルド手順はこのスクリプトに集約する。
set -euo pipefail

usage() {
  echo "Usage: $0 [-h|--help] [web|node|all] (default: all)"
}

case "${1:-}" in
  -h|--help)
    usage
    exit 0
    ;;
esac

if [[ $# -gt 1 ]]; then
  usage >&2
  exit 2
fi

case "${1:-all}" in
  web)
    targets=(web)
    ;;
  node)
    targets=(node)
    ;;
  all)
    targets=(node web)
    ;;
  *)
    usage >&2
    exit 2
    ;;
esac

repository_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$repository_root"

# ビルドには時間がかかるため、依存不足は先に検出する
for command_name in cargo wasm-bindgen wasm-opt; do
  if ! command -v "$command_name" >/dev/null 2>&1; then
    echo "$command_name not found. See crates/wasm/README.md for setup." >&2
    exit 1
  fi
done

wasm_path="target/wasm32-unknown-unknown/release-wasm/mp4_wasm.wasm"

echo "Building wasm..."
# サイズを優先する release-wasm プロファイルを使い、Cargo.lock は更新しない
cargo build --locked --profile release-wasm --package wasm --target wasm32-unknown-unknown

# プロファイル名や lib 名を変えたときに、生成先のずれを早く検出する
if [[ ! -f "$wasm_path" ]]; then
  echo "wasm artifact not found: $wasm_path" >&2
  exit 1
fi

for target in "${targets[@]}"; do
  case "$target" in
    web)
      wasm_bindgen_target="web"
      ;;
    node)
      # wasm-bindgen のターゲット名は node ではなく nodejs
      wasm_bindgen_target="nodejs"
      ;;
    *)
      # 外側の case で絞っているが、ターゲット追加時の取りこぼしを防ぐ
      echo "unsupported target: $target" >&2
      exit 2
      ;;
  esac

  out_dir="crates/wasm/pkg/$target"
  mkdir -p "$out_dir"

  echo "Generating $target bindings..."
  wasm-bindgen --target "$wasm_bindgen_target" --out-dir "$out_dir" "$wasm_path"

  echo "Optimizing $target bindings..."
  # cargo のプロファイルで strip すると target_features が消え、wasm-bindgen が
  # 有効な wasm 機能を検出できなくなる。strip は wasm-bindgen の後段で行う。
  # --enable-bulk-memory は core のビルドが bulk memory 命令を使うため必要。
  wasm-opt -Oz --strip-debug --enable-bulk-memory \
    -o "$out_dir/mp4_wasm_bg.wasm" \
    "$out_dir/mp4_wasm_bg.wasm"
done
