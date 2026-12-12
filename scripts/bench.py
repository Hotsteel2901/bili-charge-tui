#!/usr/bin/env python3
"""POSIX-only offline benchmark. No real API, sessions, media, or desktop needed."""

import argparse
import fcntl
import http.server
import json
import math
import os
from pathlib import Path
import platform
import pty
import re
import select
import shutil
import struct
import subprocess as sp
import tempfile
import termios
import threading
import time
import urllib.parse

HERE = Path(__file__).resolve().parent
CLOCK = time.perf_counter_ns


class Local(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        assert "Cookie" not in self.headers
        path = urllib.parse.urlsplit(self.path).path
        if path.endswith("/nav"):
            data = {
                "isLogin": True,
                "wbi_img": {
                    k: "https://i0.hdslb.com/" + "a" * 32 + ".png"
                    for k in ("img_url", "sub_url")
                },
            }
        elif path.endswith("/arc/search"):
            data = {
                "list": {
                    "vlist": [
                        {
                            "aid": 1,
                            "bvid": "BV1aaaaaaaaa",
                            "mid": 42,
                            "author": "测试创作者",
                        }
                    ]
                },
                "page": {"count": 1},
            }
        elif path.endswith("/view"):
            data = {
                "bvid": "BV1aaaaaaaaa",
                "aid": 1,
                "title": "本地基准",
                "owner": {"mid": 42, "name": "测试创作者"},
                "pages": [
                    {"cid": i, "page": i, "duration": 120, "part": f"第 {i} 集"}
                    for i in range(1, 5)
                ],
            }
        elif path.endswith("/v2"):
            data = {
                "is_upower_exclusive": True,
                "is_upower_play": True,
                "is_ugc_pay_preview": False,
            }
        elif path.endswith("/feed/space"):
            data = {"items": [], "has_more": False}
        else:
            raise ValueError(path)
        body = json.dumps({"code": 0, "data": data}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def plain(b):
    return re.sub(rb"\x1b\[[0-9;?]*[A-Za-z]", "".encode(), b)


def read(fd, timeout=3, marker=None):
    end = CLOCK() + int(timeout * 1e9)
    b = b""
    while CLOCK() < end:
        if select.select([fd], [], [], max(0, (end - CLOCK()) / 1e9))[0]:
            b += os.read(fd, 65536)
            if marker and (marker in b or marker in plain(b)):
                return b
    if marker:
        raise RuntimeError((marker, b[-400:]))
    return b


def drawn(fd, title):
    data = b""
    end = CLOCK() + 3_000_000_000
    while CLOCK() < end:
        if select.select([fd], [], [], 0.05)[0]:
            data += os.read(fd, 65536)
            if b"\x1b[?25l" in data:
                complete, _, _ = data.rpartition(b"\x1b[?25l")
                if title.encode() in re.sub(rb"\s+", "".encode(), plain(complete)):
                    return
    raise RuntimeError((title, plain(data)[:140]))


def terminal(bin_, work, values):
    srv = http.server.HTTPServer(("127.0.0.1", 0), Local)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    cmd = [str(bin_), "--fixture", f"http://127.0.0.1:{srv.server_port}"]
    env = dict(
        os.environ,
        XDG_CONFIG_HOME=str(work / "empty"),
        TERM="xterm-256color",
        NO_PROXY="127.0.0.1",
        no_proxy="127.0.0.1",
        LC_ALL="C.UTF-8",
    )
    env.pop("NO_COLOR", None)

    def add(key, t):
        values.setdefault(key, []).append(CLOCK() - t)

    for i in range(-5, 40):
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
        begin = t = CLOCK()
        p = sp.Popen(cmd, stdin=slave, stdout=slave, stderr=slave, cwd=work, env=env)
        try:
            read(master, marker="分享文本：".encode())
            if i >= 0:
                add("process_to_input", t)
            os.write(master, b"https://space.bilibili.com/42\r")
            read(master, marker="按 Enter 确认".encode())
            t = CLOCK()
            os.write(master, b"\r")
            frame = read(master, marker=b"\x1b[?25l")
            if i >= 0:
                add("confirm_to_first_paint", t)
                add("process_to_first_paint", begin)
            if "就绪".encode() not in plain(frame):
                read(master, marker="就绪".encode())
            if i == 39:
                read(master, 0.1)
                idle = read(master, 2)
                values["idle_2s_bytes"] = len(idle)
                values["idle_2s_draws"] = idle.count(b"\x1b[?25l")
                for j in range(-5, 100):
                    t = CLOCK()
                    os.write(master, b"?")
                    drawn(master, "详情/帮助")
                    if j >= 0:
                        add("key_to_detail", t)
                    os.write(master, b"?")
                    drawn(master, "充电投稿")
            os.write(master, b"q")
            p.wait(timeout=3)
            assert p.returncode == 0
        finally:
            if p.poll() is None:
                p.kill()
                p.wait()
            os.close(slave)
            os.close(master)
    srv.shutdown()
    srv.server_close()


def run():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "tree", type=Path, help="Source root of aeda1d1 or the current version"
    )
    parser.add_argument("output", type=Path)
    parser.add_argument(
        "--bin", type=Path, help="Use this already-built release binary for PTY checks"
    )
    args = parser.parse_args()
    root = args.tree.resolve()
    if args.bin:
        bin_ = args.bin.resolve()
    else:
        sp.run(
            ["cargo", "build", "--offline", "--locked", "--release"],
            cwd=root,
            check=True,
        )
        bin_ = (
            Path(os.getenv("CARGO_TARGET_DIR", root / "target")).resolve()
            / "release/bili-charge-tui"
        )
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        for name in ("Cargo.toml", "Cargo.lock"):
            shutil.copy2(root / name, work / name)
        shutil.copytree(root / "src", work / "src")
        header = (work / "src/ui.rs").read_text()
        baseline = "Job::Progress(" in header and "fn roster(" in header
        adapt = (
            (
                "channel()",
                "app.r = report",
                "",
                "tx.send(Job::Progress(0, progress)).unwrap()",
            )
            if baseline
            else (
                "transport()",
                "app.replace_report(report)",
                "app.running = Some(0); app.stats.waiting = 999",
                "tx.progress(0, progress)",
            )
        )
        bench = (HERE / "ui_samples.rs").read_text()
        for name, repl in zip(("CHANNEL", "REPORT", "RUNNING", "PROGRESS"), adapt):
            bench = bench.replace(f"BENCH_{name}()", repl)
        with (work / "src/ui.rs").open("a") as f:
            f.write("\n#[cfg(test)] mod perf_test {\n" + bench + "\n}\n")
        env = dict(
            os.environ,
            CARGO_TARGET_DIR=str(
                Path(os.getenv("CARGO_TARGET_DIR", root / "target")).resolve()
            ),
        )
        res = sp.check_output(
            [
                "cargo",
                "test",
                "--offline",
                "--release",
                "--locked",
                "--lib",
                "ui_perf_samples",
                "--",
                "--nocapture",
            ],
            text=True,
            cwd=work,
            env=env,
        )
        samples = json.loads(res.split("UI_BENCH_JSON=")[1].splitlines()[0])
        terminal(bin_, work, samples)
    summary = {}
    for key, raw in sorted(samples.items()):
        if isinstance(raw, list):
            values = sorted(raw)
            summary[key] = {
                "n": len(values),
                **{
                    f"p{p}_ms": round(
                        values[math.ceil(len(values) * p / 100) - 1] / 1e6, 6
                    )
                    for p in (50, 95)
                },
            }
        else:
            summary[key] = raw
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    args.output.write_text(
        json.dumps(
            {
                "variant": "baseline" if baseline else "candidate",
                "rustc": sp.check_output(["rustc", "--version"], text=True).strip(),
                "platform": platform.system() + " " + platform.machine(),
                "summary": summary,
                "raw_ns": samples,
            },
            ensure_ascii=False,
            indent=2,
        )
        + "\n"
    )


if __name__ == "__main__":
    run()
