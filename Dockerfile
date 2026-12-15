# ============================================================
# MediaHub — Dioxus fullstack 单容器镜像（Alpine）
# 多阶段构建：builder 编译 wasm + server，runtime 只保留二进制与静态资源
#
# 一次构建、任意子路径部署：BASE_PATH 在运行时由 entrypoint.sh 应用到静态资源，
# 构建阶段不再依赖 BASE_PATH（wasm 运行时读 meta，server 运行时读环境变量）。
# ============================================================

# ---------- Stage 1: 构建环境 ----------
FROM rust:1.98-alpine AS builder

ENV CARGO_HOME=/usr/local/cargo \
    RUSTUP_HOME=/usr/local/rustup

# Alpine 基础工具：
#  - build-base：gcc/g++/make/musl-dev，用于编译 rusqlite 的 SQLite C 源码
#    及 Dioxus CLI 在 musl 下 vendored 编译的 libgit2/mozjpeg 等
#  - openssl-dev：dioxus-cli 依赖树间接引入 openssl-sys（git2/cargo-generate），
#    需系统 OpenSSL 头文件与动态库（Alpine 此包不含静态 .a）
#  - pkgconf / perl：crate 构建脚本所需（openssl-sys 用 pkg-config 定位 OpenSSL）
#  - python3：prepare-assets.py 后处理静态资源
#  - ca-certificates / git：下载 wasm-bindgen、esbuild 及拉取依赖
RUN apk add --no-cache \
        build-base pkgconf perl openssl-dev \
        python3 ca-certificates git \
    && rm -rf /var/cache/apk/*

# dioxus-cli 仅构建期使用（不进最终镜像），让 openssl-sys 直接用系统 OpenSSL，
# 绕过 musl 下 pkg-config 找不到 openssl.pc 的问题。
# 注意：不要设 OPENSSL_STATIC=1 —— Alpine openssl-dev 默认无静态 .a 库。
ENV OPENSSL_DIR=/usr
ENV PKG_CONFIG_PATH=/usr/lib/pkgconfig

# wasm 目标 + Dioxus CLI
RUN rustup target add wasm32-unknown-unknown \
    && cargo install dioxus-cli --version 0.7.10 --locked

WORKDIR /build

# 先拷贝 manifests，利用 Docker 缓存预编译依赖
COPY Cargo.toml Cargo.lock Dioxus.toml ./
COPY src ./src
COPY assets ./assets
COPY scripts ./scripts

# 1) 构建 wasm 客户端（输出到 target/dx/mediahub/release/web/public）
# 用包装脚本后台运行 dx：dioxus-cli 0.7.10 在 musl 下产物生成后偶尔不退出，
# 脚本轮询成功日志，产物就绪即结束 CLI 进程，避免 CI 6 小时超时被取消。
# 注意：构建期不设 DIOXUS_ASSET_ROOT —— base path 全部由运行时处理。
RUN sh scripts/dx-build-ci.sh

# 2) 构建 server 二进制（release）
RUN cargo build --release --features server --bin mediahub

# 3) 后处理静态资源：产出「路径无关」模板（BASE_PATH 由 entrypoint 运行时应用）
RUN python3 scripts/prepare-assets.py \
        target/dx/mediahub/release/web/public /build/runtime-assets

# ---------- Stage 2: 运行镜像 ----------
FROM alpine:3.22 AS runtime

# 项目使用 rustls，无需系统 libssl；ca-certificates 供 HTTPS 出站（可选）
# ffmpeg/ffprobe：后台视频优化队列（H.264/AAC + faststart），缺失时自动回退原视频。
RUN apk add --no-cache ca-certificates ffmpeg \
    && mkdir -p /app/data

WORKDIR /app

# server 二进制（musl 静态链接，Alpine 直接可运行）
COPY --from=builder /build/target/release/mediahub /app/mediahub
# 路径无关静态资源模板 + 运行时入口脚本
COPY --from=builder /build/runtime-assets /app/public.dist
COPY --from=builder /build/scripts/entrypoint.sh /app/entrypoint.sh
RUN chmod +x /app/entrypoint.sh

# 数据库目录可被 volume 覆盖
VOLUME ["/app/data"]

EXPOSE 8789

ENTRYPOINT ["/app/entrypoint.sh"]
