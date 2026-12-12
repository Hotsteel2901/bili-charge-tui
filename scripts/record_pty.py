#!/usr/bin/env python3
"""Record a real release binary in a POSIX PTY using synthetic media only.
Optional screenshot tool: python3 + pyte, Pillow, wcwidth, Noto CJK and DejaVu.
The regression suite itself has no extra Python dependencies.
"""

import codecs
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import struct
import subprocess as sp
import sys
import tempfile
import termios
import threading
import time
import urllib.parse as U
import pyte
from PIL import Image, ImageDraw, ImageFont
from wcwidth import wcswidth

if len(sys.argv) != 3:
    raise SystemExit("record_pty.py target/release/bili-charge-tui <output-dir>")
BIN = Path(sys.argv[1]).resolve()
OUT = Path(sys.argv[2]).resolve()
OUT.mkdir(parents=True, exist_ok=True)
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests"))
import terminal_e2e as fixture  # noqa: E402

TITLES = [
    "深夜电台：城市里的最后一班车",
    "听见雨停 / 林间漫步与木屋里的风声",
    "留声机的夏天：海边旧书店",
    "第 04 期 · 海岛来信",
    "白噪音练习：三段独立收音",
    "长途列车穿过雾中的山谷",
    "一封写给春天的信",
    "从录音笔到后期：室内采样笔记",
    "打开窗，听见旧城区的傍晚",
    "雪地的脚步声",
    "特别篇 · 返场与答疑",
]
NAME = "声音档案馆 · 本地演示"


def bv(n):
    return f"BV1DEMO{n:05}"


class Demo(fixture.Handler):
    def do_GET(self):
        assert "Cookie" not in self.headers
        url = U.urlsplit(self.path)
        q = dict(U.parse_qsl(url.query))
        path = url.path
        if path.endswith("/nav"):
            return self.ok(
                {
                    "isLogin": True,
                    "wbi_img": {
                        k: "https://i0.hdslb.com/" + "a" * 32 + ".png"
                        for k in ("img_url", "sub_url")
                    },
                }
            )
        if path.endswith("/arc/search"):
            items = [
                {"aid": i, "bvid": bv(i), "mid": 42, "author": NAME}
                for i in range(1, len(TITLES) + 1)
            ]
            return self.ok(
                {"list": {"vlist": items}, "page": {"count": len(items), "pn": 1}}
            )
        if path.endswith("/view"):
            n = int(q["bvid"][-5:])
            desc = (
                ["清晨", "黄昏", "入夜"]
                if n == 5
                else ["上篇", "下篇"]
                if n == 1
                else [""]
            )
            pages = [
                {
                    "cid": 10 * n + j,
                    "page": j,
                    "duration": 2 if n == 1 else 660 + 59 * n + j,
                    "part": label,
                }
                for j, label in enumerate(desc, 1)
            ]
            return self.ok(
                {
                    "bvid": bv(n),
                    "owner": {"mid": 42, "name": NAME},
                    "aid": n,
                    "title": TITLES[n - 1],
                    "pages": pages,
                    "pubdate": 1796991000 - n * 86400,
                }
            )
        if path.endswith("/v2"):
            n = int(q["cid"]) // 10
            return self.ok(
                {
                    "is_upower_exclusive": True,
                    "is_upower_play": n not in (3, 10),
                    "is_ugc_pay_preview": n == 4,
                }
            )
        if path.endswith("/feed/space"):
            return self.ok({"items": [], "has_more": False})
        if path.endswith("/playurl"):
            cid = int(q["cid"])
            assert cid in (11, 12)

            def track(t, n, c):
                return {
                    "id": n,
                    "codecs": c,
                    "bandwidth": 128000,
                    "width": 640,
                    "height": 360,
                    "frame_rate": "24",
                    "baseUrl": f"{self.server.base}/media/{t}",
                }

            return self.ok(
                {
                    "is_preview": False,
                    "timelength": 2000,
                    "dash": {
                        "duration": 2,
                        "video": [track("v", 16, "avc1.4d401f")],
                        "audio": [track("a", 30280, "mp4a.40.2")],
                    },
                }
            )
        if path.startswith("/media/"):
            time.sleep(0.28)
            return self.reply(self.server.blobs[path[-1]])
        raise AssertionError(path)


def font(style, size, index=0):
    return ImageFont.truetype(style, size=size, index=index)


FONTS = {}
for b in [False, True]:
    FONTS[b, False] = font(
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono"
        + ("-Bold" if b else "")
        + ".ttf",
        18,
    )
    FONTS[b, True] = font(
        "/usr/share/fonts/opentype/noto/NotoSansCJK-"
        + ("Bold" if b else "Regular")
        + ".ttc",
        20,
        2,
    )


def raster(screen, path):
    """Rasterize the cells decoded from PTY bytes. No overlays or replacements."""
    cw, ch = 11, 25
    img = Image.new("RGB", (cw * screen.columns, ch * screen.lines), "#121212")
    draw = ImageDraw.Draw(img)

    def color(s, default):
        return (
            "#" + s
            if len(s) == 6 and all(c in "0123456789abcdefABCDEF" for c in s)
            else default
        )

    for y in range(screen.lines):
        for x in range(screen.columns):
            c = screen.buffer[y][x]
            if not c.data:
                continue
            fg = color(c.fg, "#e7e7e7")
            bg = color(c.bg, "#121212")
            if c.reverse:
                fg, bg = bg, fg
            w = max(1, wcswidth(c.data))
            draw.rectangle(
                (x * cw, y * ch, (x + w) * cw - 1, (y + 1) * ch - 1), fill=bg
            )
            if c.data.strip():
                draw.text(
                    (x * cw, y * ch + 19),
                    c.data,
                    font=FONTS[c.bold, w > 1],
                    fill=fg,
                    anchor="ls",
                )
    img.save(path)


def record(base, w, h, mono, root):
    prefix = f"{w}x{h}" + ("-mono" if mono else "")
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", h, w, 0, 0))
    before = termios.tcgetattr(slave)
    env = dict(
        os.environ,
        XDG_CONFIG_HOME=str(root / "empty"),
        TERM="xterm-256color",
        LC_ALL="C.UTF-8",
    )
    if mono:
        env["NO_COLOR"] = "1"
    else:
        env.pop("NO_COLOR", None)
    process = sp.Popen(
        [str(BIN), "--fixture", base, "--output", "./Output"],
        stdin=slave,
        stdout=slave,
        stderr=slave,
        cwd=root,
        env=env,
    )
    screen = pyte.Screen(w, h)
    stream = pyte.Stream(screen)
    decoder = codecs.getincrementaldecoder("utf-8")()
    begin = time.monotonic()
    cast = [
        {
            "version": 2,
            "width": w,
            "height": h,
            "title": "Bili Charge TUI · 本地合成数据",
            "env": {"TERM": env["TERM"]},
        }
    ]

    def read(wait):
        end = time.monotonic() + wait
        while time.monotonic() < end:
            if not select.select([master], [], [], max(0, end - time.monotonic()))[0]:
                break
            chunk = decoder.decode(os.read(master, 65536))
            stream.feed(chunk)
            cast.append([round(time.monotonic() - begin, 6), "o", chunk])

    def visible():
        return "\n".join(screen.display)

    def wait(word, limit=6):
        end = time.monotonic() + limit
        while word not in visible() and time.monotonic() < end:
            read(0.025)
        if word not in visible():
            raise AssertionError((prefix, word, visible()))

    def send(keys, delay=0.14):
        os.write(master, keys.encode())
        read(delay)

    def save(name):
        read(0.06)
        path = OUT / (prefix + "-" + name)
        path.with_suffix(".txt").write_text(
            "\n".join(line.rstrip() for line in screen.display) + "\n"
        )
        raster(screen, path.with_suffix(".png"))
        read(0.55)

    try:
        wait("分享文本：")
        send("\x1b[200~【本地演示】 https://space.bilibili.com/42\x1b[201~")
        if w > 110:
            save("01-input")
        send("\r")
        wait("按 Enter 确认")
        send("\r")
        wait("就绪")
        send(" \x1b[B ")
        wait("[✓]")
        save("02-list")
        send("/林间")
        wait("林间")
        if w in (40, 80):
            save("03-filter")
        send("\x1b")
        if w == 40:
            send("?")
            wait("详情 / 帮助")
            save("04-detail")
            send("?")
        if w > 110:
            send("\r")
            wait("逐条检查")
            send("\x1b[Bm")
            wait("仅音频")
            save("05-quality")
            send("\r")
            wait("下载队列")
            save("06-queue")
            wait("队列结果", 10)
            assert len(list((root / "Output/Audio").glob("*.mp3"))) == 2
            assert len(list((root / "Output/Video").glob("*.mkv"))) == 1
            save("07-results")
        send("q")
        process.wait(3)
        read(0.05)
        assert process.returncode == 0 and termios.tcgetattr(slave) == before
        if mono:
            assert not any(
                ";5;" in e[2] and ("[38;5;" in e[2] or "[48;5;" in e[2])
                for e in cast[1:]
            )
        (OUT / (prefix + ".cast")).write_text(
            "\n".join(json.dumps(row, ensure_ascii=False) for row in cast) + "\n"
        )
        print(prefix, "OK")
    finally:
        if process.poll() is None:
            process.kill()
            process.wait(5)
        os.close(master)
        os.close(slave)


def main():
    with tempfile.TemporaryDirectory() as td:
        root = Path(td)
        s = fixture.Service(("127.0.0.1", 0), Demo)
        s.base = f"http://127.0.0.1:{s.server_port}"
        s.errors = []
        s.blobs = {}
        for typ, src, codec, name in [
            ("a", "sine=frequency=440:duration=2", "aac", "a.m4a"),
            ("v", "color=c=blue:s=640x360:r=24:d=2", "libx264", "v.mp4"),
        ]:
            sp.run(
                [
                    "ffmpeg",
                    "-nostdin",
                    "-v",
                    "error",
                    "-filter_threads",
                    "1",
                    "-f",
                    "lavfi",
                    "-i",
                    src,
                    "-threads",
                    "1",
                    "-c",
                    codec,
                    str(root / name),
                ],
                check=True,
            )
            s.blobs[typ] = (root / name).read_bytes()
        threading.Thread(target=s.serve_forever, daemon=True).start()
        try:
            for w, h, mono in [(132, 30, False), (80, 24, False), (40, 14, True)]:
                record(s.base, w, h, mono, root)
            assert not s.errors, s.errors
        finally:
            s.shutdown()
            s.server_close()


if __name__ == "__main__":
    main()
