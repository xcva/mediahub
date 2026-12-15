#!/usr/bin/env python3
"""构建后处理：合并静态资源，产出「路径无关」的根路径模板。

运行时由 entrypoint.sh 按 BASE_PATH 改写模板，实现一次构建、任意子路径部署。
因此这里刻意保留占位符，不做子路径替换：
  - index.html 资源路径统一为 /assets/...（根路径）
  - index.html 注入 <meta name="DIOXUS_ASSET_ROOT" content="__BASE_PATH__">，运行时填值
  - fonts.css 的 __BASE__ 占位符原样保留，运行时替换
"""
import sys, shutil, os

src_public = sys.argv[1] if len(sys.argv) > 1 else 'target/dx/mediahub/release/web/public'
out_dir = sys.argv[2] if len(sys.argv) > 2 else 'runtime/public'
repo = os.getcwd()

if os.path.exists(out_dir):
    shutil.rmtree(out_dir)
shutil.copytree(src_public, out_dir)

# 合并自有静态资源（CSS、图片、字体）到 public/assets
dst_assets = os.path.join(out_dir, 'assets')
os.makedirs(dst_assets, exist_ok=True)
shutil.copy(os.path.join(repo, 'assets', 'app.css'), os.path.join(dst_assets, 'app.css'))
# fonts.css 保留 __BASE__ 占位符，由 entrypoint 运行时替换
shutil.copy(os.path.join(repo, 'assets', 'fonts.css'), os.path.join(dst_assets, 'fonts.css'))
# 字体文件
font_dst = os.path.join(dst_assets, 'fonts')
os.makedirs(font_dst, exist_ok=True)
for f in os.listdir(os.path.join(repo, 'assets', 'fonts')):
    shutil.copy(os.path.join(repo, 'assets', 'fonts', f), os.path.join(font_dst, f))
img_dst = os.path.join(dst_assets, 'img')
os.makedirs(img_dst, exist_ok=True)
for f in os.listdir(os.path.join(repo, 'assets', 'img')):
    shutil.copy(os.path.join(repo, 'assets', 'img', f), os.path.join(img_dst, f))

# Dioxus CLI 产物里的资源路径形如 /./assets/...；统一改成根路径 /assets/...
# （运行时 entrypoint 再按需加 BASE_PATH 前缀）
idx = os.path.join(out_dir, 'index.html')
html = open(idx, encoding='utf-8').read()
html = html.replace('<title>dioxus | ⛺</title>', '<title>作品集</title>')
html = html.replace('/./', '/')
for root, _dirs, names in os.walk(out_dir):
    for name in names:
        if not name.endswith('.js'):
            continue
        js_path = os.path.join(root, name)
        js = open(js_path, encoding='utf-8').read()
        if '/./' in js:
            open(js_path, 'w', encoding='utf-8').write(js.replace('/./', '/'))

# 注入本项目的 CSS 与运行时可填的 base path meta。
# meta 的 content 用占位符，entrypoint 启动时替换为实际 BASE_PATH。
css_link = '<link rel="stylesheet" href="/assets/app.css">'
fonts_link = '<link rel="stylesheet" href="/assets/fonts.css">'
# favicon 走动态路由：首屏就返回后台当前头像，后台换头像后前端再带版本号改写。
# __BASE__ 与 fonts.css 一样由 entrypoint 按 BASE_PATH 替换。
favicon_link = '<link rel="icon" id="mh-favicon" href="__BASE__/favicon">'
base_meta = '<meta name="DIOXUS_ASSET_ROOT" content="__BASE_PATH__">'
inject = f'{base_meta}\n        {favicon_link}\n        {css_link}\n        {fonts_link}'
if 'DIOXUS_ASSET_ROOT' not in html:
    html = html.replace('<head>', f'<head>\n        {inject}', 1)
open(idx, 'w', encoding='utf-8').write(html)
print(f'prepared path-agnostic template at {out_dir}')
