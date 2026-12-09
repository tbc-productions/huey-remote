"""Huey Remote app icon, in the opal-design icon style: a saturated gradient
tile (fire opal: rose to orange, so it stands apart from Opal Presenter's
blue-to-violet) with a soft opal shimmer from 48 px up, and a solid white
glyph: a large screen with two sync arrows cut out of it. 16, 24 and 32 px are drawn
separately on the pixel grid; the macOS menu bar gets a one-colour version.

    python make-icon.py

Writes the SVG sources next to this file, then renders them (via `tauri icon`)
into the PNG/ICO/ICNS files listed in tauri.conf.json.
"""

import shutil
import subprocess
import tempfile
from pathlib import Path

from PIL import Image

HERE = Path(__file__).parent
ROOT = HERE.parent.parent

import math
def pt(cx,cy,r,deg): a=math.radians(deg); return cx+r*math.cos(a), cy+r*math.sin(a)
def arc(cx,cy,r,a0,a1):
    x0,y0=pt(cx,cy,r,a0); x1,y1=pt(cx,cy,r,a1); return f'M{x0:.2f} {y0:.2f} A{r} {r} 0 0 1 {x1:.2f} {y1:.2f}'
def head(cx,cy,r,a,size):
    x,y=pt(cx,cy,r,a); t=math.radians(a+90); ux,uy=math.cos(t),math.sin(t); nx,ny=math.cos(math.radians(a)),math.sin(math.radians(a))
    return f'<polygon points="{x+ux*size*.9:.2f},{y+uy*size*.9:.2f} {x+nx*size*.75:.2f},{y+ny*size*.75:.2f} {x-nx*size*.75:.2f},{y-ny*size*.75:.2f}" fill="#000"/>'
def arrows(cx,cy,r,w,hs,a=(200,320,20,140)):
    return (f'<path d="{arc(cx,cy,r,a[0],a[1])}" stroke="#000" stroke-width="{w}" fill="none"/>'+head(cx,cy,r,a[1],hs)
           +f'<path d="{arc(cx,cy,r,a[2],a[3])}" stroke="#000" stroke-width="{w}" fill="none"/>'+head(cx,cy,r,a[3],hs))
# (size, tile rect, screen rect (x,y,w,h,rx), stand (x,y,w,h,rx), arrows (cx,cy,r,w,head))
SPECS={
 256:((16,16,224,52),(38,58,180,140,28),None,(128,128,46,17,34)),
 32: ((1,1,30,7),(4,6.5,24,19,4),None,(16,16,6,2.5,4.6)),
 24: ((1,1,22,5),(3,5,18,14,3),None,(12,12,4.5,2,3.5)),
 16: ((1,1,14,3.5),(2,3.5,12,9,2),None,(8,8,2.9,1.3,2.4)),
}
TILE='<linearGradient id="tile" x1="0" y1="1" x2="1" y2="0"><stop offset="0" stop-color="#C81E6A"/><stop offset=".55" stop-color="#EE4A4A"/><stop offset="1" stop-color="#FF8A2A"/></linearGradient>'
def make(size, shimmer=True, mono=False):
    t,sc,st,ar=SPECS[size]
    view = 16 if size == 'mono' else size
    m=f'<mask id="m"><rect width="{view}" height="{view}" fill="#fff"/>{arrows(*ar)}</mask>'
    shim=''
    if shimmer and size==256:
        shim=('<clipPath id="plate"><rect x="16" y="16" width="224" height="224" rx="52"/></clipPath><filter id="soft" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="18"/></filter>',
              '<g clip-path="url(#plate)" filter="url(#soft)" opacity=".55"><ellipse cx="206" cy="58" rx="70" ry="50" fill="#FFC857"/><ellipse cx="70" cy="80" rx="60" ry="45" fill="#9B4DFF"/><ellipse cx="196" cy="214" rx="70" ry="45" fill="#A24DFF" opacity=".8"/><ellipse cx="128" cy="128" rx="40" ry="35" fill="#FF7FC0" opacity=".7"/></g>')
    else: shim=('','')
    tile='' if mono else f'<rect x="{t[0]}" y="{t[1]}" width="{t[2]}" height="{t[2]}" rx="{t[3]}" fill="url(#tile)"/>'
    fg='#000' if mono else '#fff'
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {view} {view}" width="{view}" height="{view}"><title>Huey Remote</title><defs>{TILE}{m}{shim[0]}</defs>{tile}{shim[1]}'
            f'<rect x="{sc[0]}" y="{sc[1]}" width="{sc[2]}" height="{sc[3]}" rx="{sc[4]}" fill="{fg}" mask="url(#m)"/>'
            + (f'<rect x="{st[0]}" y="{st[1]}" width="{st[2]}" height="{st[3]}" rx="{st[4]}" fill="{fg}"/>' if st else '') + '</svg>')

# One colour, full bleed, for the macOS menu bar (template image).
SPECS["mono"] = ((0, 0, 16, 0), (0, 1.5, 16, 13, 2.5), None, (8, 8, 3.7, 1.7, 3.1))


def macos_1024():
    """The 256 design on a macOS-sized plate (824 px tile with a drop shadow)."""
    inner = make(256)
    body = inner[inner.index("</defs>") + 7 : inner.rindex("</svg>")]
    defs = inner[inner.index("<defs>") + 6 : inner.index("</defs>")]
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024"><title>Huey Remote</title>'
        f'<defs>{defs}<filter id="shadow" x="-10%" y="-10%" width="120%" height="130%"><feDropShadow dx="0" dy="3" stdDeviation="3.5" flood-opacity=".3"/></filter></defs>'
        f'<g transform="translate(100 100) scale(3.6786) translate(-16 -16)" filter="url(#shadow)">{body}</g></svg>'
    )


def main():
    (HERE / "app-icon.svg").write_text(make(256), encoding="utf-8")
    (HERE / "app-icon-macos.svg").write_text(macos_1024(), encoding="utf-8")
    for s in (16, 24, 32):
        (HERE / f"app-icon-{s}.svg").write_text(make(s), encoding="utf-8")
    (HERE / "tray-template.svg").write_text(make("mono", mono=True), encoding="utf-8")
    print("wrote SVG sources")

    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        # Large sizes and the generic set from the full icon
        subprocess.run(f'npx tauri icon "{HERE / "app-icon.svg"}" -o "{tmp / "full"}"', shell=True, cwd=ROOT, check=True, capture_output=True)
        subprocess.run(f'npx tauri icon "{HERE / "app-icon-macos.svg"}" -o "{tmp / "mac"}"', shell=True, cwd=ROOT, check=True, capture_output=True)
        for name in ("128x128.png", "128x128@2x.png", "icon.png", "64x64.png"):
            shutil.copy(tmp / "full" / name, HERE / name)
        shutil.copy(tmp / "mac" / "icon.icns", HERE / "icon.icns")
        big = Image.open(tmp / "full" / "icon.png").convert("RGBA")

        # Hand-drawn small sizes
        smalls = {}
        for s in (16, 24, 32):
            out = tmp / f"s{s}"
            subprocess.run(f'npx tauri icon "{HERE / f"app-icon-{s}.svg"}" -o "{out}" -p {s}', shell=True, cwd=ROOT, check=True, capture_output=True)
            src = next(out.rglob(f"{s}x{s}.png"))
            smalls[s] = Image.open(src).convert("RGBA").resize((s, s), Image.LANCZOS)
        smalls[32].save(HERE / "32x32.png")

        # ICO: hand-drawn 16/24/32, then the full icon from 48 up
        frames = [smalls[16], smalls[24], smalls[32]] + [big.resize((s, s), Image.LANCZOS) for s in (48, 64, 128, 256)]
        frames[-1].save(HERE / "icon.ico", format="ICO", sizes=[f.size for f in frames], append_images=frames[:-1])

        # macOS menu bar template (black on transparent, 2x)
        subprocess.run(f'npx tauri icon "{HERE / "tray-template.svg"}" -o "{tmp / "tray"}" -p 64', shell=True, cwd=ROOT, check=True, capture_output=True)
        Image.open(next((tmp / "tray").rglob("64x64.png"))).convert("RGBA").resize((44, 44), Image.LANCZOS).save(HERE / "tray-template.png")
    print("rendered PNG / ICO / ICNS")


if __name__ == "__main__":
    main()
