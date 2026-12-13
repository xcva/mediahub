# ============================================================
# MediaHub — Dioxus fullstack 单容器镜像（Alpine）
# 多阶段构建：builder 编译 wasm + server，runtime 只保留二进制与静态资源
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

ARG BASE_PATH=""
# Dioxus 在 release 构建时把 base_path 编译进 wasm 与服务端二进制，
# 因此 BASE_PATH 必须在构建阶段传入，且必须与运行时环境变量一致。
# 注意：根路径部署时必须让 DIOXUS_ASSET_ROOT 未设置；设为空串会被 Dioxus 当成 "/" 前缀导致路由 404。
ENV BASE_PATH=${BASE_PATH}

# 1) 构建 wasm 客户端（输出到 target/dx/mediahub/release/web/public）
RUN if [ -n "${BASE_PATH}" ]; then export DIOXUS_ASSET_ROOT="${BASE_PATH}"; fi \
    && dx build --platform web --release --no-default-features --features web

# 2) 构建 server 二进制（release）
RUN if [ -n "${BASE_PATH}" ]; then export DIOXUS_ASSET_ROOT="${BASE_PATH}"; fi \
    && cargo build --release --features server --bin mediahub

# 3) 后处理静态资源：合并 CSS/图片、按 BASE_PATH 重写 index.html
RUN BASE_PATH="${BASE_PATH}" python3 scripts/prepare-assets.py \
        target/dx/mediahub/release/web/public /build/runtime-assets

# ---------- Stage 2: 运行镜像 ----------
FROM alpine:3.22 AS runtime

# 项目使用 rustls，无需系统 libssl；ca-certificates 供 HTTPS 出站（可选）
RUN apk add --no-cache ca-certificates \
    && mkdir -p /app/data

WORKDIR /app

# server 二进制（musl 静态链接，Alpine 直接可运行）
COPY --from=builder /build/target/release/mediahub /app/mediahub
# 静态资源（含 wasm/js/css/img）
COPY --from=builder /build/runtime-assets /app/public

# 数据库目录可被 volume 覆盖
VOLUME ["/app/data"]

EXPOSE 8789

ENTRYPOINT ["/app/mediahub"]
