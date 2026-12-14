# 云端构建 + 服务器只拉镜像（服务器配置低专用）

目标：**编译全部放到 GitHub 免费 runner 上做**，服务器只负责 `docker pull` 和启动，不再消耗服务器 CPU/内存。

---

## 一、在 GitHub 上准备仓库

1. 新建一个仓库（建议 Private，因为配置区里有管理员密码）。
2. 把整个项目目录 `mediahub/` 推送上去。`node_modules/`、`target/`、`runtime/`、`data/` 这些本地产物不需要推（已在 `.gitignore`）。
   ```bash
   cd mediahub
   git init
   git add .
   git commit -m "init"
   git remote add origin https://github.com/<用户名>/<仓库名>.git
   git branch -M main
   git push -u origin main
   ```
3. 仓库名建议小写（GHCR 镜像名必须是小写）。

## 二、触发云端构建

推送到 `main` 后 Actions 会自动构建。也可以手动触发：

- 打开仓库的 **Actions** 标签 → 左侧选 **Build & Push Image** → **Run workflow**。
- `base_path` 输入保持留空即可——base path 是**纯运行时配置**，同一个镜像可用于根路径和任意子路径，构建时不需要指定。（该输入保留仅为兼容旧流程，填了也不影响镜像。）

构建产物会推送到 `ghcr.io/<用户名>/<仓库名>:latest`（同时打一个 commit sha 标签）。
首次构建因为要从零编译 Dioxus/wasm，约需 10-20 分钟；后续有缓存会快很多。

## 三、服务器拉镜像并启动

1. 安装 Docker（服务器需能访问 ghcr.io）。若仓库是 **Private**，先登录：
   ```bash
   echo "<PAT>" | docker login ghcr.io -u <用户名> --password-stdin
   ```
   PAT 在 GitHub：Settings → Developer settings → Personal access tokens → 勾选 `read:packages`。
   （仓库是 Public 则跳过登录。）

2. 把项目里的 `docker-compose.server.yml` 上传到服务器，改两处：
   - `image:` 改成你的实际镜像地址 `ghcr.io/<用户名>/<仓库名>:latest`；
   - 配置区里的密码、`session_secret` 按实际情况改；`base_path` 按需填（根路径留空，子路径填 `/portfolio`），**纯运行时生效，改后 `up -d` 即可，无需重建镜像**。

3. 拉取并启动：
   ```bash
   docker compose -f docker-compose.server.yml pull
   docker compose -f docker-compose.server.yml up -d
   ```

4. 验证：
   ```bash
   docker ps                          # 看 mediahub 是否 Up
   curl -I http://127.0.0.1:8789/     # 根路径应返回 200
   ```

之后每次代码更新：GitHub 重新构建 → 服务器执行
```bash
docker compose -f docker-compose.server.yml pull && docker compose -f docker-compose.server.yml up -d
```
即可，全程不编译。

---

## 常见问题

- **拉不到 ghcr.io（网络问题）**：国内服务器访问 GHCR 可能不稳定。可选方案：把 workflow 里的 registry 换成 Docker Hub，或在服务器上配置代理；镜像本身是标准的 linux/amd64，可直接 `docker save`/`docker load` 离线迁移。
- **`denied: denied`**：镜像是 Private 而服务器没登录，或 PAT 没勾 `read:packages`。
- **登录页空白/资源 404**：检查 compose 的 `base_path` 是否与 nginx 反代路径一致（根路径留空、子路径填 `/portfolio`），改后 `docker compose up -d` 重启即可；无需重建镜像。若 nginx 反代子路径，务必保留路径前缀转发给应用（不要在 nginx 里 strip 前缀）。
- **登录失败**：若设了 `COOKIE_SECURE=1`，必须用 HTTPS 访问；HTTP 本地测试请设为 `0`。
