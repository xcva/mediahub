#!/bin/sh
# 容器入口：按运行时 BASE_PATH 从「路径无关模板」生成实际静态资源，再启动服务。
# 这样同一个镜像可以直接改 BASE_PATH 切换根路径 / 子路径，无需重新构建。
set -eu

BASE_RAW="${BASE_PATH:-}"
# 规范化为 /xxx 或空串：去首尾斜杠
BASE="$(printf '%s' "$BASE_RAW" | sed 's|^/*||; s|/*$||')"
if [ -n "$BASE" ]; then BASE="/$BASE"; fi

DIST=/app/public.dist
PUB=/app/public

# 每次启动都从模板重新生成，保证幂等（重复 start 不会叠加前缀）
rm -rf "$PUB"
cp -r "$DIST" "$PUB"

echo "[entrypoint] BASE_PATH=[$BASE] 生成静态资源..."

# 1) index.html：填 meta 的 base path，并把 /assets/ 资源路径加上前缀
if [ -n "$BASE" ]; then
    sed -i "s|content=\"__BASE_PATH__\"|content=\"$BASE\"|" "$PUB/index.html"
    sed -i "s|/assets/|$BASE/assets/|g" "$PUB/index.html"
else
    sed -i 's|content="__BASE_PATH__"|content=""|' "$PUB/index.html"
fi

# 2) 所有 JS：wasm 加载、预加载等路径里的 /assets/ 加前缀
#    （Dioxus CLI 生成的 JS 引用 wasm 走这里，必须覆盖）
if [ -n "$BASE" ]; then
    find "$PUB" -name '*.js' -type f -exec sed -i "s|/assets/|$BASE/assets/|g" {} +
fi

# 3) index.html 的 favicon 与 fonts.css：把 __BASE__ 占位符替换为实际前缀
sed -i "s|__BASE__|$BASE|g" "$PUB/index.html" "$PUB/assets/fonts.css"

echo "[entrypoint] 静态资源就绪，启动服务..."
exec /app/mediahub
