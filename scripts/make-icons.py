"""从纳西妲立绘生成桌面/安卓用图标。

素材只有一张 `assets/ui/nahida_log.png`（240×189，深底立绘）。统一做成
「薄荷圆底 + 圆形立绘 + 草绿描边」的徽章，和界面里的圆头像同一套视觉。

用法：python scripts/make-icons.py
产物：
  assets/icon.png                 窗口 / 托盘 / 运行时图标（256×256）
  assets/icon.ico                 exe 资源图标（16–256 多尺寸）
  android/app/src/main/res/mipmap-*/ic_launcher.png
  android/app/src/main/res/drawable-nodpi/nahida_log.png
"""

from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ART = ROOT / "assets" / "ui" / "nahida_log.png"

# 徽章底色：角色本身是白/浅绿（立绘背景是透明的），纯薄荷底在 16px 托盘尺寸下
# 会和人物糊成一片白，所以用一档更深的草绿渐变，白色的头发和衣领才分得出来。
BADGE_TOP = (132, 176, 134)
BADGE_BOTTOM = (72, 124, 86)
ACCENT = (61, 107, 73, 255)
# 4 倍超采样后再缩小，圆形边缘和描边不锯齿
S = 1024


def badge(size: int) -> Image.Image:
    art = Image.open(ART).convert("RGBA")
    w, h = art.size
    side = min(w, h)
    # 立绘主体在画面中央，居中裁成正方形比拉伸不变形
    art = art.crop(
        ((w - side) // 2, (h - side) // 2, (w + side) // 2, (h + side) // 2)
    )

    circle = Image.new("L", (S, S), 0)
    ImageDraw.Draw(circle).ellipse((0, 0, S - 1, S - 1), fill=255)

    # 竖直渐变底（自上而下压深一档），再裁成圆
    grad = Image.new("RGBA", (S, S))
    gd = ImageDraw.Draw(grad)
    for y in range(S):
        t = y / (S - 1)
        gd.line(
            [(0, y), (S, y)],
            fill=tuple(
                round(a + (b - a) * t) for a, b in zip(BADGE_TOP + (255,), BADGE_BOTTOM + (255,))
            ),
        )
    canvas = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    canvas.paste(grad, (0, 0), circle)

    # 立绘内缩 5%，别顶到描边上
    pad = int(S * 0.055)
    inner = S - pad * 2
    art = art.resize((inner, inner), Image.LANCZOS)
    inner_mask = Image.new("L", (inner, inner), 0)
    ImageDraw.Draw(inner_mask).ellipse((0, 0, inner - 1, inner - 1), fill=255)
    canvas.paste(art, (pad, pad), inner_mask)
    inner_mask.close()

    # 草绿描边：和卡片描边同色系，圆底在浅色背景上不会糊成一片
    ring = max(2, int(S * 0.018))
    ImageDraw.Draw(canvas).ellipse(
        (ring // 2, ring // 2, S - 1 - ring // 2, S - 1 - ring // 2),
        outline=ACCENT,
        width=ring,
    )
    return canvas.resize((size, size), Image.LANCZOS)


def main() -> None:
    out = badge(256)
    out.save(ROOT / "assets" / "icon.png")
    # ICO 里各尺寸分别渲染：小尺寸直接缩会糊
    out.save(
        ROOT / "assets" / "icon.ico",
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )

    res = ROOT / "android" / "app" / "src" / "main" / "res"
    for folder, px in [
        ("mipmap-mdpi", 48),
        ("mipmap-hdpi", 72),
        ("mipmap-xhdpi", 96),
        ("mipmap-xxhdpi", 144),
        ("mipmap-xxxhdpi", 192),
    ]:
        d = res / folder
        d.mkdir(parents=True, exist_ok=True)
        badge(px).save(d / "ic_launcher.png")

    # 界面里的圆头像直接用原图，由 Compose 裁圆
    nodpi = res / "drawable-nodpi"
    nodpi.mkdir(parents=True, exist_ok=True)
    Image.open(ART).convert("RGBA").save(nodpi / "nahida_log.png")

    print("icons written:", ROOT / "assets" / "icon.png")


if __name__ == "__main__":
    main()