#!/bin/sh
# 在 CI（Alpine/musl）里构建 Dioxus wasm 客户端。
#
# 背景：dioxus-cli 0.7.10 在 musl 下，客户端产物完整生成并打印成功日志后，
#       CLI 进程偶尔不退出，导致 docker build 一直挂到 CI 6 小时超时被取消。
# 对策：后台运行 dx，轮询成功标志；产物就绪即结束 CLI 进程，继续后续构建。
#       同时设上限，避免真正的编译卡死无限等待。
set -eu

OUT="target/dx/mediahub/release/web/public"
LOG="/tmp/dx-build.log"
SUCCESS_MARK="Client build completed successfully"
MAX_WAIT=1200  # 20 分钟；实际客户端编译约 2 分钟

if [ -n "${BASE_PATH:-}" ]; then
    export DIOXUS_ASSET_ROOT="${BASE_PATH}"
fi

# CI=true 会让 dx 强制串行构建并额外启动 server 构建；这里只需要 client。
unset CI || true

dx build --platform web --release --no-default-features --features web > "$LOG" 2>&1 &
dx_pid=$!
ready=0
waited=0

while [ "$waited" -lt "$MAX_WAIT" ]; do
    if grep -q "$SUCCESS_MARK" "$LOG" 2>/dev/null; then
        ready=1
        break
    fi
    # dx 自行退出（成功或失败）——跳出轮询，稍后统一判定
    kill -0 "$dx_pid" 2>/dev/null || break
    waited=$((waited + 1))
    sleep 1
done

# 无论 dx 是否自行退出，都确保它被终止：
# 挂死的 CLI 可能持有 stdout，让 buildkit 一直等待。
kill "$dx_pid" 2>/dev/null || true
wait "$dx_pid" 2>/dev/null || true

cat "$LOG"

# 进程退出后日志可能刚写入成功标志，这里再判定一次，规避竞态。
if grep -q "$SUCCESS_MARK" "$LOG" 2>/dev/null; then
    ready=1
fi

if [ "$ready" -ne 1 ]; then
    echo "ERROR: dx build did not report success (waited ${waited}s)" >&2
    exit 1
fi
if [ ! -f "$OUT/index.html" ]; then
    echo "ERROR: client artifacts missing at $OUT" >&2
    exit 1
fi

echo "dx client build ready (waited ${waited}s)"
