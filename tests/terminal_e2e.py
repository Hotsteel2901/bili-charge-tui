"""Local-only black box: drives the shipping Rust binary over a POSIX PTY."""

import collections
import fcntl
import hashlib
import http.server
import json
import os
from pathlib import Path
import pty
import re
import select
import signal
import struct
import subprocess as sp
import sys
import tempfile
import termios
import threading
import time
import urllib.parse as U

BINS, CASE = sys.argv[1:3]
BVS = [
    "BV1aaaaaaaaa",
    "BV1bbbbbbbbb",
    "BV1ccccccccc",
    "BV1ddddddddd",
    "BV1eeeeeeeee",
    "BV1fffffffff",
]
UID = 3546814607264216 if CASE == "mobile-share" else 42
CLOCK = time.monotonic
MIX = "a" * 32
CODECS = ("avc1.4d401f", "av01.0.05M.08")


def probe(file):
    return json.loads(
        sp.check_output(
            [
                "ffprobe",
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,codec_type:format=duration",
                "-of",
                "json",
                str(file),
            ]
        )
    )


class Service(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, addr):
        import traceback

        self.errors.append(traceback.format_exc())


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, obj=None, status=200, headers=None):
        b = (
            obj
            if isinstance(obj, bytes)
            else json.dumps(obj, ensure_ascii=False).encode()
        )
        self.send_response(status)
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(b)))
        self.end_headers()
        try:
            self.wfile.write(b)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def ok(self, data):
        self.reply({"code": 0, "data": data})

    def do_GET(self):
        u = U.urlsplit(self.path)
        path = u.path
        q = dict(U.parse_qsl(u.query))
        s = self.server
        assert "Cookie" not in self.headers
        if path == "/short/eBNbZWZ":
            assert CASE == "mobile-share"
            s.short += 1
            return self.reply(
                b"",
                302,
                {
                    "Location": "https://m.bilibili.com/space/3546814607264216?share_source=copy_link&share_medium=android"
                },
            )
        if path == "/short/test":
            s.short += 1
            return self.reply(
                b"", 302, {"Location": "https://www.bilibili.com/video/" + BVS[3]}
            )
        if path == "/x/web-interface/nav":
            s.nav += 1
            if CASE == "nav-cancel" and s.nav == 2:
                s.hanging.set()
                s.resume.wait(10)
            return self.ok(
                {
                    "isLogin": True,
                    "wbi_img": {
                        k: "https://i0.hdslb.com/" + ("a" * 32) + ".png"
                        for k in ("img_url", "sub_url")
                    },
                }
            )
        if path.startswith("/x/"):
            digest = q.pop("w_rid")
            assert (
                digest
                == hashlib.md5(
                    (U.urlencode(sorted(q.items())) + MIX).encode()
                ).hexdigest()
            )
        if path.endswith("/feed/space"):
            assert q["host_mid"] == str(UID) and q["page_size"] == "20"
            cursor = q.get("offset", "")
            s.feeds.append(cursor)
            if CASE not in ("dynamic", "dynamic-partial", "dynamic-loop"):
                return self.ok({"items": [], "has_more": False})

            def card(bv, did, mid=42):
                return {
                    "id_str": did,
                    "type": "DYNAMIC_TYPE_AV",
                    "modules": {
                        "module_author": {"mid": mid},
                        "module_dynamic": {
                            "major": {
                                "type": "MAJOR_TYPE_ARCHIVE",
                                "archive": {"bvid": bv},
                            }
                        },
                    },
                }

            if not cursor:
                return self.ok(
                    {
                        "items": [
                            card(BVS[0], "98"),
                            card(BVS[4], "97"),
                            card(BVS[4], "96"),
                        ],
                        "offset": "A+_=/9",
                        "has_more": True,
                    }
                )
            assert cursor == "A+_=/9"
            if CASE == "dynamic-partial":
                return self.reply({"code": -352, "message": "stop all"})
            if CASE == "dynamic-loop":
                return self.ok(
                    {"items": [card(BVS[4], "96")], "offset": cursor, "has_more": True}
                )
            return self.ok(
                {
                    "items": [
                        card(BVS[5], "95", 999),
                        {
                            "id_str": "94",
                            "modules": {
                                "module_dynamic": {
                                    "major": {"type": "MAJOR_TYPE_BLOCKED"}
                                }
                            },
                        },
                    ],
                    "has_more": False,
                }
            )
        if path.endswith("/arc/search"):
            assert q["mid"] == str(UID)
            page = int(q["pn"])
            s.pages.append(page)
            if page == 2 and CASE == "scan-cancel" and s.pages.count(2) == 1:
                s.hanging.set()
                s.resume.wait(10)
            if page == 2 and CASE == "risk-429":
                return self.reply(b"do not repeat", 429)
            if page == 2 and CASE == "wrong-page":
                return self.ok({"list": {"vlist": []}, "page": {"pn": 7, "count": 4}})
            if page == 2 and CASE == "partial":
                return self.reply({"code": -352, "message": "blocked"})
            assert page in (1, 2)
            ids = [0, 0, 1] if page == 1 else [0, 2, 3]
            return self.ok(
                {
                    "list": {
                        "vlist": [
                            {
                                "aid": n + 1,
                                "bvid": BVS[n],
                                "mid": UID,
                                "author": "测试创作者",
                                "is_charging_arc": n < 3,
                            }
                            for n in ids
                        ]
                    },
                    "page": {"count": 4},
                }
            )
        if path.endswith("/wbi/view"):
            n = BVS.index(q["bvid"]) if "bvid" in q else int(q["aid"]) - 1
            ps = [
                {
                    "cid": 10 * (n + 1) + j,
                    "page": j,
                    "duration": 2,
                    "part": "分P" + str(j),
                }
                for j in range(1, (3 if n == 0 else 2))
            ]
            return self.ok(
                {
                    "owner": {"mid": 999 if n == 5 else UID, "name": "测试创作者"},
                    "aid": n + 1,
                    "bvid": BVS[n],
                    "title": [
                        "../中文长标题" * 8,
                        "第二稿",
                        "仅对部分账号开放",
                        "普通投稿",
                        "动态独有投稿",
                        "其他作者",
                    ][n],
                    "pubdate": 1700000000,
                    "pages": ps,
                }
            )
        if path.endswith("/wbi/v2"):
            cid = int(q["cid"])
            s.classified.append(cid)
            player = {
                "is_upower_exclusive": (cid < 40 or cid == 51),
                "is_upower_play": cid < 30,
                "is_ugc_pay_preview": False,
            }
            if CASE == "deny-preview" and cid in (11, 12):
                player["is_preview"] = True if cid == 11 else "unverified"
            if CASE == "probe-cancel" and cid == 11 and s.classified.count(11) == 2:
                s.hanging.set()
                s.resume.wait(10)
            if CASE == "probe-risk" and cid == 11 and s.classified.count(11) == 2:
                return self.reply(b"verification required", 412)
            return self.ok(player)
        if path.endswith("/wbi/playurl"):
            cid = int(q["cid"])
            s.plays[cid] += 1
            generation = s.plays[cid]
            assert cid in (11, 12, 21), "no playback call for locked/ordinary video"

            def track(id_, typ, codec):
                return {
                    "id": id_,
                    "codecs": codec,
                    "baseUrl": f"{s.base}/media/{cid}/{typ}/{id_}/{generation}",
                    "width": 64,
                    "height": 64,
                    "frame_rate": "10",
                    "bandwidth": 128000,
                }

            video = [track(80, "v", CODECS[0]), track(64, "v", CODECS[1])]
            if CASE == "quality" and cid == 11 and generation >= 2:
                video = video[1:]
            audio = [track(30280, "a", "mp4a.40.2")]
            if CASE == "codec":
                video.insert(1, track(80, "v1", CODECS[1]))
                audio.append(track(30232, "a", "mp4a.40.2"))
            if CASE == "deny-preview" and cid == 21:
                return self.ok(
                    {
                        "timelength": 2000,
                        "dash": {
                            "is_preview": True,
                            "duration": 2,
                            "video": video,
                            "audio": audio,
                        },
                    }
                )
            if CASE == "redact":
                video[0]["baseUrl"] = (
                    "https://foreign.example/rejected?secret=FAKE_SIGNED_URL_42"
                )
                audio[0]["baseUrl"] = video[0]["baseUrl"]
            # Explicit mode must work both when the unused kind is absent and when it exists.
            if CASE in ("audio", "missing-required") and cid == 11:
                video = []
            if (CASE == "video" and cid == 11) or (
                CASE == "missing-required" and cid == 12
            ):
                audio = []
            return self.ok(
                {
                    "is_preview": 1 if CASE == "preview" and cid == 11 else 0,
                    "timelength": 300 if CASE == "preview" and cid == 12 else 2000,
                    "dash": {"duration": 2, "video": video, "audio": audio},
                }
            )
        if path.startswith("/media/"):
            assert self.headers.get("Range", "").startswith("bytes=")
            _, _, cid, typ, n, g = path.split("/")
            cid = int(cid)
            s.media.append((cid, typ, int(n), int(g)))
            if CASE == "success" and cid == 11 and int(g) == 2:
                return self.reply(b"", 403)
            if CASE == "media-risk" and cid == 11:
                return self.reply(b"stop", 412)
            if CASE == "expired" and cid == 11:
                return self.reply(b"expired", 403)
            if CASE == "disk" and cid == 11:
                return self.reply(
                    b"do-not-publish",
                    206,
                    {"Content-Range": "bytes 0-13/9000000000000000000"},
                )
            if CASE in ("cancel", "terminate") and cid == 11 and int(g) == 2:
                s.hanging.set()
                s.resume.wait(10)
            if CASE == "broken" and cid == 11:
                return self.reply(b"not valid media")
            blob = s.blobs["v64" if typ == "v1" or (typ == "v" and n == "64") else typ]
            if CASE == "success":
                start = int(
                    self.headers["Range"].removeprefix("bytes=").removesuffix("-")
                )
                assert start < len(blob)
                end = len(blob) // 2 if start == 0 else len(blob) - 1
                return self.reply(
                    blob[start : end + 1],
                    206,
                    {"Content-Range": f"bytes {start}-{end}/{len(blob)}"},
                )
            if CASE == "bad-range" and cid == 11:
                return self.reply(
                    blob[1:],
                    206,
                    {"Content-Range": f"bytes 1-{len(blob) - 1}/{len(blob)}"},
                )
            return self.reply(blob)
        raise AssertionError(path)


class Term:
    def __init__(self, base, tmp, out, link):
        self.master, self.slave = pty.openpty()
        self.original = termios.tcgetattr(self.slave)
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", 39, 160, 0, 0))
        env = dict(
            os.environ,
            TERM="xterm-256color",
            XDG_CONFIG_HOME=str(tmp / "fake-config"),
            NO_PROXY="127.0.0.1",
            no_proxy="127.0.0.1",
        )
        extra = (
            sum((["--include", bv] for bv in (BVS[4], BVS[4], BVS[5], BVS[0])), [])
            if CASE == "supplement"
            else []
        )
        self.p = sp.Popen(
            [
                BINS,
                *([link] if link else []),
                *extra,
                "--fixture",
                base,
                "--output",
                str(out),
            ],
            stdin=self.slave,
            stdout=self.slave,
            stderr=self.slave,
            env=env,
        )
        self.buf = b""

    def pump(self):
        while select.select([self.master], [], [], 0)[0]:
            self.buf += os.read(self.master, 65536)

    def until(self, predicate, label, seconds=15):
        end = CLOCK() + seconds
        while CLOCK() < end:
            self.pump()
            if predicate():
                return
            if self.p.poll() is not None:
                break
            time.sleep(0.03)
        raise AssertionError(
            f"timeout {label}: "
            + re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", self.buf.decode(errors="replace"))[
                -1200:
            ]
        )

    def text(self, s):
        return s in re.sub(
            r"\x1b\[[0-9;?]*[A-Za-z]", "", self.buf.decode(errors="replace")
        )

    def http_status(self, status):
        # Ratatui may skip spaces left unchanged from the previous frame.
        raw = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", self.buf.decode(errors="replace"))
        return re.search(r"HTTP\s*" + str(status) + r"(?!\d)", raw) is not None

    def keys(self, bs):
        os.write(self.master, bs)
        time.sleep(0.14)
        self.pump()

    def restored(self):
        self.p.wait(5)
        self.pump()
        assert self.p.returncode == 0 and b"\x1b[?1049l" in self.buf
        assert self.buf.count(b"\x1b[?1049h") == self.buf.count(b"\x1b[?1049l")
        assert self.buf.count(b"\x1b[?2004h") == self.buf.count(b"\x1b[?2004l")
        assert self.original == termios.tcgetattr(self.slave)

    def finish(self):
        self.keys(b"q")
        self.restored()

    def close(self):
        if self.p.poll() is None:
            self.p.kill()
            self.p.wait(3)
        os.close(self.master)
        os.close(self.slave)


def examine(files, typ):
    for f in files:
        assert (f.stat().st_mode & 0o077) == 0
        d = probe(f)
        streams = d["streams"]
        assert abs(float(d["format"]["duration"]) - 2) < 0.2
        if typ == "audio":
            assert [x["codec_name"] for x in streams] == ["mp3"]
        elif typ == "silent":
            assert [x["codec_type"] for x in streams] == ["video"]
        else:
            assert sorted(x["codec_type"] for x in streams) == ["audio", "video"]


def main():
    with tempfile.TemporaryDirectory() as td:
        tmp = Path(td)
        out = tmp / "output"
        out.mkdir()
        conf = tmp / "fake-config" / "bili-charge-tui"
        conf.mkdir(parents=True)
        (conf / "session").write_text("NOT-A-REAL-SESSION")
        for typ, src, codec, name in [
            ("a", "sine=frequency=400:duration=2", "aac", "a.m4a"),
            ("v", "color=c=blue:s=64x64:r=10:d=2", "libx264", "v.mp4"),
            ("v64", "color=c=blue:s=64x64:r=10:d=2", "libaom-av1", "v64.mp4"),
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
                    str(tmp / name),
                ],
                check=True,
            )
        s = Service(("127.0.0.1", 0), Handler)
        s.base = "http://127.0.0.1:" + str(s.server_port)
        s.nav = 0
        s.pages = []
        s.feeds = []
        s.classified = []
        s.plays = collections.Counter()
        s.media = []
        s.errors = []
        s.short = 0
        s.blobs = {
            "a": (tmp / "a.m4a").read_bytes(),
            "v": (tmp / "v.mp4").read_bytes(),
            "v64": (tmp / "v64.mp4").read_bytes(),
        }
        s.hanging = threading.Event()
        s.resume = threading.Event()
        threading.Thread(target=s.serve_forever, daemon=True).start()
        link = (
            "https://b23.tv/test"
            if CASE != "partial"
            else "https://space.bilibili.com/42/video"
        )
        if CASE in ("mobile-share", "paste"):
            link = None
        if CASE == "permission":
            if os.geteuid():
                out.chmod(0o500)
            else:
                # Root does not obey mode bits; a regular file still cannot hold staging files.
                out.rmdir()
                out.write_text("keep")
        if CASE == "symlink":
            external = tmp / "outside"
            external.mkdir()
            (out / "Video").symlink_to(external, target_is_directory=True)
        t = Term(s.base, tmp, out, link)
        try:
            if CASE == "paste":
                t.until(lambda: t.text("分享文本："), "paste prompt")
                t.keys("\x1b[200~【演示投稿】\nhttps://b23.tv/test\n\x1b[201~".encode())
                assert not s.short and not s.nav
                t.keys(b"\r")
            if CASE == "mobile-share":
                t.until(lambda: t.text("分享文本："), "paste prompt")
                t.keys(
                    "【兰兰小苍Freesia的个人空间-哔哩哔哩】 https://bili2233.cn/eBNbZWZ\r".encode()
                )
            t.until(lambda: t.text("按 Enter 确认"), "owner confirmation")
            assert t.text("测试创作者") and t.text(f"UID {UID}")
            t.keys(b"\r")
            if CASE == "scan-cancel":
                t.until(s.hanging.is_set, "pending second page")
                start = CLOCK()
                t.keys(b"x")
                t.until(
                    lambda: t.text("已保留结果") and t.text("第二稿"),
                    "cancel metadata without timeout",
                    2,
                )
                assert CLOCK() - start < 2 and not s.feeds
                t.keys(b" ")
                t.keys(b"r")
                t.until(
                    lambda: s.pages == [1, 2, 1, 2] and s.feeds == [""], "rescan", 3
                )
                t.keys(b"\r")
                t.until(lambda: s.plays[11] == 1, "selection survives rescan")
                t.finish()
                assert s.plays == {11: 1} and not s.media and not s.errors
                return
            t.until(lambda: t.text("就绪"), "scan ready")
            assert s.pages == [1, 2] and s.short == (CASE != "partial")
            assert s.classified.count(11) == 1 and s.classified.count(12) == 1
            assert t.text("结果可能不全")
            if CASE in ("risk-429", "wrong-page"):
                assert t.text("普通投稿分页未完成") and t.text("第二稿")
                t.keys(b"4")
                if CASE == "risk-429":
                    assert t.http_status(429) and not s.feeds
                    t.keys(b"r")
                    t.keys(b"a\r")
                    assert s.pages == [1, 2] and not s.feeds and not s.plays
                else:
                    assert t.text("页码不符")
                t.finish()
                assert not s.media and not s.errors
                return
            if CASE != "partial":
                assert t.text("无完整播放权") and t.text("已获播放权")
            if CASE == "paste":
                t.keys(b"\x03")
                t.restored()
                assert s.short == 1 and not s.media and not s.errors
                return
            if CASE == "filter":
                t.keys(b" ")
                t.keys(b"/")
                t.keys("\x1b[200~第二稿\x1b[201~".encode())
                t.keys(b"\r ")
                t.keys(b"\x1b")
                t.keys(b"\r")
                t.until(lambda: t.text("逐条检查"), "hidden selection retained")
                assert s.plays == {11: 1, 21: 1}
                t.keys(b"m")
                t.keys(b"\x1b[Bmm")
                t.keys(b"\r")
                t.until(
                    lambda: len(list((out / "Audio").glob("*.mp3"))) == 1
                    and len(list((out / "Video").glob("*.mkv"))) == 1,
                    "mixed per-item modes",
                )
                t.finish()
                assert [(c, k) for c, k, _, _ in s.media] == [
                    (11, "a"),
                    (21, "v"),
                ] and not s.errors
                examine(out.rglob("*.mp3"), "audio")
                examine(out.rglob("*.mkv"), "silent")
                return
            if CASE == "codec":
                t.keys(b" \r")
                t.until(lambda: t.text("逐条检查"), "quality choice")
                t.keys(b"co")
                t.keys(b"\r")
                t.until(
                    lambda: len(list((out / "Video").glob("*.mkv"))) == 1,
                    "same-ID codec plus audio option",
                )
                t.finish()
                assert [(c, k, n) for c, k, n, _ in s.media] == [
                    (11, "a", 30232),
                    (11, "v1", 80),
                ] and not s.errors
                assert sorted(
                    x["codec_name"] for x in probe(next(out.rglob("*.mkv")))["streams"]
                ) == ["aac", "av1"]
                return
            if CASE == "mobile-share":
                assert t.text(
                    f"已识别空间 https://space.bilibili.com/{UID}"
                ) and t.text("第二稿")
                assert s.feeds == [""] and not s.media and not s.plays and not s.errors
                t.finish()
                return
            if CASE == "supplement":
                assert (
                    t.text("动态独有投稿")
                    and 61 not in s.classified
                    and s.classified.count(51) == 1
                )
                t.keys(b"?")
                t.until(
                    lambda: t.text("来源：手动补充"), "explicit candidate provenance"
                )
                t.keys(b"?")
                t.keys(b"4")
                t.until(lambda: t.text("投稿者不匹配"), "foreign submission excluded")
                t.finish()
                assert not s.plays and not s.media and not s.errors
                return
            if CASE.startswith("dynamic"):
                assert (
                    s.feeds == ["", "A+_=/9"]
                    and s.classified.count(51) == 1
                    and 61 not in s.classified
                )
                assert t.text("动态独有投稿")
                if CASE == "dynamic":
                    assert t.text("已到末页") and t.text("1张卡片待核实")
                    t.keys(b"?")
                    t.until(
                        lambda: t.text("来源：空间动态、空间投稿"),
                        "candidate provenance",
                    )
                else:
                    t.keys(b"4")
                    t.until(
                        lambda: t.text(
                            "-352" if CASE == "dynamic-partial" else "游标重复"
                        ),
                        "partial/repeated cursor",
                    )
                t.finish()
                assert not s.errors and not s.plays
                return
            if CASE == "partial":
                assert not s.feeds
                assert t.text("普通投稿分页未完成")
                t.keys(b"4")
                t.until(lambda: t.text("-352"), "interruption reason")
                t.keys(b"1")
            t.keys(b"a")
            t.keys(b"\r")
            if CASE == "probe-cancel":
                t.until(s.hanging.is_set, "probe metadata pending")
                t.keys(b"x")
                t.until(lambda: t.text("核验已取消"), "cancel probe", 2)
                assert not s.plays and not s.media
                t.keys(b"r")
                t.until(lambda: t.text("逐条检查"), "retry probe", 3)
                t.finish()
                assert s.plays == {11: 1, 12: 1, 21: 1} and not s.errors
                return
            if CASE == "probe-risk":
                t.until(lambda: t.http_status(412), "payment gate")
                t.keys(b"r")
                t.keys(b"\r")
                t.finish()
                assert (
                    not s.plays
                    and not s.media
                    and s.classified.count(12) == 1
                    and not s.errors
                )
                return
            t.until(lambda: t.text("逐条检查"), "quality preflight")
            if CASE == "deny-preview":
                t.keys(b"\r")
                t.until(lambda: t.text("未入队 4"), "never queue a preview")
                t.finish()
                assert s.plays == {21: 1} and not s.media and not s.errors
                return
            assert s.plays == {11: 1, 12: 1, 21: 1}
            if CASE != "partial":
                assert t.text("可见但账号无权完整播放")
            if CASE == "quality":
                assert t.text("avc1.4d401f")
            if CASE == "success":
                t.keys(b"v")
                t.keys(b"b")  # batch use second quality
                t.keys(b"\x1b[B")
                t.keys(b"m")  # override P2: Both -> Audio
            if CASE in ("video", "audio"):
                # Default remains combined; missing selected kinds are not silently substituted.
                t.keys(b"m")
                if CASE == "video":
                    t.keys(b"m")
                t.keys(b"b")
            t.keys(b"\r")
            if CASE == "terminate":
                t.until(s.hanging.is_set, "pending media before SIGTERM")
                assert (next(out.glob(".bili-part-*")).stat().st_mode & 0o077) == 0
                t.p.send_signal(signal.SIGTERM)
                t.restored()
                assert not list(out.iterdir()) and not s.errors
                return
            if CASE == "media-risk":
                t.until(lambda: t.http_status(412), "CDN risk blocks remaining queue")
                t.keys(b"r")
                t.finish()
                assert (
                    len(s.media) == 1
                    and s.plays == {11: 2, 12: 1, 21: 1}
                    and not s.errors
                )
                assert not list(out.glob(".bili-part-*")) and not list(
                    out.rglob("*.mp3")
                )
                return
            if CASE in ("permission", "redact"):
                t.until(
                    lambda: t.text("队列结果"), "output or media validation failures"
                )
                t.finish()
                if CASE == "permission":
                    if os.geteuid():
                        out.chmod(0o700)
                        assert t.text("不可写")
                    else:
                        assert out.read_text() == "keep"
                else:
                    assert t.text("禁止模拟服务跨站")
                    assert (
                        b"FAKE_SIGNED_URL_42" not in t.buf
                        and b"foreign.example" not in t.buf
                    )
                assert (
                    not s.media and not s.errors and not list(out.glob(".bili-part-*"))
                )
                return
            if CASE == "video":
                t.until(
                    lambda: len(list((out / "Video").glob("*.mkv"))) == 3, "video only"
                )
                t.finish()
                assert not (out / "Audio").exists()
                examine((out / "Video").glob("*.mkv"), "silent")
                assert {k for c, k, n, g in s.media} == {"v"} and not s.errors
                return
            if CASE == "audio":
                t.until(
                    lambda: len(list((out / "Audio").glob("*.mp3"))) == 3, "audio only"
                )
                t.finish()
                assert not (out / "Video").exists()
                examine((out / "Audio").glob("*.mp3"), "audio")
                assert {k for c, k, n, g in s.media} == {"a"} and not s.errors
                return
            if CASE == "missing-required":
                t.until(
                    lambda: len(list((out / "Audio").glob("*.mp3"))) == 1
                    and len(list((out / "Video").glob("*.mkv"))) == 1,
                    "only complete pair queued",
                )
                t.finish()
                assert {c for c, k, n, g in s.media} == {21}
                examine((out / "Audio").glob("*.mp3"), "audio")
                examine((out / "Video").glob("*.mkv"), "video")
                assert (
                    t.text("所选画质/编码不可用")
                    and t.text("所选音质不可用")
                    and not s.errors
                )
                return
            if CASE == "symlink":
                t.until(
                    lambda: s.plays[21] >= 2 and t.text("拒绝使用符号链接"),
                    "bad output target",
                )
                t.until(lambda: not list(out.glob(".bili-part-*")), "staging cleanup")
                t.finish()
                assert (
                    not list(external.iterdir())
                    and not list((out / "Audio").iterdir())
                    and not s.errors
                )
                return
            if CASE in ("cancel", "nav-cancel"):
                t.until(s.hanging.is_set, "hung CDN or metadata headers")
                t.keys(b"x")
            expected_count = {
                "preview": 1,
                "quality": 2,
                "broken": 2,
                "bad-range": 2,
                "cancel": 2,
                "nav-cancel": 2,
                "disk": 2,
                "expired": 2,
            }.get(CASE, 3)
            t.until(
                lambda: len(list((out / "Audio").glob("*.mp3"))) == expected_count
                and len(list((out / "Video").glob("*.mkv")))
                == expected_count - (CASE == "success"),
                "verified outputs",
                25,
            )
            if CASE in ("cancel", "nav-cancel"):
                assert not list(out.rglob("*-P01-*中文*"))
                t.keys(b"r")
                t.until(
                    lambda: len(list((out / "Audio").glob("*.mp3"))) == 3
                    and len(list((out / "Video").glob("*.mkv"))) == 3,
                    "retry",
                )
            if CASE == "success":
                assert s.plays[11] == 3 and all(
                    n == 64 for c, k, n, g in s.media if k == "v"
                )
                assert not any(c == 12 and k == "v" for c, k, n, g in s.media)
                # Add the first P again. No existing product may be overwritten.
                t.keys(b"1")
                t.keys(b"i")
                t.keys(b" ")
                t.keys(b"\r")
                t.until(lambda: s.plays[11] >= 4, "new preflight")
                time.sleep(0.3)
                t.keys(b"\r")
                t.until(
                    lambda: len(list((out / "Audio").glob("* (1).mp3"))) == 1
                    and len(list((out / "Video").glob("* (1).mkv"))) == 1,
                    "collision suffix",
                )
            if CASE == "disk":
                assert t.text("磁盘空间不足") and not list(out.rglob("*-P01-*中文*"))
            if CASE == "expired":
                assert s.plays[11] == 3 and len([x for x in s.media if x[0] == 11]) == 2
            if CASE == "bad-range":
                assert not list(out.rglob("*-P01-*中文*")) and t.text("分段不连续")
            if CASE == "quality":
                assert not any(c == 11 for c, k, n, g in s.media) and t.text(
                    "所选画质/编码不可用"
                )
            if CASE == "preview":
                assert not any(c in (11, 12) for c, k, n, g in s.media)
            if CASE == "broken":
                assert not list(out.rglob("*-P01-*中文*")) and t.text("ffprobe")
            t.finish()
            assert (
                not s.errors
                and not list(out.glob(".bili-part-*"))
                and not (tmp / "中文长标题").exists()
            )
            examine((out / "Audio").glob("*.mp3"), "audio")
            examine((out / "Video").glob("*.mkv"), "video")
            print(CASE, "OK", s.pages, dict(s.plays))
        finally:
            s.resume.set()
            t.close()
            s.shutdown()
            s.server_close()


if __name__ == "__main__":
    main()
