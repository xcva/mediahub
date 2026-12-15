# 遗留差距清单（UI 像素级 + 功能）

审计日期：2026-12-13
对照基准：公开作品集页与后台设置页两份高保真设计稿（公开页约 465 行、后台页约 859 行；审计完成后设计稿已从源码中移除）。
审计方式：逐行核对设计稿 DOM/CSS/JS 与 `src/pages/*.rs`、`src/components.rs`、`assets/app.css`、`src/db.rs` 的实现。

> 说明：设计稿本身是静态高保真原型（Tailwind CDN + 少量原生 JS），其 JS 里引用了 3 个 DOM 中并不存在的元素（`.portfolio-tab`、`#copy-email-btn`、`#open-showreel-btn`），属于原型残留死代码，不计入差距。下表中「像素级」指视觉呈现不一致，「功能」指交互行为缺失，「数据」指内容字段缺失。

---

## 修复进度（2026-12-13 更新）

| 项 | 状态 | 落地说明 |
| --- | --- | --- |
| A1 | 已修复 | `assets/fonts/*.woff2` 本地子集 + `assets/fonts.css`，由 `scripts/prepare-assets.py` 按 `BASE_PATH` 重写路径并注入 `index.html`。渲染效果待浏览器验证（D2）。 |
| A2 | 保持现状 | 继续用内联 SVG，零外链、离线可用；属于记录备查的刻意偏离，非缺陷。 |
| A3 | 已修复 | `Work` 增加 `full_title`，SQLite 含旧库迁移，8 条种子数据补齐完整标题，弹窗改用完整标题，后台新建作品同步写入。 |
| A4 | 已修复 | `showcase.rs` 注册全局 `keydown` 监听，ESC 触发 `[data-modal-close]`；关闭按钮带该属性。 |
| A5 | 已修复 | `AddWorkModal` 增加 `accept="image/*,video/*"` 文件选择器，切换类型 / 选文件后自动填 S3 Key。按原型约定不做真实上传。 |
| A6 | 已修复 | 存储面板补「测试连接」按钮与「连接正常 · Bucket 可读写」反馈（与原型一致的前端反馈，不做真实 S3 探测）。 |
| B1 | 已修复 | 4 处提示加 `mh-flash`，用 2 秒 CSS 淡出动画实现自动隐藏（视觉等价于原型的 `setTimeout`，信号本身不复位）。 |
| B2 | 已修复 | 后台 header 补 `lg:hidden` 的「预览作品集」链接，使用 `Icon::Visibility`，`href` 跟随 `BASE_PATH`。 |
| B3 | 不修复 | 原型自身双标题设定，单一数据源是产品化取舍，见下文判断。 |
| B4 | 不修复 | 与设计稿行为一致，见下文判断。 |
| D1 | 未验证 | 本地无 Docker，需在有 Docker 的机器上执行 `docker compose build`。构建链路的等价本地命令已全部通过。 |
| D2 | 已验证 | 真实 Chromium 完成根路径与 `/portfolio/` 两套 E2E：首页 hydration、弹窗打开/ESC 关闭、登录跳转、后台面板、移动端预览入口、静态资源/字体/WASM/API 全部 200。批量上传、拖拽上传、视频真实首帧/播放与降级、种子不覆盖、上传进度、视频懒加载、批量分组、本地/S3 存储选择、存储状态同步、一步式上传均做专项验证（见 D2-9~18）。 |

---

## A. 高优先级（影响视觉一致性或可感知功能）

### A1. 字体未本地化 —— 像素级（高）
- **设计稿**：`<link>` 引入 Google Fonts 的 Noto Sans SC（标题/正文）、IBM Plex Mono（标签）、Plus Jakarta Sans（display），以及 Material Symbols Outlined 图标字体。
- **现状**：`assets/app.css` 里只有 `font-family` 声明，没有任何字体文件；容器离线运行时浏览器回退到系统 sans-serif，字形、字重、字距与设计稿明显不同（尤其中文标题和等宽标签）。
- **影响**：整站文字观感与设计稿不一致，这是最普遍的像素级偏差。
- **建议**：下载 4 个字体的 woff2 子集到 `assets/fonts/`，在 `app.css` 用 `@font-face` 引用，并随 `prepare-assets.py` 一起打包。

### A2. Material Symbols 图标用内联 SVG 替代 —— 像素级（中）
- **设计稿**：所有图标是 `material-symbols-outlined` 字体字形（play_arrow / close / photo_library / badge / tune / cloud_upload / arrow_back / add / sync 等）。
- **现状**：`src/components.rs` 用自绘 SVG path 替代，图标语义正确但形状/笔画粗细与 Material Symbols 不完全一致。
- **影响**：图标细节差异，非阻塞。
- **建议**：若 A1 引入 Material Symbols 字体，可改回 `<span class="material-symbols-outlined">`；否则保留 SVG（当前方案零外链，更利于离线）。

### A3. 弹窗标题使用短标题，缺少完整标题字段 —— 数据/像素级（高）
- **设计稿**：作品卡片 `h3` 显示短标题（如「形象广告《光影之间》」），点击弹窗 `#modal-title` 显示 `data-title` 完整标题（如「品牌年度形象广告片 ·《光影之间》」）。这是两个独立字段。
- **现状**：`src/db.rs` 的 `Work` 只有 `title`，种子数据填的是短标题；`showcase.rs` 卡片和弹窗都用同一个短标题。
- **影响**：弹窗标题与设计稿不符，信息量减少。
- **建议**：`Work` 增加 `full_title` 字段，种子数据补入 8 条完整标题，弹窗用它。

### A4. 弹窗不支持 ESC 关闭 —— 功能（中）
- **设计稿**：`document.addEventListener('keydown', ...)`，`e.key === 'Escape'` 且弹窗打开时关闭。
- **现状**：`showcase.rs` 的弹窗只支持点关闭按钮和点遮罩关闭，没有键盘事件。
- **影响**：键盘可访问性缺失。
- **建议**：加 `onkeydown` 全局监听或 `use_document_event`。

### A5. 后台「上传媒体文件至 S3」文件选择器缺失 —— 功能（中）
- **设计稿**：添加作品弹窗有 `<input id="new-work-file" type="file" accept="image/*,video/*">`，且 JS 的 `syncDefaultS3Key()` 会在切换类型/选文件后自动把 S3 Key 填成 `prefix + 文件名`。
- **现状**：`admin.rs` 的 `AddWorkModal` 用「封面图路径」文本框替代了文件选择器，也没有 S3 Key 自动联动。
- **影响**：无法在表单里选本地文件，S3 Key 需手填。注意：设计稿本身也没有真正上传（纯前端原型），所以这里只要求 UI 与联动行为对齐，不做真实 S3 上传。
- **建议**：加回 file input（前端交互即可，不必实现上传），并实现类型/文件变化时自动填 S3 Key。

### A6. 后台「测试连接」S3 按钮缺失 —— 功能（中）
- **设计稿**：存储配置面板有 `#test-s3-btn`（带 sync 图标）和 `#s3-test-status`（「连接正常 · Bucket 可读写」）。
- **现状**：`StoragePanel` 只有保存配置，没有测试连接按钮和状态提示。
- **影响**：后台少一个明确的可交互功能点。
- **建议**：补按钮；由于没有真实 S3 连接，可做成「配置已校验」的前端反馈（与原型的假连接行为一致）。

---

## B. 中优先级（细节行为）

### B1. 保存提示不会自动消失 —— 功能（低）
- **设计稿**：3 处保存/测试提示用 `setTimeout(..., 2000)` 在 2 秒后隐藏。
- **现状**：`admin.rs` 里 `saved` 信号一旦置 true 就永久显示「已保存…」。
- **建议**：保存后用定时器 2 秒后复位 `saved`。

### B2. 后台顶栏移动端「预览作品集」入口缺失 —— 像素级（低）
- **设计稿**：顶栏有 `lg:hidden` 的「预览作品集」链接（visibility 图标），移动端显示；侧栏底部还有桌面端「返回作品集」。
- **现状**：只实现了侧栏底部的桌面端「返回作品集」，没有顶栏的移动端入口。
- **建议**：在 header 加 `lg:hidden` 的链接。

### B3. 作品表格标题体系与设计稿后台不一致 —— 数据（低）
- **设计稿**：后台表格 8 条标题是「新锐消费品牌宣传片 / 数字峰会年度现场 / 长三角城市天际线 / 独立设计工作室 / 川西晨雾与雪山 / 混凝土光影几何 / 极简器物静物 / 东海岸礁石航拍」；公开页卡片是另一套短标题。原型里两套并存、互不同步。
- **现状**：我的种子数据统一用公开页短标题，后台表格也显示它。
- **判断**：这是原型自身的双标题设定，我采用单一数据源是合理的产品化取舍，**不视为缺陷**，仅记录以供确认。若需要 1:1，可给 `Work` 加 `admin_title` 字段。

### B4. 弹窗视频「播放/暂停」仅切换图标 —— 功能（低）
- **设计稿**：JS 只在 `pause`/`play_arrow` 图标间切换，进度条是静态 `w-1/3`，没有真实 `<video>` 源。
- **现状**：同样只切换图标，进度条静态。
- **判断**：与设计稿行为一致，不算缺失。若要超出原型，可接真实视频源。

---

## C. 已刻意偏离原型的设计决策（非缺陷，记录备查）

- **登录页**：设计稿无登录页，为防爆破需求新增，视觉沿用同一套色板。
- **数据持久化**：原型纯前端内存操作（刷新即丢失），实现改为 SQLite 真持久化。
- **图标方案**：SVG 替代图标字体（见 A2）。
- **图片素材**：原图床链接失效（返回 Google 登录页），替换为 picsum 摄影占位图。
- **操作二次确认**：删除作品加了「确认删除」步骤，原型是直接移除。
- **S3 配置**：仅存储与展示，未实现真实 S3 连接/直传（原型亦无真实后端）。

---

## D. 构建/部署验证

- **D1**：本地环境无 Docker（`docker` 命令不存在），`Dockerfile` 的多阶段构建（含 `cargo install dioxus-cli`）未按真实容器流程验证。已验证的是等价的本地命令链：dx build（web/release）→ cargo build（server/release）→ prepare-assets.py → 二进制运行与 HTTP 冒烟测试。
- **D2**：已用真实 Chromium 完成根路径与二级路径两套端到端验证（详见上方状态表）。验证过程中发现并修复了 3 个二级路径专属问题：
  1. `scripts/prepare-assets.py` 只重写了 `index.html` 的 `/./` 资源路径，没有重写 JS 中的 `module_or_path:"/./assets/...wasm"`，导致 WASM 从站点根路径 404。现已递归重写所有 `.js`。
  2. Dioxus 0.7 在 release 构建时把 `DIOXUS_ASSET_ROOT` 编译进二进制，原先仅靠运行时 `BASE_PATH` 注入对 release 无效。现改为 A+B 方案：客户端从 `<meta name="DIOXUS_ASSET_ROOT">` 运行时读取前缀，容器 `entrypoint.sh` 启动时按 `BASE_PATH` 重写静态资源模板。构建镜像无需传路径参数，改配置后 `up -d` 即可生效。
  3. Dioxus 0.7 的 `LaunchBuilder` 在有 base_path 时会二次调用 `set_server_url`，先产生相对 URL 解析失败、后产生 `OnceLock` 重复设置 panic。客户端改为直接调用 `dioxus::web::launch::launch_cfg` 并自行设置带二级路径的 server URL（占位 origin，wasm fetch 只用 path）。
  4. 子路径下 router 会把完整 pathname 拿去匹配路由表导致 404。现通过 `provide_fullstack_history_context` 注入带 prefix 的历史解决。**关键约束**：SSR 与 wasm 必须在 `App()` 同一位置、同样次数调用该注入，否则 hook 槽位和 hydration 序列化 entry 错位，导致 `use_server_future` 永不 resolve、后台卡在「正在验证登录状态」。两端对齐后，子路径后台鉴权/跳转/登录已通过 Chromium 端到端验证。
  5. 浏览器标签图标改为跟随后台头像：`index.html` 默认注入头像 favicon，客户端拿到设置后即时改写 `<link rel="icon">`。移动端收紧导航/箭头/弹窗模糊半径，作品图与后台缩略图加 `loading=lazy` + `decoding=async`，长列表区块用 `content-visibility` 延迟渲染；390px 视口无横向溢出。
  6. 作品列表 S3 状态不再把占位配置误报为「已连接」：未启用显示「S3 未启用」，启用但未填 Bucket 显示「S3 已启用 · 未配置 Bucket」，启用且填写后显示「S3 已启用 · {bucket}」。
  7. 后台作品列表增加批量操作：表头/行复选框、全选本页、取消选择、批量精选、取消精选、批量删除（二次确认）。批量接口在单事务中执行，已用 Chromium 验证 10 项全选、精选状态切换与批量删除生效。
  8. 「添加新作品」弹窗重新分组为「基础信息 / 媒体文件与存储路径 / 封面与组图」三段，加宽到 `max-w-2xl`、限高可滚动；去掉误导性的「S3 直传」标题和「上传媒体文件至 S3」文案（该处并不上传，只自动填 Object Key）。移动端 390px 视口弹窗可滚动、页面无横向溢出。
  9. 批量上传：后台新增「批量上传」弹窗，支持文件选择与拖拽上传（`ondragover` 高亮 + `ondrop` 读 `e.files()`，需 `use dioxus::html::HasFileData`），图片/视频混合处理；标题默认取文件名（去扩展名），视频用浏览器 metadata 自动探测时长（JS 须 `return d;` 且 Rust 用 `eval(...).await.join()`，旧写法 `dioxus.send()` + `recv()` 恒为 `00:00`），默认 `featured: true` 保证上传后在首页可见，保存走 `bulk_create_works` 单事务。Chromium 验证：选 2 张图片后作品数 12→14、标题含 `avatar`/`photo_night_street`；拖入 `drop_test.jpg` 后标题为 `drop_test`；WebM 视频后台显示 `00:05`。
  10. 视频上传/预览/播放：`upload_asset` 支持 mp4/webm/ogg/m4v，图片上限 12 MB、视频上限 256 MB，请求体上限同步提到 300 MB。**照片/平面作品继续用 `<img>`**（用户明确要求「平面就用图片作为预览」，不套用视频逻辑）。详情弹窗用原生 `<video controls autoplay playsinline>` 替代自绘播放按钮，并移除失效的 `Icon::Pause`。
  11. 真实视频预览与降级（用户反馈「视频预览图还没实现」+ 弹窗报「没有找到支持的视频格式和 MIME 类型」）：根因是批量上传把 `image` 写成视频路径，导致 `poster` 指向视频文件而失效；同时首页卡片用 `preload=metadata` + `#t=0.1` 只加载元数据、不显示画面。修复：① 新增 `grab_video_poster`，上传视频后用 `video + canvas.toDataURL` 抓真实首帧，base64 回传 wasm 解码后经 `upload_asset` 存为 jpg，`image` 写封面、`s3_key` 写视频源（抓帧失败退回内置占位图）；② 首页卡片改为封面 `<img>` 打底 + `<video muted loop autoplay playsinline>` 播放真实画面，解码成功才淡入（`data-ready=1`），失败则 JS 隐藏 video 露出封面；③ 全局捕获 video 的 `loadeddata`/`error`，并在绑定时即时检查 `v.error`（SSR 首屏错误早于监听器注册）。注意抓帧 JS 里 `Math.min(...)` 曾多写一个 `)` 导致 `SyntaxError`，已修正。Chromium 验证：上传 WebM 后 image 为 `*-poster.jpg`（960×540 JPEG 真实首帧）、时长 `00:05`；首页真实视频 `ready_attr=1 / videoWidth=960 / readyState=4 / paused=false` 且 currentTime 循环推进；种子视频（占位路径）自动降级 `display:none` 露出封面；弹窗 video `controls=true / err=null / ready_attr=1`。
  12. 数据库已有数据不再灌默认作品（用户反馈「数据库有文件了，不要覆盖默认的数据进去」）：原 `seed_if_empty` 名为 if-empty 实为按标题逐条补缺，删掉默认作品后重启会被重新灌回。改为仅当 `works` 表完全为空时才灌种子作品并回填组图；`settings` 默认值仍只补缺失 key、不覆盖用户已改值。Chromium 未参与此项，用真实 sqlite 验证：删除 2 个种子作品后重启，作品数保持 17、被删作品未回来。
  13. 上传进度可见（用户截图「要看到进度」）：批量上传原先只有「已上传 N 个文件，正在处理…」纯文字，无进度条。新增 `total`/`current` signal：上传时写入总数，逐阶段更新当前文件与阶段（读取中/上传中/读取时长/生成封面），`done` 每完成一个递增；进度条百分比用 `use_memo` 派生（**坑**：写成普通 `let pct` 只算一次，进度条永远停在 0%，必须 memo 化才会随 signal 更新）。UI 显示「正在处理 X / Y 个文件」+ 百分比 + 进度条 + 当前文件名。Chromium 用 6 个大视频验证 observer 捕捉到 `width:0% → 16%`，确认进度推进。
  14. 首页加载性能优化（用户反馈「上传图片和视频之后首页加载很慢」）：图片本就已 `loading=lazy` + `decoding=async` + 区块 `content-visibility`，瓶颈是上一轮的视频卡片全部 `autoplay` 并发加载/解码。改为懒加载：卡片 video 的 src 存到 `data-src`，`IntersectionObserver`（rootMargin 200px）在进入视口才赋 src 并 play，离开视口 pause；弹窗 video 不带 `data-lazy` 仍立即播放。Chromium 单元验证：注入离屏 video `hasSrc:false/readyState:0`，`scrollIntoView` 后 `hasSrc:true/readyState:4/videoWidth:960`。
  15. 后台上传/分组逻辑清晰化（用户反馈「上传逻辑和分类逻辑优化，要清晰点」「不能快速选择图片进行批量分组」）：① 两个入口职责分明——顶栏「手动添加」（AddWorkModal，纯路径录入，删掉只填 key 不上传的误导文件框，标题/说明注明用「上传文件」传本地文件）与「上传文件」（BatchUploadModal，选/拖本地文件），文案对齐；② 新增 `bulk_set_category` API + DB 单事务方法，批量工具条加「分类标签输入 + 设为分类」按钮，选中作品可一键批量分组；③ 手动添加的 duration 不再硬编码 `02:00`。
  16. 本地存储支持（用户「添加本地存储支持」→ 明确为「后台存储方式选择」）：把原「S3 对象存储配置」面板重构为「存储配置」二选一——**本地存储**（真实可用、默认，文件存服务器 uploads 目录随数据卷持久化）与 **S3 对象存储**（配置可保存但上传对接未实现，明确标注）。新增设置 `storage_backend`（默认 local）、server fn `storage_status()` 返回本地存储真实状态（目录/文件数/占用字节），面板本地卡片显示实时状态；删除假的「测试连接·连接正常」反馈（S3 从未真正连通，不再误导）。`upload_asset` 按 `storage_backend` 分支：local 照常写 uploads；非 local 直接报明确错误，避免静默写本地却假装 S3。顺手删除失效的 `Icon::Sync`。后续用户反馈 S3 表单上方的红字警告碍眼（截图文字被选中），按用户要求删除该常驻红字；S3 表单保留可编辑、数据库配置不动，真正上传时仍由 `upload_asset` 的运行时错误明确提示。Chromium 验证：切到 S3 显示表单无红字、切回本地表单隐藏且状态同步。
  17. 存储切换状态不同步 bug（用户截图：顶栏徽章显示「本地存储·可用」但上传报「当前为 S3 模式」）：根因是切换只写了数据库、没有刷新顶栏的 settings 缓存；且 `use_signal(|| cfg.get(...))` 只在组件首次挂载读一次 cfg，缓存与数据库双重不一致。修复为单一数据源：切换按钮 await `save_settings` 成功后调用 `on_changed`（= 父组件 `settings.restart()`）刷新 cfg；StoragePanel 的 backend 只从 cfg 读取、不再本地 set；调用处用 `key="storage-{backend}"` 让组件随后端值重建、signal 重新初始化。顶栏徽章与面板同源 cfg，切换后同步刷新。
  18. 后台上传逻辑重构（用户「上传逻辑不好用，要清晰明了」+ 审计其他后台功能）：① 顶栏「手动添加」「上传文件」两个按钮合并为单个「添加作品」；② `AddWorkModal` 重写为双 Tab（默认「上传文件」+「手动录入」）；③ 上传改为**一步式**——选/拖文件后 `upload_and_commit` 自动上传+抓帧+时长探测+直接 `bulk_create_works` 入库并关闭弹窗，删除二次「保存」按钮和 `BatchUploadModal`；上传 Tab 接受 mp4/webm/ogg/m4v；④ 顺手修审计发现的问题：作品表格「分类标签」列被挤成竖排（加 `w-24 whitespace-nowrap`、与「存储路径」列一并在 md 以下隐藏）、表头「存储位置 (S3)」改「存储路径」、DisplayPanel 保存后补 `on_changed` 刷新预览（原先保存不刷新）。

  19. 分类标签下线 + 照片组两级预览（用户「分类标签没什么用，去掉」「分组照片点击之后展开缩略图显示全部，再点击就放大观看」）：① 后台作品表格「分类标签」列与批量设分类工具条、AddWorkModal/手动录入里的分类字段全部移除，`Work.category` 字段与 DB 列保留但写入空串，避免破坏历史数据；② showcase 详情弹窗派生 `(w, gallery, total, idx, current)`，多图照片先显示缩略图墙，点某张设 `photo_index` 并置 `lightbox=true` 放大，放大视图提供「‹ 全部」返回缩略图墙；单图与视频保持直接放大。注意：替换弹窗时曾误删文件末尾的 `Section` 组件，已从 `git show HEAD:src/pages/showcase.rs` 恢复。

  20. 自动分片上传（用户截图 Cloudflare `413 Payload Too Large`，明确选择「自动分片上传」）：根因是 Cloudflare 免费版单请求体约 100 MB，`upload_asset` 把整个文件经 CBOR 塞进一个请求，视频稍大就被边缘节点拦截，根本到不了应用。① 新增两个 server fn：`upload_chunk(upload_id, index, total, bytes)` 把每片写到 `uploads/.chunks/<uid>/NNNNNN.part`（`upload_id` 白名单化为字母数字/-/_，防路径穿越；非 local 后端直接拒绝），`finalize_upload(upload_id, name, total)` 按序读回所有分片拼成目标文件、校验类型与总大小（视频 2 GB / 图片 12 MB）、清理临时目录，返回 `uploads/<stamp>-<stem>.<ext>`；② 前端 `upload_and_commit` 按 `CHUNK_BYTES = 8 MB` 自动判断：≤8 MB 仍走 `upload_asset` 单请求，>8 MB 逐片 `upload_chunk` 后 `finalize_upload`；8 MB 远低于反代上限且服务端 `DefaultBodyLimit` 已是 300 MB；③ 进度条改按**字节**推进（新增 `pct: Signal<usize>`，每片上传后按 `已发字节/总字节` 更新），大文件每片都会推进进度，不再像以前那样整文件完成才跳一格；当前阶段文案显示「上传分片 i/n」；④ `upload_id` 用浏览器 `crypto.randomUUID()`（回退时间戳+随机数），既避免会话间覆盖，也让位于公开 `/uploads` 下的临时分片目录不可猜。服务端/客户端 check 与 release 构建通过。Chromium 端到端验证（本地 8899 /portfolio 子路径）：10.7 MB 图片录到「上传分片 1/2」且作品数 12→13，服务器落盘 11,224,606 字节与源文件一致、`.chunks` 已清空；5 MB 小图无分片日志、走单请求；9 MB WebM 录到「上传分片 1/2 → 2/2 → 合并分片 → 正在写入作品集」且作品数 13→15。多图弹窗：点卡片出现「共 3 张 · 点击缩略图放大观看」缩略图墙，点第 2 张进入放大视图并出现「‹ 全部」，点返回回到缩略图墙。**部署坑**：`cargo build --release` 不会刷新客户端产物，必须先 `dx build --platform web --release --no-default-features --features web`，再把 `target/dx/mediahub/release/web/public` 复制到 `target/release/public`，最后重新 `cargo build --release`，否则 SSR 仍引用旧 hash 的 wasm/JS。

  21. 超大文件流式读取 + 并发上传 + 大文件提醒（用户「超过800mb 怎么办呢」选流式+压缩提醒、「上传好卡 好慢 优化」）：① Dioxus 0.7 的 `read_bytes()` / `byte_stream()` 源码明确写「read the entire file into memory as a single chunk」，800MB 文件会在 wasm 里撑出约 1.6GB 峰值（Bytes + to_vec 双份拷贝），还没上传就崩。新增 `read_file_chunk`：wasms 端把 `FileData::inner()` downcast 成 `web_sys::File`，用 `slice_with_f64_and_f64(start,end)` + `array_buffer()` 每次只读 8MB 进 wasm，内存峰值降到约 24MB；非 wasm 端留占位函数只过类型检查。Cargo.toml 按 wasm32 target 加 `web-sys(Blob,File)` / `wasm-bindgen-futures` / `js-sys`。② 分片从串行改 4 路并发（`futures_util::StreamExt::for_each_concurrent(4)`）：100 片串行的网络往返延迟叠加是「卡」的根因，并发把往返压到约 1/4；每片写独立 .part 文件无需加锁；用 `Rc<Cell>` 汇总字节数，只在百分比整数值变化时 `pct.set()` 减少重渲染。③ 选中单个文件 >200MB 显示温和提醒（不阻止上传），建议 H.264 压到 150MB 内加快首页加载。④ 后台 `ImageGroupEditor` 按用户「照片分组优化」选的拖拽排序+一键设封面：缩略图 `draggable=true` + dataTransfer 传索引，drop 时 remove/insert 并重算 cover；非封面图加「设为封面」按钮直接移到第 0 位；封面图边框高亮，底部保留 ‹×› 按钮作为移动端后备，并补一行操作说明。Chromium 验证：120MB 视频约 8 秒传完、进度按 4 片一批推进、落盘 125,829,120 字节与源文件一致、`.chunks` 清空；205MB 视频显示压缩提醒且落盘 214,958,080 字节一致；「设为封面」点击后封面路径与组图顺序同步变化；合成 DragEvent 拖第 3 张到第 1 张，组图顺序按预期改变（工具原生 drag 不发 drop 事件，故用合成事件验证 handler 逻辑）。

  22. 原生二进制上传 + 真实进度 + 照片组展示优化（用户「上传好慢，不管在哪里上传都要能看到上传进度，优化上传，使上传流畅，优化后台设置选项，逻辑清晰，功能好用」）：
      ① 速度根因：上传走了 server function 的 JSON 参数，`Vec<u8>` 被序列化成数字数组，8 MB 分片膨胀到约 30 MB，还要在 wasm/SSR 两端编解码。新增 `src/upload_server.rs`，改为 axum 原生路由 `PUT /api/upload/file`、`PUT /api/upload/chunk/{uid}/{index}/{total}`、`PUT /api/upload/abort/{uid}`，请求体直接流式落盘；保留 HMAC Cookie 鉴权、类型/大小校验与分片白名单，临时分片放在 `uploads` 同级的 `.upload_chunks`，不通过静态服务暴露。
      ② 新统一上传器 `src/upload.rs`：`XmlHttpRequest.upload.onprogress` 读取真实上行字节，按 120 ms 节流刷新 UI；大文件自动分片（默认 8 MB，可配 4/8/16 MB）、默认 6 路并发（可配 3/6/9）、失败自动重试 2 次；进度展示已传/总量、速度、预计剩余、当前文件与整批文件序号。所有入口（头像、添加作品批量/拖拽、照片分组、编辑作品分组图）共用 `UploadStatus` + `UploadProgressCard`；上传中禁止关闭弹窗/切换 Tab/重复选择，避免组件卸载取消任务留下残留分片。
      ③ 后台「存储与上传」重做：本地存储状态显示真实目录、文件数、占用、临时分片，可一键清理残留；新增上传性能设置（分片大小/并发数）并持久化；S3 明确标注未接入，不再让用户误以为已可直传。
      ④ 照片组展示重做：去掉单独的封面大图，整组照片改为统一 4:3 的联系表（contact sheet）网格；缩略图用同一张图模糊铺底 + `object-contain` 完整显示，竖图/宽图都不裁切主体，也不会留下大片生硬白边。卡片底部显示文件名与拖拽把手，操作区提供「设为封面 / 前后移动 / 移除」，第一张带「封面」角标与主色描边；头部新增「预览全部」。点击任意缩略图打开大图预览（左右切换、设为封面、`z-[60]` 覆盖编辑弹窗），仍支持拖拽排序。上传中锁定添加、排序、删除与手动路径编辑，避免与逐张回填的组图路径互相覆盖。公开页照片卡新增「N 张」角标，详情缩略图墙同样改为 4:3 模糊铺底 + 完整主体显示，带「封面」标记、序号与悬停「放大」，打开后放大观看。
      ⑤ 验证：server/wasm check、release wasm + release server 构建通过；真实 Chromium 在 release 产物上验证 9 MB 图片自动切成 2 片、两片并发 PUT、进度到 100%、`.upload_chunks` 归零；照片分组 3 张种子图 + 上传 1 张后显示 4 张且封面/排序正常；公开页照片卡角标、3 张缩略图墙、放大视图与「‹ 全部」返回均正常；后台编辑弹窗的 4:3 联系表、文件名/拖拽把手/封面角标/「预览全部」也已复核；头像与添加作品上传入口沿用同一进度卡。修复了小文件 `onprogress` 把绝对字节当增量导致进度虚高的问题（改为 `seen` 差值），并在 finalize 失败时同时清理目标文件与临时分片。

  23. 视频系列 / 作品排序 / 播放卡顿与缓存（用户「视频组功能」选「首页按视频系列分组」、「排序功能」、「播放卡顿优化」、「设置缓存加快前端显示」、「预览的左上角全屏和全部不要」）：
      ① 新增 `works.series` 列（旧库启动时自动 `ALTER TABLE`），`Work.series` 贯穿 API/DB。后台「添加作品」上传 Tab 可填「视频系列（可选）」，本批视频统一归入；手动录入与编辑弹窗（仅视频）也可设置；作品表格新增「排序」列（↑/↓，按全表 sort_order 重排），并支持选中多个视频后「归入系列」批量设置。
      ② 首页视频区按 series 分组：顶部系列 tabs（全部 / 各系列 / 其他视频）切换，卡片左上角显示系列名；未设置系列的视频归入「其他视频」，其他系列保持作品排序中的首次出现顺序。切换系列时轮播 offset 归零并夹紧，避免空白网格。
      ③ 播放卡顿与「不点击不播放」：首页视频卡片改为纯静态封面（封面图 + 播放图标），不再渲染卡片 `<video>`，因此没有悬停/可见即自动播放，也不会为封面预取视频；只有用户点击卡片后，弹窗里的 `<video controls autoplay>` 才加载并播放。此前「同屏只播放一个」的 IntersectionObserver/悬停策略及对应 CSS/JS 一并移除，进一步降低首页解码与带宽占用。
      ④ 预览弹窗移除左上角「全屏」与「‹ 全部」按钮；多图仍从缩略图墙点入放大，关闭按钮保留。
      ⑤ 缓存：新增 axum 中间件按路径分级设置 Cache-Control——`/uploads` 与 `*-dxh*.js/.wasm` 一年 immutable；`app.css`/`fonts.css` no-cache 回源验证；图片/字体 1~7 天；HTML 与 `/api/*` no-store，保证后台设置即时生效且不会被旧页面缓存挡住。
      ⑥ 页脚联系方式改为只拼接非空项，并加 `min-w-0 break-all`，修复长微信/邮箱在窄屏把「邮箱」挤出可视区域的问题。
      ⑦ 验证：release 产物 + Chromium 确认首页视频区 0 个 `<video>`、首屏 0 个 mp4 请求；点击卡片后弹窗只加载并播放这一路视频；「全屏」「‹ 全部」不再出现，关闭按钮与照片左右切换正常；系列 tabs 切换后数量/卡片正确；`curl -I` 确认 app.css `no-cache`、HTML `no-store`、`/uploads` immutable、Range 返回 206。
  24. 大图自动压缩（用户上传 12 MB+ 图片报错后问「自动压缩？」）：`upload.rs` 新增浏览器端压缩——图片超过 12 MB 时用 `<img>` 解码 + canvas 逐级缩到 2560/2048/1600 长边并输出 WebP，直到小于 12 MB；GIF 明确提示不压缩以免丢动画。压缩后的字节复用 `PUT /api/upload/file` 直传，进度仍按原始大小映射。头像、添加作品、照片分组、编辑作品均走统一上传器，因此全部生效；后台文案与 README 同步说明。

  25. 媒体性能、缓存与清理批次（用户选定「服务端缩略图/响应式加载、gzip/安全头、孤儿上传清理、视频转码/faststart」四项，并补全照片系列与同类型排序）：
      ① 服务端缩略图：新增 `src/thumbs.rs` 与 `/thumbs/{width}/{*path}`，只处理本地 `uploads/`、`assets/img/` 下的 jpg/jpeg/png/webp；宽度白名单 320/480/640/960/1280/1600；读取时按 EXIF 方向校正、透明区域压白底，统一输出 JPEG。缓存放 `<upload_dir>/../.thumb_cache`，ETag + 304，`Cache-Control: public, max-age=604800`；GIF（保留动画）、AVIF、SVG、远程 URL 一律回退原图。前端卡片、头像、后台作品列表、照片组缩略图墙、弹窗大图、封面预览统一用 `thumb()`/`thumb_srcset()`。验证：480 宽缩略图 51,978 B（原图 89,998 B），重复请求 304，非法宽度 400，GIF 回退 200 `image/gif`，路径穿越 404；`/portfolio` 子路径下 `/portfolio/thumbs/...` 正常。
      ② 视频优化队列：新增 `src/video.rs`，检测到 `ffmpeg` 才启动后台 worker；已是 H.264/AAC 的只 `-c copy -movflags +faststart` 重排，其他编码转 H.264/AAC、高度上限 1080p（`libx264 -preset veryfast -crf 23`），ffprobe 60 秒、转码 4 小时超时；输出同目录 `<原文件名>.web.mp4`，原文件保留，未完成/失败/未装 ffmpeg 时公开页回退原文件。临时文件独立到 `<upload_dir>/../.transcode_tmp`，启动时清理，不再与上传分片混用。后台可开关、刷新状态、重试失败；统计只计本地 `uploads/%` 视频，避免远程种子路径被误报为待处理。验证：MP4 remux 与 WebM 全转码均写入 `done`，`moov` 在 offset 36、早于 `mdat`，确认 faststart；公开页弹窗实际加载 `uploads/test.webm.web.mp4`。
      ③ 压缩与安全头：`tower-http` 同时启用 gzip/brotli，只压缩文本/JS/WASM/JSON 且 ≥512 B；实测 HTML、JS、WASM、CSS 返回 `content-encoding: br`，gzip 回退正常，图片/视频不压缩。新增 nosniff、Referrer-Policy、X-Frame-Options、Permissions-Policy、COOP 与 CSP；CSP 放行 Dioxus 的 inline/eval/WASM，以及 same-origin/blob/https 媒体。根路径与 `/portfolio` 子路径均用 Chromium 验证 hydration、缩略图与视频弹窗，console 无错误。
      ④ 孤儿上传清理：新增 `src/storage.rs`，只扫描 `uploads/` 中超过 24 小时、未被 `works.image/images/s3_key/video_optimized` 引用、且非分片/转码临时文件的上传；先展示数量、占用与前几个文件名，用户确认后重新扫描再删除，并清空 `.thumb_cache`。验证：造一个 2 天前的 `orphan-old.jpg`、一个新文件和一个被作品引用的文件，扫描只报 1 个 87.9 KB；确认后仅删除旧孤儿，新文件与引用文件保留，缩略图缓存归零。
      ⑤ 照片系列与排序：`bulk_set_series` 去掉 `media_type='video'` 限制，照片也可批量归入系列；首页照片区按系列分组（「其他照片」固定最后），卡片左上角显示系列名，后台批量工具条对照片同样可用。排序改为只与同类型的前/后一项交换，再按全局顺序重编号，视频与照片各自的相对顺序对应首页区块；后台只有同类型第一/最后一项禁用上移/下移，搜索或「精选」筛选下隐藏排序（精选为跨类型混合视图）。验证：4 个单元测试（gallery/meta_line/move_work/bulk_set_series）通过；Chromium 点击照片「上移/下移」后数据库照片顺序变化、视频相对顺序不变；照片系列 tab 切换与卡片内容一致。
      ⑥ 预览错位修复：`Work::gallery()` 统一把封面排到第一并去重，保证卡片封面与弹窗首图一致；轮播卡片补 `key`，避免「查看更多」改变 offset 后 Dioxus 复用旧节点导致点击内容与预览不符；弹窗每次打开重置 `photo_index`，多图先缩略图墙再放大；`meta_line()` 跳过「—」占位，修复卡片出现「— · 年份」。Chromium 验证：轮播到末尾点击测试视频只加载对应优化视频；多图「美术馆光影」缩略图墙第 2 张放大为 `photo_arch_2.jpg`；关闭后再开「商业棚拍静物」不会残留上一组图片。
      ⑦ 验证与部署：server/wasm `cargo check`、4 个单测、`dx build --release` + `prepare-assets.py` + `cargo build --release` 均通过；使用真实 ffmpeg/ffprobe 6.0 静态二进制验证 MP4/WebM；release 服务器在根路径与 `/portfolio` 子路径下用 curl + Chromium 验证缩略图、压缩、安全头、视频弹窗和照片系列/排序。Docker runtime 增加 `apk add --no-cache ca-certificates ffmpeg`；本机无系统 ffmpeg，未在容器内重复验证镜像构建。

  26. 首页邮箱偶发不显示 / 标签栏头像更新不及时（用户反馈）：
      ① 设置保存改为单事务：`Database::set_settings()` 一次写入所有表单字段，公开页不会在后台保存过程中读到只更新了一半的联系方式。
      ② 公开页设置增加会话缓存：`PUBLIC_CFG_CACHE` 记住最后一次成功结果；重新拉取或页面切换时先继续渲染旧值，邮箱/电话不再因请求间隙消失。回到标签页（`focus` / `visibilitychange`）时自动重新拉取设置，后台改邮箱、电话、头像后无需整页刷新。
      ③ favicon 改为动态路由 `/favicon`（兼容 `/favicon.ico`）：读取后台当前头像并 307 到 320px 缩略图（GIF/AVIF/SVG 回退原图，远程 URL 直接跳转），模板首屏即使用它，不再先显示默认头像。设置接口附带 `avatar_version`（本地文件大小 + mtime，远程 URL 哈希），前端换头像后把版本拼到 `/favicon?v=...`，浏览器会重新请求图标。
      ④ 模板与子路径：`prepare-assets.py` 输出 `__BASE__/favicon`，`entrypoint.sh` 同时替换 `index.html` 与 `fonts.css` 的 `__BASE__`，根路径和 `/portfolio` 都能正确加载。
      ⑤ 后台表单初始化保护：基础信息、展示设置、存储设置只在 `get_settings` 成功返回后渲染；读取期间显示占位/重试，避免表单先用空值初始化，用户只改一项保存时把邮箱、电话、头像覆盖成空字符串。
      ⑥ 验证：Chromium/CDP 在首页打开时直接改测试库邮箱，派发 `focus` 后页脚从 `hewoody@foxmail.com` 更新为 `check-me@example.com` 并成功恢复；改头像后 favicon `href` 变为 `/favicon?v=7945...`，`/favicon` 307 到 `/thumbs/320/assets/img/avatar.jpg`（6,935 B JPEG）。`/portfolio` 子路径下 favicon 跳转到 `/portfolio/thumbs/320/...`，页面无 console 错误；后台登录、读取 6 个基础字段、改头像/邮箱、保存并预览作品集流程通过。新增 `set_settings` 事务单测后 5 个单测通过，`cargo check` server/wasm、release wasm + server 构建均通过。

  27. 上传可控性与性能收尾（用户「上传部分还是不是很好用」）：
      ① 新增 `UploadHandle`：`cancel()` 中止全部在途 XHR，分片上传另发 `/api/upload/abort/{uid}` 清理临时目录；进度条出现「取消上传」按钮，取消后状态显示「上传已取消」而非失败，弹窗可立即关闭。每次新批次 `reset()`，取消后仍可重新上传。取消期间已上传但未入库的文件不写入作品集，由孤儿清理兜底。
      ② 上传前校验格式、空文件与体积上限（视频 2 GB、GIF 12 MB），逐条列出被跳过的文件；批量中单个失败不再 `break`，其余文件继续处理，结束后汇总「N 个文件未加入作品集：原因」。部分成功时刷新作品列表但保留弹窗，进度文案改为「部分文件已加入作品集」，避免误报「上传完成」；全部成功才自动关闭。
      ③ 小优化：`upload_id` 改为 wasm 内直接生成，去掉每个大文件一次 `dioxus eval` 往返；视频时长与首帧封面合并为一次 `<video>` 解码（原先探时长、抓封面各加载一遍视频）。
      ④ 验证：server/wasm `cargo check`、`clippy --all-targets` 零警告、6 个单测通过；release wasm + server 构建通过。真实 Chromium 在 release 产物上验证：非法 .txt 在选择后立即得到格式提示且作品数不变；合法图片 + 非法文本混合上传后作品数 12→13、弹窗保留并显示逐项失败原因；300 MB 视频分片上传中点击取消后状态为「上传已取消」、作品数不增加、`.upload_chunks` 归零；取消后重新上传合法图片成功入库；浏览器 `MediaRecorder` 生成的 WebM 上传后 `image` 为真实 `*-poster.jpg`，合并解码路径生效。

  28. 后台素材库第一阶段：分组管理与去手动录入（用户「分组逻辑优化」「改为更现代化的后台素材管理，去掉手动录入」）：
      ① 系列分组：新增 `bulk_clear_series` / `rename_series` 两个服务端接口与 DB 单事务方法；作品列表新增「按系列筛选」下拉（按首页 tab 首次出现顺序、带数量），筛选后可整组重命名/合并到已有系列、确认后移出整个系列，选中作品也可一键「移出系列」。批量工具条展示已有系列快捷按钮，避免手打产生重复组。筛选系列时禁用行内排序（全局 sort_order 在子集内没有意义）。
      ② 素材库视图：WorksPanel 默认卡片网格，可切换密集列表；卡片显示缩略图、类型/时长/张数、系列、精选状态，支持勾选、全选当前结果与编辑，批量操作条两种视图共用。多图路径解析统一去重（`parse_paths`），避免联系表重复。
      ③ 上传入口：`AddWorkModal` 去掉「手动录入」Tab 与只填路径不上传的表单；新增可预览、可去重、可单项移除、可清空的上传队列，点「开始上传」后统一走原有分片/进度/取消链路。历史手动录入作品保留，仍可在编辑弹窗修改路径。
      ④ 验证：server/wasm `cargo check`、`clippy --all-targets` 零警告、8 项单测通过；release wasm + server 构建通过。Chromium 在 release 产物上验证：默认卡片网格 13 项、可切换回表格；上传弹窗无「手动录入」，加入 2 个文件后队列显示「待上传 2 个文件」，移除非法文件后开始上传，作品数 12→13；批量归入「测试系列」后筛选下拉出现，重命名为「新系列」后数据库与下拉同步，「移出整个系列」确认后 13 项全部回到未分组。

  29. 后台素材库第二阶段（用户「做」）：
      ① 系列工作台：WorksPanel 内容区改为「左侧系列栏 + 右侧素材区」。侧栏列出全部 / 未分组 / 各系列（带数量），点击筛选；网格卡片与表格行都可拖拽，放到系列项即调用 `bulk_set_series`，放到「未分组」即 `bulk_clear_series`。若被拖素材在已选集合内，整批选中项一起归组。
      ② 编辑抽屉：`EditWorkModal` 从居中弹窗改为右侧全高抽屉（宽 `min(1100px,94vw)`），新增 `mh-drawer-in` 滑入动画并在 reduced-motion 下关闭；照片分组、封面与保存逻辑保持原样。
      ③ 分页：网格与表格共用每页 24 项，筛选/搜索/翻页时重置到第一页，全选只作用于当前页；底部显示「第 X / Y 页 · 共 N 项」。
      ④ 验证：server/wasm `cargo check`、`clippy --all-targets` 零警告、8 项单测、release wasm + server 构建通过。Chromium 在 32 项测试库上验证：侧栏显示「批量系列 · 20」，分页显示「第 1 / 2 页」，翻页/回翻正常；把未分组卡片拖到「批量系列」后该组 20→21，反向拖回 21→20；点「编辑」后抽屉 `mh-drawer-in` 宽 1100px、贴右、`h3` 为「编辑素材」。

  30. 后台素材库第三轮：触底加载与编辑校验（用户「继续」）：
      ① 用渐进加载替换分页：初始渲染 24 项，`IntersectionObserver` 观察 `#mh-asset-sentinel`，进入 320px 预取区就追加一页；SSR 或未触发观察器时保留「加载更多」按钮。筛选、搜索与系列切换时把可见数重置为 24，「全选」只作用于已渲染项。wasm 下才注册观察器，server 构建无未使用变量警告。
      ② 编辑抽屉字段校验：新增 `EditValidation`（标题 / 系列长度 / 封面路径），保存前校验并就地显示错误；封面允许 `assets/`、`uploads/`、`/` 与 `http(s)://` 前缀，空标题与超长系列名会被拦下。字段再次编辑后清除提示：清除逻辑用 `peek()` 读取校验信号，避免把自身登记为 effect 依赖而立刻抹掉错误。
      ③ 验证：server/wasm `cargo check`、`clippy --all-targets` 零警告、9 项单测（新增校验单测）、release wasm + server 构建通过。Chromium 在 32 项库上验证：首屏「已显示 24 / 32 项」，滚动到底自动变为 32 / 32；筛选到 12 项后回全部又回到 24 / 32；抽屉中清空作品名称点保存后出现「请填写作品名称」，重新输入后提示消失。

  31. 后台易用性 P0（用户「开始」）：
      ① 键盘操作：`AdminPage` 注册一次全局 keydown，ESC 点击 DOM 中最后一个 `[data-mh-esc-close]`（上传弹窗、编辑抽屉、大图预览、确认框的关闭/取消按钮）；`[data-mh-drawer]` 内 Tab 循环，打开时自动聚焦第一个输入框。
      ② 上传体验：新增 `enqueue_upload_files()`，文件入队时就调用 `split_uploadable()` 过滤并即时列出被拒原因；上传弹窗的系列输入展示已有系列 chip（与批量工具条共用 `series_counts()`），避免手打产生重复组。
      ③ 选择与反馈：全选按钮明确为「全选已加载 N 项」，并新增「全选全部 N 项」（网格工具栏与表格表头都有）；系列归组/重命名/移出/批量清空成功后显示 `Toast`，2.2 秒后由浏览器定时器自动消失。
      ④ 验证：server/wasm `cargo check`、`clippy --all-targets` 零警告、9 项单测、release wasm + server 构建通过。Chromium 实测：全选 32 项后批量移出系列出现「已移出系列」并在 2.2 秒后消失；上传弹窗显示「测试系列 · 5」chip，加入 `.txt` 后立刻出现「格式不支持」且未进队列；ESC 可关闭上传弹窗与无改动抽屉，脏抽屉第一次 ESC 弹确认、第二次 ESC 取消确认且抽屉保留。

---

## E. 验证已通过的部分（对照基准）

- 公开页：9 张作品卡片、2 个区块标题/计数、页头导航、页脚联系方式、详情弹窗（图片 + 视频条 + 参数/年份/描述）—— 结构与数据正确。
- 后台：侧栏 4 个面板导航与标题联动、作品表格 6 列、精选开关、删除、类型筛选、作品数量 chip、基础信息/展示设置/S3 配置三个表单及保存 —— 结构与持久化正确。
- 登录：账号密码校验、签名 Cookie、会话探测、退出。
- 防爆破：3 次失败触发 60 秒封禁并递增，成功登录清零，模糊错误提示。
- 子路径：`/portfolio/`、静态资源、`/portfolio/api/*` 全部可用，`/portfolio` 307 跳转。
- 批量/视频：批量上传、拖拽上传、默认文件名标题、视频时长探测、真实首帧封面、首页真实画面播放与解码失败降级、弹窗原生播放均通过 Chromium 验证；照片卡片未被视频逻辑误伤。
- 数据：数据库已有作品时重启不再回灌被删的默认作品。
- 编译：server 与 wasm 两端 check/debug/release 全通过。
