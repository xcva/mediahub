#!/usr/bin/env python3
"""构建后处理：合并静态资源 + 根据 BASE_PATH 重写 index.html 资源路径并注入 meta。"""
import sys, shutil, re, os

base = os.environ.get('BASE_PATH', '').strip().strip('/')
prefix = f'/{base}' if base else ''
src_public = sys.argv[1] if len(sys.argv) > 1 else 'target/dx/mediahub/release/web/public'
out_dir = sys.argv[2] if len(sys.argv) > 2 else 'runtime/public'
repo = os.getcwd()

if os.path.exists(out_dir):
    shutil.rmtree(out_dir)
shutil.copytree(src_public, out_dir)

# 合并自有静态资源（CSS、图片、字体）到 public/assets
dst_assets = os.path.join(out_dir, 'assets')
os.makedirs(dst_assets, exist_ok=True)
for f in ['app.css']:
    shutil.copy(os.path.join(repo, 'assets', f), os.path.join(dst_assets, f))
# fonts.css：把 URL 占位符替换为实际 base path 后写入
fonts_tpl = open(os.path.join(repo, 'assets', 'fonts.css'), encoding='utf-8').read()
open(os.path.join(dst_assets, 'fonts.css'), 'w', encoding='utf-8').write(
    fonts_tpl.replace('__BASE__', prefix)
)
# 字体文件
font_dst = os.path.join(dst_assets, 'fonts')
os.makedirs(font_dst, exist_ok=True)
for f in os.listdir(os.path.join(repo, 'assets', 'fonts')):
    shutil.copy(os.path.join(repo, 'assets', 'fonts', f), os.path.join(font_dst, f))
img_dst = os.path.join(dst_assets, 'img')
os.makedirs(img_dst, exist_ok=True)
for f in os.listdir(os.path.join(repo, 'assets', 'img')):
    shutil.copy(os.path.join(repo, 'assets', 'img', f), os.path.join(img_dst, f))

# 重写 Dioxus CLI 生成的 /./ 资源路径。
# index.html 里是 src="/./" / href="/./"；JS 里是 module_or_path:"/./assets/..."。
# 子路径部署时两者都必须带 BASE_PATH，否则 WASM 会从站点根目录 404。
idx = os.path.join(out_dir, 'index.html')
html = open(idx, encoding='utf-8').read()
html = html.replace('<title>dioxus | ⛺</title>', '<title>作品集</title>')
html = html.replace('src="/./', f'src="{prefix}/').replace('href="/./', f'href="{prefix}/')
for root, _dirs, names in os.walk(out_dir):
    for name in names:
        if not name.endswith('.js'):
            continue
        js_path = os.path.join(root, name)
        js = open(js_path, encoding='utf-8').read()
        if '/./' in js:
            open(js_path, 'w', encoding='utf-8').write(js.replace('/./', f'{prefix}/'))
# 注入 base path meta（客户端 wasm 的 base_path() 读取）
css_link = f'<link rel="stylesheet" href="{prefix}/assets/app.css">'
fonts_link = f'<link rel="stylesheet" href="{prefix}/assets/fonts.css">'
inject = f'{css_link}\n        {fonts_link}'
if base:
    meta = f'<meta name="DIOXUS_ASSET_ROOT" content="{prefix}">'
    inject = f'{meta}\n        {inject}'
if 'DIOXUS_ASSET_ROOT' not in html:
    html = html.replace('<head>', f'<head>\n        {inject}', 1)
open(idx, 'w', encoding='utf-8').write(html)
print(f'prepared {out_dir} with BASE_PATH={prefix!r}')
