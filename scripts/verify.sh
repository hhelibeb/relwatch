#!/usr/bin/env bash
# 本地提交/发布前统一验证门禁（由 commit skill 与 release skill 共用）
# Usage: bash scripts/verify.sh
set -euo pipefail

cd "$(dirname "$0")/.."

echo "==> [1/7] 前端类型检查与构建 (pnpm run build)"
pnpm run build

echo "==> [2/7] 前端单测 (pnpm test)"
pnpm test

echo "==> [3/7] 前端 Lint (pnpm run lint)"
pnpm run lint

echo "==> [4/7] bindings.ts 同步校验 (scripts/check-bindings.sh)"
bash scripts/check-bindings.sh

echo "==> [5/7] Rust 编译检查 (cargo check --workspace)"
(cd src-tauri && cargo check --workspace)

echo "==> [6/7] Rust 单测 (cargo test --workspace)"
(cd src-tauri && cargo test --workspace)

echo "==> [7/7] Rust Clippy (cargo clippy --workspace -- -D warnings)"
(cd src-tauri && cargo clippy --workspace -- -D warnings)

echo "✅ 本地验证全部通过"
