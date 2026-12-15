# MediaHub — 摄影作品集 + 后台管理系统

基于 **Rust + Dioxus 0.7（fullstack / SSR + WASM）** 的单容器 Web 应用。包含公开作品集页、登录页和受保护的管理后台，后台数据（作品、名片、展示设置、S3 配置）全部落 SQLite，修改后公开页实时生效。

- ✅ 单个 Rust 服务同时提供页面、静态资源与 API（无独立前端容器）
- ✅ 后台防爆破：按 IP 计数，登录失败 3 次起递增封禁
- ✅ 二级路径部署：`BASE_PATH` 为纯运行时配置，一次构建即可在根路径/任意子路径间切换，无需重建镜像
- ✅ 会话用 HMAC-SHA256 签名 Cookie（HttpOnly / SameSite / 可选 Secure）
- ✅ 图片、CSS 全部本地化，不依赖任何 CDN，可离线运行
- ✅ 后台素材库：系列工作台侧栏（点击筛选 / 拖拽归组）、卡片网格 / 列表双视图、触底自动加载、明确的批量选择范围、拖拽上传队列与即时校验、右侧滑出编辑抽屉与字段校验、ESC 统一关闭浮层、操作轻提示；不再提供手动录入路径
- ✅ 图片与视频均可按「系列/合集」分组，后台可按系列筛选、整组重命名/合并/移出；首页按系列切换，视频、照片各自独立排序
- ✅ 首页视频卡片默认只显示封面，点击后才在预览弹窗播放
- ✅ 浏览器标签图标跟随后台头像；回到首页标签时自动刷新联系方式，无需整页重载
- ✅ 服务端按需缩略图：卡片/照片墙/后台列表只下载合适尺寸的 JPEG
- ✅ gzip / brotli 压缩文本与 WASM，统一安全响应头（CSP / nosniff / COOP 等）
- ✅ 后台可扫描并清理超过 24 小时、未被任何作品引用的上传文件
- ✅ 内置 ffmpeg 队列：本地视频自动转 H.264/AAC + faststart，失败自动回退原文件
- ✅ 静态资源分级缓存：内容哈希的 JS/WASM 永久缓存，上传文件一年 immutable，HTML/API 不缓存
- ✅ docker-compose 一键构建运行，数据卷持久化

---

## 1. 目录结构

```
mediahub/
├── src/
│   ├── main.rs           # 服务入口：axum router、子路径 nest、状态初始化
│   ├── api.rs            # 全部 server functions（登录/鉴权/CRUD/设置）
│   ├── auth.rs           # argon2 密码校验、签名会话、IP 防爆破策略
│   ├── db.rs             # SQLite 数据层与初始化种子数据
│   ├── config.rs         # 环境变量配置
│   ├── models.rs         # 前后端共享数据模型
│   ├── components.rs     # 内联 SVG 图标等公共组件
│   └── pages/            # showcase / login / admin 三个页面组件
├── assets/               # Tailwind 源、编译后的 app.css、图片
├── scripts/
│   ├── prepare-assets.py # 构建后生成路径无关静态资源模板
│   ├── entrypoint.sh     # 容器启动时按 BASE_PATH 重写资源路径
│   └── dx-build-ci.sh    # CI 中构建 wasm（绕过 dioxus-cli 挂起）
├── Dockerfile            # 多阶段构建
├── docker-compose.yml
└── .env.example
```

## 2. 快速开始（Docker）

### 2.1 准备配置

配置集中在 `docker-compose.yml` 顶部的「配置区」，不需要 `.env`：

```yaml
x-config:
  base_path: &base_path ""
  admin_user: &admin_user "admin"
  admin_password: &admin_password "ChangeMe123!"
  session_secret: &session_secret "dev-only-change-this-secret-in-production"
  cookie_secure: &cookie_secure "0"
  listen_addr: &listen_addr "127.0.0.1:8789"
  data_mount: &data_mount "./data:/app/data"
```

按需修改管理员密码、会话密钥（建议 `openssl rand -hex 32` 生成）、`cookie_secure`、监听地址和本地数据目录。

compose 使用 **host 网络**：容器直接监听宿主机的 `8789`，不再使用 `ports` 端口映射。Linux 原生支持；macOS / Windows 的 Docker Desktop 对 host 网络支持有限，本地开发建议直接用 `cargo run`。

### 2.2 根路径部署

保持 `base_path: &base_path ""`，然后：

```bash
docker compose up -d --build
docker compose logs -f mediahub
```

访问 `http://服务器IP:8789/`，后台入口 `/admin`，首次用配置区设置的管理员账号密码登录。

### 2.3 子路径部署（二级路径）

例如希望整站挂在 `https://example.com/portfolio/` 下，只改 compose 顶部配置区：

```yaml
# docker-compose.yml 顶部配置区
base_path: &base_path "/portfolio"
cookie_secure: &cookie_secure "1"   # HTTPS 场景建议开启
```

然后重启即可（**不需要重新构建镜像**）：

```bash
docker compose up -d
```

访问路径：

| 页面 | URL |
| --- | --- |
| 作品集首页 | `https://example.com/portfolio/` |
| 登录页 | `https://example.com/portfolio/login` |
| 管理后台 | `https://example.com/portfolio/admin` |
| 登录 API | `https://example.com/portfolio/api/login...` |

静态资源、WASM、API、Cookie Path 均自动带 `/portfolio` 前缀。`/portfolio`（无尾斜杠）会 307 跳转到 `/portfolio/`。

> `BASE_PATH` 不需要以 `/` 结尾，应用内部会自动规范化。

> **一次构建、任意路径**：本项目把 base path 做成了纯运行时配置——同一个镜像既可用于根路径，也可用于 `/portfolio` 等任意子路径，切换只需改 compose 的 `base_path` 然后 `docker compose up -d`，无需重新构建。
> 实现原理：容器启动时 `entrypoint.sh` 按 `BASE_PATH` 从路径无关模板生成静态资源（重写 index.html / JS / CSS 的资源前缀并注入 `<meta name="DIOXUS_ASSET_ROOT">`）；浏览器端 wasm 运行时读该 meta，服务端读环境变量，两者一致。因此**构建镜像时不再需要传 `BASE_PATH`**。

## 3. nginx 反向代理配置

服务通过 host 网络直接监听宿主机 `127.0.0.1:8789`，由宿主机 nginx 反代。如需外部直接访问，把配置区 `listen_addr` 改成 `0.0.0.0:8789`。**不要**在 nginx 里剥离子路径前缀——应用本身已完整支持子路径。

### 3.1 根路径反代

```nginx
server {
    listen 443 ssl http2;
    server_name example.com;

    ssl_certificate     /path/to/fullchain.pem;
    ssl_certificate_key /path/to/privkey.pem;

    location / {
        proxy_pass http://127.0.0.1:8789;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        # 关键：防爆破依赖 X-Forwarded-For 获取真实 IP
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_http_version 1.1;
    }
}
```

### 3.2 子路径反代（`BASE_PATH=/portfolio`）

```nginx
server {
    listen 443 ssl http2;
    server_name example.com;

    # 归一化：/portfolio -> /portfolio/
    location = /portfolio {
        return 301 /portfolio/;
    }

    location /portfolio/ {
        # 注意 proxy_pass 结尾不带斜杠，保留完整路径给应用
        proxy_pass http://127.0.0.1:8789;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_http_version 1.1;
    }
}
```

配套在 compose 顶部配置区设置 `base_path: "/portfolio"`、`cookie_secure: "1"`，然后 `docker compose up -d`（无需重建）。

> 如果集群里有多层反代，请只信任你的第一层 nginx 设置的 `X-Forwarded-For`；本应用取最左侧 IP。非反代场景可设 `TRUST_PROXY=0`，改用 TCP 连接的来源 IP。

## 4. 环境变量

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `BASE_PATH` | 空 | 站点二级路径，如 `/portfolio`；空为根路径。**纯运行时配置**，容器启动时自动应用到静态资源，改后 `up -d` 即可，无需重建镜像 |
| `ADDR` | `0.0.0.0:8789` | 服务监听地址 |
| `DB_PATH` | `/app/data/mediahub.db` | SQLite 数据库路径（位于 bind mount 数据目录内） |
| `UPLOAD_DIR` | 数据库同级 `uploads/` | 本地上传图片目录；默认落在 bind mount 数据目录内 |
| `ADMIN_USER` | `admin` | 管理员账号 |
| `ADMIN_PASSWORD` | `ChangeMe123!` | 管理员密码，首次启动写入（argon2 哈希后存入进程） |
| `SESSION_SECRET` | 开发默认值 | 会话签名密钥，**生产必须改成随机值** |
| `TRUST_PROXY` | `1` | 是否信任 `X-Forwarded-For`（前置 nginx 时为 1） |
| `COOKIE_SECURE` | `0` | HTTPS 场景设 1，Cookie 增加 `Secure` |
| `SESSION_HOURS` | `72` | 会话有效期（小时） |

## 5. 防爆破规则

按需求实现为「仅 IP 计数 + 递增封禁」：

| 同一 IP 累计失败次数 | 结果 |
| --- | --- |
| 1 ~ 2 次 | 返回模糊提示「账号或密码错误」，不区分用户名是否存在 |
| 第 3 次 | 封禁 **1 分钟** |
| 第 4 次 | 封禁 **5 分钟** |
| 第 5 次 | 封禁 **15 分钟** |
| 第 6 次 | 封禁 **1 小时** |
| 第 7 次及以后 | 封禁 **24 小时**（封顶） |

补充行为：

- 封禁期内直接拒绝请求，不再校验密码（避免计时侧信道泄露密码正确性）。
- 该 IP 成功登录一次后，失败计数与封禁状态清零。
- 计数维度是 IP（不区分账号），符合你选择「仅 IP」策略；如果使用公司/NAT 网络，多人共享出口 IP 可能互相影响，可按需改为 IP+账号维度。
- 失败记录存 SQLite 表 `login_attempts`，重启容器不会清零（除非删除本地 bind mount 数据目录）。

密码使用 **argon2id** 哈希；登录失败统一返回模糊错误信息，避免枚举账号。

## 6. 数据持久化

默认使用 bind mount：宿主机 `./data` 挂载到容器 `/app/data`。

- 数据库：`./data/mediahub.db`（容器内 `/app/data/mediahub.db`）
- 上传图片：`./data/uploads/`（容器内 `/app/data/uploads/`）
- 派生缓存：`./data/.thumb_cache/` 与 `./data/.transcode_tmp/`（容器内 `/app/data/` 下，随数据卷持久化，可随时删除重建）

`./data` 路径可在配置区的 `data_mount` 改成绝对路径或你的自定义目录。容器停止/删除不会丢失数据；只有手动删除宿主机目录才会清除。

```bash
docker compose down          # 数据保留在 ./data
```

本地上传支持 `jpg / png / webp / gif / avif` 图片（服务端上限 12 MB，超出时浏览器会自动压缩为 WebP）和 `mp4 / webm / ogg / m4v` 视频（单个 2 GB）。文件通过原始二进制接口流式落盘，超过 8 MB 自动分片并并发上传，分片大小与并发数可在后台「存储与上传」调整；上传后返回 `uploads/xxx.jpg` 形式路径，公开页会自动带上 `BASE_PATH` 前缀。

上传前先校验格式与大小并逐条说明被跳过的文件；批量中单个文件失败不会中断其余文件，弹窗会保留并列出失败原因，成功加入的作品即时刷新列表。上传中可随时点进度条上的「取消上传」：在途请求立即中止、临时分片清理，已上传但未入库的文件不会加入作品集，取消后还能重新选择文件继续上传。视频只解码一次即可同时取得时长和首帧封面，避免批量视频重复加载。

后台素材库默认显示卡片网格（可切换密集列表，先渲染 24 项并触底自动追加，另有「加载更多」兜底）：每张卡片展示缩略图、类型、时长/张数与系列，支持勾选、全选、编辑与批量操作，也可直接拖到左侧「系列工作台」完成归组（拖到「未分组」即清空系列）。「上传素材」弹窗只有拖拽/选择文件，文件先进入可预览、可移除的队列，确认后统一上传入库；手动录入路径的入口已移除，历史作品仍可从右侧滑出的编辑抽屉修改路径，保存前会校验作品名称、系列长度与封面路径并给出行内提示。作品列表可按系列筛选，选中系列后可整组重命名、合并到已有系列或移出分组；批量操作条也支持把选中作品移出系列。所有弹层都可用 ESC 关闭（编辑抽屉用 Tab 时焦点留在抽屉内），批量操作成功后有 2.2 秒轻提示。

媒体处理（全部在服务端按需进行，不阻塞上传）：

- **缩略图**：`/thumbs/{width}/{path}` 只接受 320 / 480 / 640 / 960 / 1280 / 1600 六档宽度，对 jpg / png / webp 按 EXIF 方向解码、缩放并输出 JPEG；GIF / AVIF / SVG 直接回源，避免动图变静帧。缓存放在 `UPLOAD_DIR` 同级的 `.thumb_cache/`，不通过静态文件服务暴露，源文件 mtime/大小变化后自动换缓存键。
- **视频优化**：容器已内置 `ffmpeg`/`ffprobe`。后台队列每次处理一个本地视频，已是 H.264/AAC 的只做 `-c copy +faststart` 重排，其他编码转成 H.264/AAC、高度上限 1080p；结果写为同目录 `<原名>.web.mp4`，原文件保留，公开页优先播放优化版。未安装 ffmpeg、转码中或失败时自动使用原文件；后台可开关队列、查看状态、重试失败任务。
- **未引用文件**：删除作品或替换封面后旧文件不会自动删除。后台「存储与上传 → 未引用文件」可先扫描（只统计超过 24 小时且未被数据库引用的文件），确认后再重新扫描并删除；清理成功会同时丢弃缩略图缓存，缓存会在下次访问时按需重建。

缓存策略：

- `/uploads/*`：文件名带时间戳、内容不会原地变化，使用 `Cache-Control: public, max-age=31536000, immutable`，并支持 Range 请求；视频回看与拖动进度条会命中浏览器缓存。
- `/thumbs/*`：派生缩略图按源文件版本生成 ETag，浏览器缓存 7 天；未变化时返回 304。
- Dioxus 生成的 `*-dxh<hash>.js` / `.wasm`：文件名含内容哈希，同样一年 immutable。
- `app.css` / `fonts.css`：文件名固定，使用 `no-cache` 回源验证；未修改时返回 304，避免部署后旧样式。
- 图片/字体：1 天到 7 天的浏览器缓存。
- HTML 与 `/api/*`：`no-store`，后台改完设置或联系方式后立即生效，不会被旧页面缓存挡住。
- 文本 / JS / WASM / JSON：按 `Accept-Encoding` 自动 gzip 或 brotli（512 字节以上）；图片、视频、音频与压缩包跳过，避免白耗 CPU。
- 所有响应附带 `X-Content-Type-Options: nosniff`、`Referrer-Policy`、`X-Frame-Options: SAMEORIGIN`、`Permissions-Policy`、`Cross-Origin-Opener-Policy` 和 CSP（允许 Dioxus 内联脚本、WASM 编译及同源/blob/https 媒体）。

表结构：

- `works`：作品（标题、类型、分类、系列/合集、年份、时长、器材参数、描述、封面、多图分组、S3 key、优化视频路径、转码状态、是否首页展示、排序）
- `settings`：站点设置（名片、展示开关、S3 配置、上传性能、视频优化开关，KV 存储）
- `login_attempts`：IP 失败计数与封禁截止时间

首次启动自动灌入设计稿中的 8 件示例作品与默认设置。

## 7. 本地开发（不使用 Docker）

```bash
# 依赖：Rust 1.89+、wasm32-unknown-unknown target、dx 0.7.10、Node.js（仅构建 Tailwind）
# ffmpeg/ffprobe 可选：本地装了才会启用视频优化队列（macOS: brew install ffmpeg；Debian/Ubuntu: apt install ffmpeg）
rustup target add wasm32-unknown-unknown
cargo install dioxus-cli --version 0.7.10 --locked
npm install
npx tailwindcss -c tailwind.config.js -i assets/tailwind.css -o assets/app.css --minify

# 构建前端（无需设置 DIOXUS_ASSET_ROOT —— base path 是运行时配置）
dx build --platform web --no-default-features --features web

# 准备静态资源模板（路径无关，输出到 runtime/public 供本地服务读取）
python3 scripts/prepare-assets.py target/dx/mediahub/debug/web/public runtime/public
# 本地直跑没有容器 entrypoint，需把模板里的 __BASE_PATH__ / __BASE__ 填成空（根路径）：
sed -i 's|content="__BASE_PATH__"|content=""|' runtime/public/index.html
sed -i 's|__BASE__||g' runtime/public/index.html runtime/public/assets/fonts.css

# 启动服务
DIOXUS_PUBLIC_PATH=$PWD/runtime/public \
DB_PATH=$PWD/data/mediahub.db \
SESSION_SECRET=local-dev-secret \
ADDR=127.0.0.1:8789 \
cargo run --features server
```

浏览器打开 `http://127.0.0.1:8789/`。修改前端代码后重新执行 `dx build` 与 prepare 脚本；仅修改 server 代码时 `cargo run` 会自动重编译。

本地做二级路径开发时（借用 `scripts/entrypoint.sh` 的等价逻辑）：

```bash
python3 scripts/prepare-assets.py target/dx/mediahub/debug/web/public runtime/public
BASE_PATH=/portfolio sh -c '
  sed -i "s|content=\"__BASE_PATH__\"|content=\"$BASE_PATH\"|" runtime/public/index.html
  sed -i "s|/assets/|$BASE_PATH/assets/|g" runtime/public/index.html
  find runtime/public -name "*.js" -exec sed -i "s|/assets/|$BASE_PATH/assets/|g" {} +
  sed -i "s|__BASE__|$BASE_PATH|g" runtime/public/index.html runtime/public/assets/fonts.css
'
DIOXUS_PUBLIC_PATH=$PWD/runtime/public BASE_PATH=/portfolio DB_PATH=$PWD/data/mediahub.db cargo run --features server
```

> 生产环境由容器 entrypoint 自动完成上述重写，无需手动执行。

## 8. 安全建议（生产）

1. 修改 `ADMIN_PASSWORD` 与 `SESSION_SECRET`（`openssl rand -hex 32`）。
2. 全程 HTTPS，设置 `COOKIE_SECURE=1`。
3. 容器只绑定回环端口，由 nginx 承担 TLS 与公网入口。
4. 定期备份宿主机 bind mount 数据目录（默认 `./data`）。
5. S3 Access Key / Secret 存于后台设置表，若需更高安全级别可改为只写掩码 + 环境变量注入。

## 9. 图片资源

页面图片均为本地资源，存放在 `assets/img/`。生产环境可替换为你自己的作品图片：把文件放入 `assets/img/`，并在后台作品管理中更新封面与照片分组路径。头像可在后台「基础信息」里直接上传。
