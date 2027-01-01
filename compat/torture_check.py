#!/usr/bin/env python3
"""Throw damaged files, broken streams and bad moments at a throwaway SymPlex server and check that it copes.

Every case has to leave the server alive and quick to answer /identity, without a panic in its log, answer each
request in time with a status that tells the truth, and leave no ffmpeg process or temporary folder behind.
The script makes its own media, data and libraries, listens on 127.0.0.1 only and stops only what it started.

usage: torture_check.py --bin server/target/debug/symplex [--work DIR] [--part files|moments|clients|tv|data]...
                        [--only TEXT] [--keep]
"""
import argparse
import concurrent.futures
import http.server
import gzip
import contextlib
import json
import os
import pathlib
import random
import re
import select
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

sys.dont_write_bytecode = True

import torture_media as media

PORTS = {"files": 32540, "library": 32541, "moments": 32542, "clients": 32544, "tv": 32546, "data": 32548}
OFFLINE = {"HTTP_PROXY": "http://127.0.0.1:9", "HTTPS_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1,localhost"}
CLIENT = {"Accept": "application/json", "X-Plex-Client-Identifier": "torture", "X-Plex-Product": "torture", "X-Plex-Platform": "Generic"}
UNIVERSAL = "/video/:/transcode/universal/"
TARGET = "add-transcode-target(type=videoProfile&context=streaming&protocol={protocol}&container={container}&videoCodec=h264&audioCodec=aac&subtitleCodec=webvtt,srt)"
REQUEST_LIMIT = 45
IDENTITY_LIMIT = 1.0

failures = []
printing = threading.Lock()


def check(name, good, detail=""):
    with printing:
        print(("ok    " if good else "FAIL  ") + name + (f"  [{detail}]" if detail != "" else ""), flush=True)
        if not good:
            failures.append(name)
    return good


class Reply:
    def __init__(self, status, headers, body, took):
        self.status, self.headers, self.body, self.took = status, headers, body, took

    @property
    def container(self):
        try:
            return json.loads(self.body)["MediaContainer"]
        except (ValueError, KeyError, TypeError):
            return {}


class Server:
    """A SymPlex on its own data folder. Stops only the process it started."""

    def __init__(self, binary, work, port, env=None, transcode=None):
        self.binary, self.work, self.port = binary, work, port
        self.base = f"http://127.0.0.1:{port}"
        self.data, self.transcode = work / "data", transcode or work / "transcode"
        self.log = work / "server.log"
        self.env = {**os.environ, **OFFLINE, **(env or {})}
        self.process = None
        self.data.mkdir(parents=True, exist_ok=True)
        prefs = self.data / "Preferences.xml"
        if not prefs.exists():
            prefs.write_text('<?xml version="1.0" encoding="utf-8"?>\n<Preferences GdmEnabled="0" DlnaEnabled="0" FriendlyName="torture"/>\n')

    def start(self, expect=True):
        with open(self.log, "ab") as log:
            self.process = subprocess.Popen([str(self.binary), "--data-dir", str(self.data), "--port", str(self.port), "--bind", "127.0.0.1",
                                             "--transcode-dir", str(self.transcode)], stdout=log, stderr=log, env=self.env)
        end = time.time() + 20
        while time.time() < end and self.process.poll() is None:
            if self.call("/identity", timeout=2).status == 200:
                return True
            time.sleep(0.05)
        self.stop()
        if expect:
            raise SystemExit(f"SymPlex did not start on {self.port}, see {self.log}")
        return False

    def stop(self, how=signal.SIGTERM):
        if self.process and self.process.poll() is None:
            self.process.send_signal(how)
            try:
                self.process.wait(10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()

    @property
    def pid(self):
        return self.process.pid

    def alive(self):
        return self.process.poll() is None

    def call(self, path, params=None, method="GET", headers=None, body=None, timeout=REQUEST_LIMIT, limit=None):
        url = self.base + urllib.parse.quote(path, safe="/:%.-_~?=&")
        if params:
            url += "?" + (params if isinstance(params, str) else urllib.parse.urlencode(params, doseq=True))
        request = urllib.request.Request(url, data=body, method=method, headers={**CLIENT, **(headers or {})})
        started = time.time()
        try:
            with urllib.request.urlopen(request, timeout=timeout) as reply:
                return Reply(reply.status, {k.lower(): v for k, v in reply.headers.items()}, reply.read(limit) if limit else reply.read(), time.time() - started)
        except urllib.error.HTTPError as error:
            return Reply(error.code, {k.lower(): v for k, v in error.headers.items()}, error.read(), time.time() - started)
        except (OSError, urllib.error.URLError) as error:
            return Reply(0, {}, str(error).encode(), time.time() - started)
        except Exception as error:
            return Reply(-1, {}, f"{type(error).__name__}: {error}".encode(), time.time() - started)

    def children(self):
        """The ffmpeg and ffprobe processes this server has running, as (pid, command)."""
        out = subprocess.run(["ps", "-axww", "-o", "pid=,ppid=,command="], capture_output=True, text=True, errors="replace").stdout
        found = []
        for line in out.splitlines():
            fields = line.split(None, 2)
            if len(fields) == 3 and fields[1] == str(self.pid) and ("ffmpeg" in fields[2] or "ffprobe" in fields[2]):
                found.append((int(fields[0]), fields[2]))
        return found

    def session_folders(self):
        root = self.transcode / "SymPlex"
        return sorted(p.name for p in root.glob("session-*")) if root.exists() else []

    def open_files(self):
        out = subprocess.run(["lsof", "-n", "-P", "-p", str(self.pid)], capture_output=True, text=True, errors="replace").stdout
        return max(len(out.splitlines()) - 1, 0)

    def memory_mb(self):
        out = subprocess.run(["ps", "-o", "rss=", "-p", str(self.pid)], capture_output=True, text=True).stdout.strip()
        return int(out or 0) // 1024

    def panics(self):
        if not self.log.exists():
            return []
        return [line for line in self.log.read_text(errors="replace").splitlines() if "panicked" in line]

    def log_has(self, text):
        return text in self.log.read_text(errors="replace")

    def sections(self):
        return self.call("/library/sections").container.get("Directory", [])

    def idle(self, limit=120):
        end, quiet = time.time() + limit, 0
        while time.time() < end:
            activities = self.call("/activities")
            busy = activities.status != 200 or activities.container.get("size", 0) or any(s.get("refreshing") for s in self.sections())
            quiet = 0 if busy else quiet + 1
            if quiet >= 3:
                return True
            time.sleep(0.15)
        return False

    def add_library(self, name, kind, folder):
        scanners = {"movie": "Plex Movie", "show": "Plex TV Series", "artist": "Plex Music", "photo": "Plex Photo Scanner"}
        reply = self.call("/library/sections", {"name": name, "type": kind, "agent": "tv.plex.agents.none", "scanner": scanners[kind],
                                                "language": "en-US", "location": str(folder)}, "POST")
        if reply.status != 201:
            raise SystemExit(f"could not create library {name}: {reply.status}")
        return int(reply.container["Directory"][0]["key"])

    def items(self, section, kind=None):
        reply = self.call(f"/library/sections/{section}/all", {"type": kind} if kind else None)
        return reply.container.get("Metadata", [])

    def by_file(self, section, kind=None):
        """{file path: item} for every file the library lists."""
        out = {}
        for item in self.items(section, kind):
            for m in item.get("Media", []):
                for part in m.get("Part", []):
                    out[part.get("file")] = item
        return out


class Watchdog:
    """Asks /identity all the time a part runs and keeps the slowest answer."""

    def __init__(self, server):
        self.server, self.slowest, self.slowest_at, self.lost, self.stopped, self.asked = server, 0.0, "", 0, threading.Event(), 0
        self.peak = server.memory_mb()
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    def run(self):
        while not self.stopped.wait(0.2):
            reply = self.server.call("/identity", timeout=5)
            if not self.server.alive() and self.stopped.is_set():
                return
            self.asked += 1
            if reply.took > self.slowest:
                self.slowest, self.slowest_at = reply.took, time.strftime("%H:%M:%S")
            self.lost += reply.status != 200
            if self.asked % 3 == 0:
                self.peak = max(self.peak, self.server.memory_mb())

    def forget(self):
        """Drops what was measured while this program was too busy making files to measure well."""
        self.slowest = 0.0

    def finish(self):
        self.stopped.set()
        self.thread.join(6)


class Part:
    """One server and the checks every part ends with."""

    def __init__(self, name, args, env=None, transcode=None):
        self.name, self.args = name, args
        self.work = args.work / name
        remove(self.work)
        self.work.mkdir(parents=True)
        self.server = Server(args.bin, self.work, PORTS[name], env, transcode)
        self.again = []

    def __enter__(self):
        self.server.start()
        self.watchdog = Watchdog(self.server)
        self.files_at_start, self.memory_at_start = self.server.open_files(), self.server.memory_mb()
        return self

    def __exit__(self, kind, value, trace):
        try:
            if kind is None:
                self.verdict()
        finally:
            self.watchdog.finish()
            self.server.stop()

    def verdict(self):
        server, watchdog = self.server, self.watchdog
        if not check(f"{self.name}: the server is still running", server.alive()):
            return
        server.idle(60)
        for session in server.call("/transcode/sessions").container.get("TranscodeSession", []):
            server.call(UNIVERSAL + "stop", {"session": session["key"]})
        quiet = wait_for(lambda: not server.children() and not server.session_folders(), 20)
        check(f"{self.name}: no ffmpeg or ffprobe left running", not server.children(), [c[1][:80] for c in server.children()][:3])
        check(f"{self.name}: no conversion folder left", quiet or not server.session_folders(), server.session_folders()[:3])
        watchdog.finish()
        check(f"{self.name}: /identity answered within {IDENTITY_LIMIT:.0f}s throughout", watchdog.slowest <= IDENTITY_LIMIT and watchdog.lost == 0,
              f"slowest {watchdog.slowest * 1000:.0f} ms at {watchdog.slowest_at}, {watchdog.asked} asked, {watchdog.lost} unanswered")
        check(f"{self.name}: no panic in the log", not server.panics(), server.panics()[:3])
        files, memory = server.open_files(), server.memory_mb()
        check(f"{self.name}: open files back near the start", files <= self.files_at_start + 25, f"{self.files_at_start} -> {files}")
        if self.again:
            for request in self.again:
                server.call(*request)
            repeated = server.memory_mb()
            check(f"{self.name}: asking for the same again does not add memory", repeated <= memory + 100, f"{memory} -> {repeated} MB")
        else:
            check(f"{self.name}: memory back near the start", memory <= self.memory_at_start + 500, f"{self.memory_at_start} -> {memory} MB")
        check(f"{self.name}: memory never ballooned", watchdog.peak <= self.memory_at_start + 1500, f"peak {watchdog.peak} MB")


def remove(folder):
    if folder.exists():
        for path in folder.rglob("*"):
            if not path.is_symlink() and not path.is_fifo():
                try:
                    path.chmod(path.stat().st_mode | 0o700 if path.is_dir() else path.stat().st_mode | 0o600)
                except OSError:
                    pass
        shutil.rmtree(folder, ignore_errors=True)


def wait_for(what, seconds, step=0.2):
    end = time.time() + seconds
    while time.time() < end:
        found = what()
        if found:
            return found
        time.sleep(step)
    return what()


def probe_kinds(data, work, name):
    """The kinds of packets in a piece of converted stream."""
    path = work / f"{name}.probe"
    path.write_bytes(data)
    out = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "packet=codec_type", "-of", "csv=p=0", str(path)], capture_output=True, timeout=60)
    path.unlink()
    return {line.split(",")[0] for line in out.stdout.decode(errors="replace").split()}


def session_params(item, name, protocol="hls", container="mpegts", **more):
    return {"path": f"/library/metadata/{item}", "session": name, "directPlay": 0, "directStream": 0, "directStreamAudio": 0, "protocol": protocol,
            "subtitles": "none", "X-Plex-Client-Profile-Extra": TARGET.format(protocol=protocol, container=container), **more}


def playlist_lines(body):
    return [line for line in body.decode(errors="replace").splitlines() if line and not line.startswith("#")]


class Hls:
    """One conversion session over HLS, the way a player drives it."""

    def __init__(self, server, item, name, container="mpegts", client=None, **more):
        self.server, self.name = server, name
        self.headers = {"X-Plex-Client-Identifier": client} if client else {}
        master = server.call(UNIVERSAL + "start.m3u8", session_params(item, name, "hls", container, **more), headers=self.headers)
        self.status, self.listed, self.root, self.master = master.status, [], "", master
        if master.status != 200 or not playlist_lines(master.body):
            return
        child = playlist_lines(master.body)[-1]
        self.root = UNIVERSAL + child.rsplit("/", 1)[0]
        index = server.call(UNIVERSAL + child, headers=self.headers)
        self.status = index.status
        self.listed = playlist_lines(index.body) if index.status == 200 else []

    def segment(self, n, timeout=REQUEST_LIMIT):
        return self.server.call(f"{self.root}/{self.listed[n] if 0 <= n < len(self.listed) else f'{n:05}.ts'}", headers=self.headers, timeout=timeout)

    def stop(self):
        self.server.call(UNIVERSAL + "stop", {"session": self.name}, headers=self.headers)


def honest(reply):
    """A status that says what happened: data with 200, an error otherwise, never silence."""
    return 200 <= reply.status < 300 and len(reply.body) > 0 or 400 <= reply.status < 600


def convert(part, item, label, case, copy=False):
    """Plays the start, the middle and the end of one item converted over HLS. Returns (every piece played, what happened)."""
    mode = "copy" if copy else "convert"
    session = Hls(part.server, item, f"{label}-{mode}", directStream=int(copy), directStreamAudio=int(copy))
    try:
        if session.status != 200:
            return False, f"{mode} start {session.status}", honest(session.master) or 400 <= session.status < 600
        if not session.listed:
            return False, f"{mode} empty playlist", False
        count = len(session.listed)
        picks = sorted({0, count // 2, count - 1})
        if case.name.startswith("damaged-middle"):
            picks = list(range(count))
        seen, played, truthful = [], True, True
        for n in picks:
            reply = session.segment(n)
            kinds = probe_kinds(reply.body, part.work, f"{label}-{mode}") if reply.status == 200 and reply.body else set()
            wanted = "video" if case.picture else "audio"
            good = wanted in kinds
            seen.append(f"{n}:{reply.status}" + ("" if good or reply.status != 200 else f" without {wanted}"))
            truthful &= honest(reply) and (reply.status != 200 or bool(kinds))
            played &= good
            if case.name.startswith("damaged-middle") and not good and 0.35 < n / count < 0.6:
                played = played or all(s.endswith(":200") for s in seen[:-1])
        return played, f"{mode} {count} segments " + " ".join(seen[-6:]), truthful
    finally:
        session.stop()


def play_film(part, name, case, path, item):
    server = part.server
    if item is None:
        check(f"{name}: listed in the library", case.expect != "play", "not listed")
        return
    key = item["ratingKey"]
    meta = server.call(f"/library/metadata/{key}", timeout=10)
    check(f"{name}: details answer", meta.status == 200, meta.status)
    detail = (meta.container.get("Metadata") or [{}])[0]
    parts = [p for m in detail.get("Media", []) for p in m.get("Part", [])]
    if not parts:
        check(f"{name}: has a file to play", case.expect != "play")
        return
    size = path.stat().st_size
    direct = server.call(parts[0]["key"], headers={"Range": "bytes=0-99"}, timeout=15)
    with open(path, "rb") as source:
        first = source.read(100)
    exact = direct.status == 206 and direct.body == first if size else direct.status in (200, 416) and direct.body == b"" or direct.status == 416
    check(f"{name}: direct play sends the file's bytes", exact, f"{direct.status}, {len(direct.body)} bytes of {size}")
    results = [convert(part, key, name, case), convert(part, key, name, case, copy=True)]
    detail = "; ".join(r[1] for r in results)
    check(f"{name}: every answer is truthful", all(r[2] for r in results), detail)
    if case.expect == "play":
        check(f"{name}: plays", all(r[0] for r in results), detail)
    elif case.expect == "no":
        check(f"{name}: conversion is refused", not any(r[0] for r in results), detail)


def progressive(part, name, case, item):
    """A continuous stream must not answer 200 and then send nothing."""
    reply = part.server.call(UNIVERSAL + "start.mkv", session_params(item["ratingKey"], f"{name}-http", "http", "mkv"), limit=200_000, timeout=30)
    part.server.call(UNIVERSAL + "stop", {"session": f"{name}-http"})
    good = honest(reply) if case.expect != "play" else reply.status == 200 and len(reply.body) > 1000
    check(f"{name}: continuous stream is truthful", good, f"{reply.status}, {len(reply.body)} bytes")


def part_files(args):
    with Part("files", args) as part:
        server, library = part.server, part.work / "films"
        library.mkdir()
        cases, good = media.film_cases(part.work)
        made = media.lay_out(cases, library, args.only)
        hostile = {} if args.only and "name" not in args.only else media.hostile_names(library, good)
        traps = not args.only or "odd" in args.only
        if traps:
            media.hostile_files(library, good, part.work / "outside")
        part.watchdog.forget()
        started = time.time()
        section = server.add_library("Torture", "movie", library)
        finished = server.idle(150)
        check("files: the scan finishes", finished, f"{time.time() - started:.0f}s")
        check("files: the good film is listed", str(made["good"][1]) in server.by_file(section))
        listed = server.by_file(section)
        with concurrent.futures.ThreadPoolExecutor(3) as pool:
            list(pool.map(lambda kv: play_film(part, kv[0], kv[1][0], kv[1][1], listed.get(str(kv[1][1]))), made.items()))
        for name in ["good", "cut50-fast", "zero-bytes", "moov-removed", "noise-as-mp4", "damaged-middle", "no-sound"]:
            if name in made and str(made[name][1]) in listed:
                progressive(part, name, made[name][0], listed[str(made[name][1])])
        for name, path in hostile.items():
            item = listed.get(str(path))
            if not check(f"{name}: listed in the library", item is not None):
                continue
            play_film(part, name, media.Case(name, "play", None), path, item)
        if traps:
            check_traps(part, listed, library, section)


def check_traps(part, listed, library, section):
    server, odd = part.server, library / "odd"
    check("odd: a dangling link and a device are not films", not any(str(odd / n) in listed for n in ("dangling (2001).mkv", "zero device (2001).mkv")))
    check("odd: a named pipe is not a film", str(odd / "pipe (2001).mkv") not in listed)
    check("odd: a film behind a link out of the library is listed", str(odd / "linked outside" / "outside (2001).mp4") in listed)
    locked = listed.get(str(odd / "unreadable (2001).mp4"))
    if locked:
        key = (server.call(f"/library/metadata/{locked['ratingKey']}").container.get("Metadata") or [{}])[0]
        parts = [p for m in key.get("Media", []) for p in m.get("Part", [])]
        reply = server.call(parts[0]["key"], timeout=10) if parts else None
        check("odd: an unreadable film is an error, not an empty answer", reply is None or reply.status >= 400, reply and reply.status)
    for folder in ("pipes beside a film (2001)", "endless sidecar (2001)"):
        item = listed.get(str(library / folder / f"{folder}.mp4"))
        if not check(f"odd: the film in {folder} is listed", item is not None):
            continue
        key = item["ratingKey"]
        detail = (server.call(f"/library/metadata/{key}", timeout=10).container.get("Metadata") or [{}])[0]
        streams = [s for m in detail.get("Media", []) for p in m.get("Part", []) for s in p.get("Stream", [])]
        for stream in [s for s in streams if s.get("streamType") == 3]:
            reply = server.call(f"/library/streams/{stream['id']}", {"format": "vtt"}, timeout=10)
            check(f"odd: subtitle beside {folder} answers", reply.status != 0 and reply.status >= 400, reply.status)
        for what in ("thumb", "art", "theme"):
            if detail.get(what):
                reply = server.call(detail[what], timeout=10)
                check(f"odd: {what} of {folder} answers", reply.status != 0, reply.status)
    check("odd: a film beside a piped ignore file is listed", str(library / "piped ignore file" / "beside a piped ignore (2001).mp4") in listed)
    started = time.time()
    server.call(f"/library/sections/{section}/refresh", {"force": 1})
    time.sleep(0.5)
    check("odd: a forced rescan finishes too", server.idle(90), f"{time.time() - started:.0f}s")


def media_of(server, item, timeout=10):
    detail = (server.call(f"/library/metadata/{item['ratingKey']}", timeout=timeout).container.get("Metadata") or [{}])[0]
    parts = [p for m in detail.get("Media", []) for p in m.get("Part", [])]
    return detail, parts


def picture_of(part, url, what, empty=False):
    """A picture is either a real picture or an honest error, and never one that can run script.
    The stored original of an empty file is that empty file."""
    for params in (None, {"url": url, "width": 320, "height": 320}):
        request = (url if params is None else "/photo/:/transcode", params)
        part.again.append(request)
        reply = part.server.call(*request, timeout=30)
        kind = reply.headers.get("content-type", "")
        how = "as stored" if params is None else "resized"
        good = honest(reply) or empty and params is None and reply.status == 200
        check(f"{what}: picture {how} is honest", good and "svg" not in kind, f"{reply.status} {kind} {len(reply.body)} bytes")


def play_subtitle(part, name, item):
    server = part.server
    detail, parts = media_of(server, item)
    subtitles = [s for p in parts for s in p.get("Stream", []) if s.get("streamType") == 3]
    if not check(f"{name}: the subtitle is listed", bool(subtitles) or name == "sub-pgs-cut"):
        return
    for stream in subtitles[:1]:
        for wanted in ("", "vtt", "srt", "ass"):
            reply = server.call(f"/library/streams/{stream['id']}", {"format": wanted} if wanted else None, timeout=20)
            check(f"{name}: subtitle {wanted or 'as stored'} answers", reply.status != 0 and (reply.status != 200 or wanted == "" or reply.body.isascii() or
                  reply.body.decode("utf-8", "replace") is not None), f"{reply.status}, {len(reply.body)} bytes in {reply.took:.1f}s")
            if wanted == "vtt" and reply.status == 200:
                check(f"{name}: no script survives into WebVTT", b"<script" not in reply.body.lower() and b"onerror" not in reply.body.lower())
        for mode in ("burn", "segmented"):
            session = Hls(server, item["ratingKey"], f"{name}-{mode}", subtitles=mode, subtitleStreamID=stream["id"])
            reply = session.segment(0) if session.status == 200 and session.listed else session.master
            kinds = probe_kinds(reply.body, part.work, f"{name}-{mode}") if reply.status == 200 else set()
            check(f"{name}: the film plays with the subtitle {mode}", "video" in kinds, f"{session.status}, segment {reply.status} in {reply.took:.1f}s")
            if mode == "segmented" and session.status == 200:
                vtt = server.call(f"{session.root}/subtitles.vtt", timeout=20)
                check(f"{name}: segmented subtitles are WebVTT or absent", vtt.status == 404 or vtt.body.startswith(b"WEBVTT"), vtt.status)
            session.stop()
    if detail.get("thumb"):
        picture_of(part, detail["thumb"], name)


def check_subtitles_and_art(part, good, pictures):
    server, library = part.server, part.work / "subtitled"
    cases = media.subtitle_files()
    art = [n for n in pictures if n != "good.jpg"]
    made = {}
    for index, (name, (ext, data)) in enumerate(cases.items()):
        folder = library / f"{name} (2001)"
        folder.mkdir(parents=True)
        path = folder / f"{name} (2001).mp4"
        shutil.copy(good, path)
        (folder / f"{name} (2001).en.{ext}").write_bytes(data)
        if index < len(art):
            (folder / f"poster.{art[index].rsplit('.', 1)[1]}").write_bytes(pictures[art[index]])
        made[name] = path
    section = server.add_library("Subtitled", "movie", library)
    check("subtitles: the scan finishes", server.idle(120))
    listed = server.by_file(section)
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        def one(kv):
            item = listed.get(str(kv[1]))
            if check(f"{kv[0]}: the film is listed", item is not None):
                play_subtitle(part, kv[0], item)
        list(pool.map(one, made.items()))


def check_music(part):
    server, library = part.server, part.work / "music"
    files = media.music(part.work)
    for name, data in files.items():
        folder = library / f"Artist {name}" / f"Album {name}"
        folder.mkdir(parents=True)
        (folder / f"01 {name}.mp3").write_bytes(data)
    section = server.add_library("Torture music", "artist", library)
    check("music: the scan finishes", server.idle(90))
    tracks = server.by_file(section, 10)
    for name in files:
        item = tracks.get(str(library / f"Artist {name}" / f"Album {name}" / f"01 {name}.mp3"))
        if name in ("no-sound", "noise"):
            continue
        if not check(f"music {name}: listed", item is not None):
            continue
        detail, parts = media_of(server, item)
        reply = server.call(parts[0]["key"], headers={"Range": "bytes=0-99"}) if parts else None
        check(f"music {name}: direct play", reply is not None and reply.status == 206, reply and reply.status)
        if detail.get("thumb"):
            picture_of(part, detail["thumb"], f"music {name}")


def check_photos(part, pictures):
    server, library = part.server, part.work / "photos"
    library.mkdir()
    for name, data in pictures.items():
        (library / name).write_bytes(data)
    (library / "huge-but-real.png").write_bytes(media.png(20000, 20000))
    section = server.add_library("Torture photos", "photo", library)
    check("photos: the scan finishes", server.idle(120))
    listed = server.by_file(section)
    check("photos: the good picture is listed", str(library / "good.jpg") in listed)
    for path, item in listed.items():
        name = pathlib.Path(path).name
        detail, parts = media_of(server, item)
        if detail.get("thumb"):
            picture_of(part, detail["thumb"], f"photo {name}")
        if parts:
            picture_of(part, parts[0]["key"], f"photo {name} original", empty=pathlib.Path(path).stat().st_size == 0)


def part_library(args):
    with Part("library", args) as part:
        cases, good = media.film_cases(part.work)
        good = next(c for c in cases if c.name == "good")
        good_path = part.work / "good.mp4"
        good.build(good_path)
        pictures = media.pictures(part.work)
        if not args.only or "sub" in args.only or "art" in args.only:
            check_subtitles_and_art(part, good_path, pictures)
        if not args.only or "music" in args.only:
            check_music(part)
        if not args.only or "photo" in args.only:
            check_photos(part, pictures)


def films_library(part, names, seconds=60, ext="mp4", after=("-movflags", "+faststart")):
    """A library of good films, scanned; returns {name: (path, rating key)} and the section."""
    library = part.work / "films"
    master = media.clip(part.work / f"master.{ext}", seconds=seconds, after=after if ext == "mp4" else ())
    paths = {}
    for name in names:
        folder = library / f"{name} (2001)"
        folder.mkdir(parents=True)
        paths[name] = folder / f"{name} (2001).{ext}"
        shutil.copy(master, paths[name])
    section = part.server.add_library("Films", "movie", library)
    part.server.idle(120)
    listed = part.server.by_file(section)
    return {n: (p, listed[str(p)]["ratingKey"]) for n, p in paths.items() if str(p) in listed}, section


def download(server, key, headers=None):
    """Opens a direct download and hands back the open reply."""
    request = urllib.request.Request(server.base + key, headers={**CLIENT, **(headers or {})})
    return urllib.request.urlopen(request, timeout=20)


def drain(reply):
    """Reads to the end, short or not, without waiting longer than the socket's limit."""
    got = 0
    try:
        while chunk := reply.read(1 << 16):
            got += len(chunk)
    except Exception as error:
        return got, type(error).__name__
    return got, ""


def part_of_item(server, key):
    return media_of(server, {"ratingKey": key})[1][0]["key"]


def plays_now(part, key, label, client=None):
    session = Hls(part.server, key, label, client=client)
    reply = session.segment(0) if session.status == 200 and session.listed else session.master
    session.stop()
    return reply.status == 200 and "video" in probe_kinds(reply.body, part.work, label), f"{session.status}, segment {reply.status} in {reply.took:.1f}s"


def while_playing(part, films):
    server = part.server
    path, key = films["deleted"]
    link = part_of_item(server, key)
    reply = download(server, link)
    reply.read(1000)
    size = path.stat().st_size
    session = Hls(server, key, "deleted-while-converting")
    session.segment(0)
    path.unlink()
    got, error = drain(reply)
    check("deleted while sent: the download in progress completes", got + 1000 == size, f"{got + 1000}/{size} {error}")
    again = server.call(link, timeout=10)
    check("deleted: asking again is a 404", again.status == 404, again.status)
    far = session.segment(len(session.listed) - 1, timeout=45)
    check("deleted while converted: a later segment answers", honest(far), f"{far.status} in {far.took:.1f}s")
    session.stop()
    fresh = server.call(UNIVERSAL + "start.m3u8", session_params(key, "deleted-new"), timeout=20)
    check("deleted: a new conversion is refused", 400 <= fresh.status < 600, fresh.status)

    path, key = films["shortened"]
    link = part_of_item(server, key)
    reply = download(server, link)
    reply.read(1000)
    size = path.stat().st_size
    session = Hls(server, key, "shortened-while-converting")
    session.segment(0)
    os.truncate(path, size // 10)
    started = time.time()
    got, error = drain(reply)
    check("shortened while sent: the download ends instead of hanging", time.time() - started < 15, f"{got + 1000} of {size} {error}")
    past = server.call(link, headers={"Range": f"bytes={size - 10}-"}, timeout=10)
    check("shortened: a range past the new end is a 416", past.status == 416, past.status)
    far = session.segment(len(session.listed) - 1, timeout=45)
    check("shortened while converted: a later segment answers", honest(far), f"{far.status} in {far.took:.1f}s")
    session.stop()

    path, key = films["replaced"]
    link = part_of_item(server, key)
    path.write_bytes(b"not a film any more")
    reply = server.call(link, timeout=10)
    check("replaced by junk: direct play sends what is there", reply.status == 200 and reply.body == b"not a film any more", f"{reply.status} {len(reply.body)}")
    good, detail = plays_now(part, key, "replaced-by-junk")
    check("replaced by junk: conversion is refused", not good and detail.split()[0] != "0,", detail)


def growing(part):
    """A recording or download that is still arriving while it is scanned, sent and converted."""
    server, library = part.server, part.work / "growing"
    folder = library / "arriving (2001)"
    folder.mkdir(parents=True)
    whole = media.ts(part.work / "whole.ts", seconds=40).read_bytes()
    path = folder / "arriving (2001).ts"
    path.write_bytes(whole[:len(whole) // 4])
    done = threading.Event()

    def append():
        step = (len(whole) - len(whole) // 4) // 40
        for at in range(len(whole) // 4, len(whole), step):
            if done.wait(0.15):
                break
            with open(path, "ab") as out:
                out.write(whole[at:at + step])

    writer = threading.Thread(target=append)
    writer.start()
    try:
        section = server.add_library("Growing", "movie", library)
        server.idle(60)
        item = server.by_file(section).get(str(path))
        if not check("growing: the file is listed", item is not None):
            return
        size = path.stat().st_size
        reply = server.call(part_of_item(server, item["ratingKey"]), timeout=15)
        check("growing: direct play sends at least what had arrived", reply.status == 200 and len(reply.body) >= size and whole.startswith(reply.body), len(reply.body))
        good, detail = plays_now(part, item["ratingKey"], "growing")
        check("growing: it converts from the start", good, detail)
    finally:
        done.set()
        writer.join()


def vanishing_library(part):
    server, library = part.server, part.work / "vanishing"
    master = media.clip(part.work / "tiny.mp4", seconds=2)
    for n in range(150):
        folder = library / f"Vanishing {n:03} (2001)"
        folder.mkdir(parents=True)
        os.link(master, folder / f"Vanishing {n:03} (2001).mp4")
    server.call("/:/prefs", {"autoEmptyTrash": 1}, "PUT")
    section = server.add_library("Vanishing", "movie", library)
    server.idle(120)
    before = len(server.items(section))
    check("vanishing: the library is scanned", before == 150, before)
    away = part.work / "unplugged"
    for label, when in (("before the scan", 0.0), ("during the scan", 0.03), ("late in the scan", 0.2)):
        server.call(f"/library/sections/{section}/refresh", {"force": 1})
        time.sleep(when)
        library.rename(away)
        server.idle(120)
        kept = len(server.items(section))
        check(f"vanishing {label}: the library is not wiped", kept == before, f"{kept}/{before}")
        away.rename(library)
    library.rename(away)
    server.call(f"/library/sections/{section}/refresh")
    server.idle(60)
    library.mkdir()
    server.call(f"/library/sections/{section}/refresh")
    server.idle(60)
    check("an empty mount point does not wipe the library", len(server.items(section)) == before, len(server.items(section)))
    library.rmdir()
    away.rename(library)
    server.call(f"/library/sections/{section}/refresh")
    server.idle(120)
    check("vanishing: everything is still there when it returns", len(server.items(section)) == before, len(server.items(section)))


def transcode_folder(part, key):
    server = part.server
    root = server.transcode / "SymPlex"
    root.chmod(0o500)
    try:
        good, detail = plays_now(part, key, "read-only-folder")
        check("read-only transcode folder: an honest error", not good and not detail.startswith(("0,", "200,")), detail)
    finally:
        root.chmod(0o700)
    good, detail = plays_now(part, key, "writable-again")
    check("writable again: it plays", good, detail)

    session = Hls(server, key, "folder-deleted")
    first = session.segment(0)
    shutil.rmtree(server.transcode)
    later = session.segment(len(session.listed) // 2)
    again = session.segment(0)
    check("transcode folder deleted during playback: playback goes on", first.status == 200 and later.status == 200 and again.status == 200,
          f"{first.status} {later.status} {again.status}")
    session.stop()
    good, detail = plays_now(part, key, "after-deleted")
    check("transcode folder deleted: a new session works", good, detail)


def finished_segments(server):
    return sum(len(path.read_text().splitlines()) for path in server.transcode.rglob("list.csv"))


def signalled_ffmpeg(part):
    server = part.server
    long = part.work / "long"
    long.mkdir()
    film = long / "Long (2001)" / "Long (2001).mp4"
    film.parent.mkdir()
    media.clip(film, seconds=900, size="640x360", after=("-movflags", "+faststart"))
    section = server.add_library("Long", "movie", long)
    server.idle(120)
    key = server.by_file(section)[str(film)]["ratingKey"]
    session = Hls(server, key, "killed")
    session.segment(0)
    pids = conversion_of(server)
    check("ffmpeg of the session is found", bool(pids), pids)
    for pid in pids:
        os.kill(pid, signal.SIGKILL)
    count = len(session.listed)
    first, second = session.segment(count // 2), session.segment(count // 2)
    check("ffmpeg killed: the request answers and the next one works", honest(first) and second.status == 200, f"{first.status} then {second.status}")
    session.stop()
    wait_for(lambda: not server.children(), 10)

    session = Hls(server, key, "stopped-signal")
    session.segment(0)
    frozen = conversion_of(server)
    for pid in frozen:
        os.kill(pid, signal.SIGSTOP)
    try:
        if check("the running ffmpeg is found and frozen", bool(frozen), frozen):
            wanted = finished_segments(server)
            first = session.segment(wanted, timeout=60)
            check("ffmpeg frozen: the request ends in time", honest(first) and first.took < REQUEST_LIMIT, f"{first.status} in {first.took:.0f}s")
            second = session.segment(wanted, timeout=60)
            check("ffmpeg frozen: asking again gets the segment", second.status == 200, f"segment {wanted}: {second.status} in {second.took:.0f}s")
    finally:
        for pid, _ in server.children():
            if pid in frozen:
                os.kill(pid, signal.SIGCONT)
        session.stop()


def conversion_of(server):
    """PIDs of this server's ffmpeg runs."""
    return [pid for pid, command in server.children() if "ffmpeg" in command.split()[0]]


STAND_INS = {
    "exits": "#!/bin/sh\nexit 1\n",
    "garbage": "#!/bin/sh\nhead -c 100000 /dev/urandom\nhead -c 100000 /dev/urandom >&2\nexit 0\n",
    "hangs": "#!/bin/sh\nexec sleep 600\n",
    "missing": None,
}


def broken_tools(args, only):
    """The same scanned library, played by servers whose ffmpeg and ffprobe are broken."""
    for kind, script in STAND_INS.items():
        if only and only not in f"tools-{kind}":
            continue
        with Part("moments", args) as setup:
            films, section = films_library(setup, ["good"], seconds=20)
            later = setup.work / "films" / "later (2001)"
        tools = setup.work / "tools"
        tools.mkdir()
        if script:
            for name in ("ffmpeg", "ffprobe"):
                (tools / name).write_text(script)
                (tools / name).chmod(0o755)
        env = {**os.environ, **OFFLINE, "PATH": str(tools) if script is None else f"{tools}:/usr/bin:/bin"}
        server = Server(args.bin, setup.work, PORTS["moments"], env)
        real = Server(args.bin, setup.work, PORTS["moments"])
        server.start()
        setup.server, setup.watchdog = server, Watchdog(server)
        try:
            path, key = films["good"]
            direct = server.call(part_of_item(server, key), headers={"Range": "bytes=0-99"}, timeout=10)
            check(f"tools {kind}: direct play still works", direct.status == 206, direct.status)
            reply = server.call(UNIVERSAL + "start.m3u8", session_params(key, f"{kind}-hls"), timeout=60)
            if reply.status == 200:
                child = playlist_lines(reply.body)[-1]
                root = UNIVERSAL + child.rsplit("/", 1)[0]
                reply = server.call(f"{root}/00000.ts", timeout=60)
            check(f"tools {kind}: converting is an error in time", 400 <= reply.status < 600 and reply.took < REQUEST_LIMIT, f"{reply.status} in {reply.took:.1f}s")
            server.call(UNIVERSAL + "stop", {"session": f"{kind}-hls"})
            flow = server.call(UNIVERSAL + "start.mkv", session_params(key, f"{kind}-http", "http", "mkv"), timeout=60, limit=200_000)
            good = 400 <= flow.status < 600 or kind == "garbage" and flow.status == 200 and flow.body
            check(f"tools {kind}: a continuous stream is no empty 200", good and flow.took < REQUEST_LIMIT, f"{flow.status}, {len(flow.body)} bytes in {flow.took:.1f}s")
            server.call(UNIVERSAL + "stop", {"session": f"{kind}-http"})
            if kind != "hangs":
                later.mkdir()
                shutil.copy(path, later / "later (2001).mp4")
                server.call(f"/library/sections/{section}/refresh")
                check(f"tools {kind}: a scan still finishes", server.idle(60))
            check(f"tools {kind}: the server is alive", server.alive() and server.call("/identity", timeout=2).status == 200)
            check(f"tools {kind}: no panic", not server.panics(), server.panics()[:2])
        finally:
            setup.watchdog.finish()
            server.stop()
        if kind == "hangs":
            continue
        real.start()
        try:
            real.call(f"/library/sections/{section}/refresh")
            real.idle(60)
            item = real.by_file(section).get(str(later / "later (2001).mp4"))
            _, parts = media_of(real, item) if item else (None, [])
            check(f"tools {kind}: a film added while they were broken is read once they work", bool(parts) and bool(parts[0].get("Stream")))
        finally:
            real.stop()


def full_disk(args):
    if not shutil.which("hdiutil"):
        return print("skip  full disk: only macOS can make a small disk without asking", flush=True)
    work = args.work / "disk"
    remove(work)
    mount = work / "mount"
    mount.mkdir(parents=True)
    image = work / "small.dmg"
    subprocess.run(["hdiutil", "create", "-size", "12m", "-fs", "HFS+", "-volname", "torture", str(image)], capture_output=True, check=True, timeout=60)
    subprocess.run(["hdiutil", "attach", "-nobrowse", "-mountpoint", str(mount), str(image)], capture_output=True, check=True, timeout=60)
    try:
        with Part("moments", args, transcode=mount) as part:
            films, _ = films_library(part, ["good"], seconds=60)
            key = films["good"][1]
            filler = mount / "filler"
            with open(filler, "wb", buffering=0) as out:
                try:
                    while out.write(bytes(65536)):
                        pass
                except OSError:
                    pass
            session = Hls(part.server, key, "full-disk")
            reply = session.segment(0) if session.status == 200 and session.listed else session.master
            kinds = probe_kinds(reply.body, part.work, "full-disk") if reply.status == 200 else set()
            check("full disk: an answer in time that tells the truth", honest(reply) and (reply.status != 200 or "video" in kinds),
                  f"{session.status}, segment {reply.status}, {len(reply.body)} bytes {sorted(kinds)} in {reply.took:.1f}s {sorted(os.listdir(mount))}")
            session.stop()
            filler.unlink()
            good, detail = plays_now(part, key, "space-again")
            check("space again: it plays", good, detail)
    finally:
        subprocess.run(["hdiutil", "detach", "-force", str(mount)], capture_output=True, timeout=60)
        remove(work)


def part_moments(args):
    wanted = lambda name: not args.only or name in args.only or args.only in name
    if wanted("playing") or wanted("growing") or wanted("vanishing") or wanted("folder") or wanted("signal"):
        with Part("moments", args) as part:
            films, _ = films_library(part, ["deleted", "shortened", "replaced", "steady"])
            key = films["steady"][1]
            if wanted("playing"):
                while_playing(part, films)
            if wanted("growing"):
                growing(part)
            if wanted("vanishing"):
                vanishing_library(part)
            if wanted("folder"):
                transcode_folder(part, key)
            if wanted("signal"):
                signalled_ffmpeg(part)
    if wanted("disk"):
        full_disk(args)
    if wanted("tools") or (args.only or "").startswith("tools"):
        broken_tools(args, args.only if (args.only or "").startswith("tools-") else None)


def raw(server, payload, read=65536, timeout=10):
    """Sends bytes as they are and hands back what comes, for requests no library would send."""
    with socket.create_connection(("127.0.0.1", server.port), timeout=timeout) as link:
        got = b""
        try:
            link.sendall(payload)
            while len(got) < read and (chunk := link.recv(65536)):
                got += chunk
        except (TimeoutError, ConnectionError):
            pass
        return got


def status_of(answer):
    words = answer.split(None, 2)
    return int(words[1]) if len(words) > 1 and words[0].startswith(b"HTTP/") and words[1].isdigit() else 0


def head_of(server, path, extra=""):
    return f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Plex-Client-Identifier: torture\r\nConnection: close\r\n{extra}\r\n".encode()


RANGES = ["bytes=99999999999999999999-", "bytes=-0", "bytes=5-2", "bytes=abc-def", "bytes=-5000000000", "bytes=-", "bytes=", "items=0-1", "bytes",
          "bytes=18446744073709551615-18446744073709551615", "bytes=0-18446744073709551616", "bytes=-18446744073709551616", "bytes= 0 - 1 ", "bytes=-1-5",
          "bytes=0-0,1-1,2-2", "bytes=" + ",".join(f"{n}-{n}" for n in range(2000)), "bytes=0-", "bytes=1-1", "bytes=-1", "=0-1", "bytes==0-1", "bytes=+1-+5"]


def ranges(part, key, data):
    server, size = part.server, len(data)
    link = part_of_item(server, key)
    wrong = []
    for value in [*RANGES, f"bytes={size}-", f"bytes={size - 1}-", f"bytes={size + 10}-{size + 20}", f"bytes=0-{size * 2}"]:
        reply = server.call(link, headers={"Range": value}, timeout=10)
        span = re.fullmatch(r"bytes (\d+)-(\d+)/(\d+)", reply.headers.get("content-range", ""))
        if reply.status == 200:
            good = reply.body == data
        elif reply.status == 206:
            good = bool(span) and reply.body == data[int(span[1]):int(span[2]) + 1] and int(span[3]) == size
        else:
            good = reply.status in (400, 416, 431)
        if not good:
            wrong.append((value[:40], reply.status, len(reply.body), reply.headers.get("content-range")))
    check("ranges: every odd Range answers truthfully", not wrong, wrong[:4])
    for path in (link, "/identity", "/library/sections", UNIVERSAL + "start.m3u8", UNIVERSAL + "start.mkv"):
        answer = raw(server, head_of(server, path).replace(b"GET", b"HEAD", 1))
        check(f"HEAD {path.split('/')[-1]}: headers and no body", status_of(answer) != 0 and status_of(answer) < 500 and answer.endswith(b"\r\n\r\n"),
              f"{status_of(answer)}, {len(answer)} bytes")


def dropped_connections(part, key):
    server = part.server
    link = part_of_item(server, key)

    def one(_):
        with socket.create_connection(("127.0.0.1", server.port), timeout=10) as conn:
            conn.sendall(head_of(server, link))
            return len(conn.recv(1000))

    with concurrent.futures.ThreadPoolExecutor(20) as pool:
        got = list(pool.map(one, range(200)))
    check("200 connections closed mid-file: each got bytes first", all(got), got.count(0))
    for n in range(8):
        with socket.create_connection(("127.0.0.1", server.port), timeout=20) as conn:
            query = urllib.parse.urlencode(session_params(key, f"dropped-{n}", "http", "mkv"))
            conn.sendall(head_of(server, f"{UNIVERSAL}start.mkv?{query}"))
            conn.recv(1000)
    check("8 converted streams closed mid-way: ffmpeg goes with them", wait_for(lambda: not server.children(), 15), server.children()[:3])


def slow_readers(part, key):
    server = part.server
    link = part_of_item(server, key)
    slow = [socket.create_connection(("127.0.0.1", server.port), timeout=20) for _ in range(5)]
    half = []
    try:
        for conn in slow:
            conn.sendall(head_of(server, link))
        for _ in range(100):
            conn = socket.create_connection(("127.0.0.1", server.port), timeout=20)
            conn.sendall(b"GET /identity HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Sl")
            half.append(conn)
        for _ in range(5):
            for conn in slow:
                conn.recv(1)
            time.sleep(1)
        reply = server.call("/identity", timeout=2)
        check("slow readers and half-sent requests: others are served", reply.status == 200, f"{reply.status} in {reply.took:.1f}s")
        half[0].settimeout(45)
        started = time.time()
        try:
            closed = half[0].recv(100)
        except TimeoutError:
            closed = None
        except ConnectionError:
            closed = b""
        check("a request that never finishes its headers is closed", closed is not None, f"after {time.time() - started:.0f}s")
    finally:
        for conn in slow + half:
            conn.close()


def segments(part, films):
    server = part.server
    key, other = films["first"][1], films["second"][1]
    session = Hls(server, key, "segments")
    count = len(session.listed)
    check("segments: the film is listed", count > 3, count)
    order = [count - 1, 0, count // 2, 1, count - 2, 2]
    got = [session.segment(n).status for n in order]
    check("segments out of order and far ahead", got == [200] * len(order), got)
    for name in ("-1", "99999999", str(count), "abc", "", "%00", "999999999999999999999999", "../../index", "%2e%2e%2f%2e%2e%2fserver"):
        reply = server.call(f"{session.root}/{name}.ts", timeout=10)
        check(f"segment '{name}': refused", 400 <= reply.status < 500, reply.status)
    spelt = server.call(f"{session.root}/0.0.ts", timeout=10)
    check("segment '0.0': the first segment or a refusal", spelt.status >= 400 or spelt.body == session.segment(0).body, spelt.status)
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        twice = list(pool.map(session.segment, [count // 3] * 2))
    check("the same segment twice at once", all(r.status == 200 for r in twice) and twice[0].body == twice[1].body, [r.status for r in twice])

    rng, answers, started = random.Random(media.SEED), [], time.time()
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        def seek(n):
            time.sleep(max(0, started + n * 0.2 - time.time()))
            return session.segment(rng.randrange(count))
        answers = list(pool.map(seek, range(100)))
    check("100 random seeks in 20s: each answers in time", all(honest(r) for r in answers), sorted({r.status for r in answers}))
    check("after the seeking it still plays", session.segment(0).status == 200 and session.segment(count - 1).status == 200)

    clash = Hls(server, other, "segments")
    reply = clash.segment(0)
    old = session.segment(0)
    check("the same session name for another film: the newest wins cleanly", reply.status == 200 and honest(old), f"{reply.status} {old.status}")
    session.stop()

    for path, params in (("stop", {"session": "never-started"}), ("ping", {"session": "never-started"}), ("stop", {}), ("ping", {})):
        reply = server.call(UNIVERSAL + path, params)
        check(f"{path} of a session that does not exist", reply.status != 0 and reply.status < 500, reply.status)
    session = Hls(server, key, "stopped")
    session.segment(0)
    session.stop()
    reply = server.call(UNIVERSAL + "ping", {"session": "stopped"})
    check("ping after stop", reply.status in (200, 404), reply.status)
    reply = session.segment(1)
    check("segment after stop", reply.status == 404, reply.status)
    timeline = server.call("/:/timeline", {"ratingKey": key, "state": "playing", "time": "1e999", "duration": "-5", "X-Plex-Session-Identifier": "x"})
    check("timeline with nonsense times", timeline.status != 0 and timeline.status < 500, timeline.status)


ODD_PLAYBACK = [
    ("offset", ["-100", "1e308", "NaN", "inf", "99999999", "abc"]), ("videoResolution", ["abc", "0x0", "-1x-1", "99999x99999", "x"]),
    ("maxVideoBitrate", ["-1", "0", "99999999999999999999", "abc"]), ("videoBitrate", ["1", "-5"]), ("mediaIndex", ["99", "-1", "abc"]),
    ("partIndex", ["99", "-1"]), ("path", ["/library/metadata/999999", "/library/metadata/abc", "", "file:///etc/passwd", "http://127.0.0.1:1/x"]),
    ("protocol", ["nonsense", ""]), ("subtitleStreamID", ["999999", "-1", "abc"]), ("audioStreamID", ["999999", "-1"]),
    ("subtitleSize", ["-100", "999999999"]), ("secondsPerSegment", ["-1", "0", "99999999"]), ("session", ["../../x", "a" * 5000, "", "\x00"]),
    ("X-Plex-Client-Profile-Extra", ["add-transcode-target(" * 500, "add-limitation(scope=videoCodec&scopeName=*&type=upperBound&name=video.width&value=-1)",
                                     "append-transcode-target-codec(type=videoProfile&context=streaming&videoCodec=;rm -rf&protocol=hls)"]),
]


def odd_playback(part, key):
    server = part.server
    wrong = []
    for name, values in ODD_PLAYBACK:
        for number, value in enumerate(values):
            params = {**session_params(key, f"odd-{name}-{number}"), name: value}
            reply = server.call(UNIVERSAL + "start.m3u8", params, timeout=20)
            if not (honest(reply) and reply.status < 500):
                wrong.append((name, value[:30], reply.status))
            elif reply.status == 200 and b"#EXTM3U" not in reply.body:
                wrong.append((name, value[:30], "not a playlist"))
            decision = server.call(UNIVERSAL + "decision", params, timeout=20)
            if not (decision.status and decision.status < 500):
                wrong.append(("decision " + name, value[:30], decision.status))
            server.call(UNIVERSAL + "stop", {"session": params["session"]})
    check("playback requests with nonsense values answer sensibly", not wrong, wrong[:6])


def crowd(part, key):
    server = part.server

    def view(n):
        session = Hls(server, key, f"viewer-{n}", client=f"viewer-{n}")
        if session.status != 200 or not session.listed:
            return session, session.master
        return session, session.segment(n % len(session.listed), timeout=REQUEST_LIMIT)

    before = {pid for pid, _ in server.children()}
    with concurrent.futures.ThreadPoolExecutor(30) as pool:
        viewers = list(pool.map(view, range(30)))
    statuses = [reply.status for _, reply in viewers]
    check("30 viewers at once: every one is answered", all(honest(r) for _, r in viewers), {s: statuses.count(s) for s in set(statuses)})
    check("30 viewers at once: most are served", statuses.count(200) >= 6, statuses.count(200))
    for session, _ in viewers:
        session.stop()
    check("30 viewers gone: none of their ffmpeg runs stays", wait_for(lambda: {pid for pid, _ in server.children()} <= before, 15),
          len({pid for pid, _ in server.children()} - before))


def odd_requests(part, key, section):
    server = part.server
    every = f"/library/sections/{section}/all"
    queries = ["%zz", "%", "%e2%28%a1", "a=%00", "title=%00&title!=%ff", "&" * 10000, "=".join("a" * 100), "title=" + "x" * 60000,
               "&".join(f"id={n}" for n in range(10000)), "push=1&" * 2000 + "title=a", "pop=1&" * 500, "or=1&or=1&or=1", "sort=" + "title," * 3000,
               "sort=nonsense:desc", "type=999999999999999999999", "type=abc", "X-Plex-Container-Size=-1", "X-Plex-Container-Size=99999999999999999999",
               "X-Plex-Container-Start=-5", "X-Plex-Container-Start=18446744073709551615&X-Plex-Container-Size=18446744073709551615",
               "year>>=abc", "year<<=99999999999999999999", "title==", "=", "==", "a[b]=c", "viewCount>=-1&unwatched=2", "group=nonsense",
               "limit=-1", "limit=99999999999999999999", "duration>>=1e999", "addedAt>>=-9999999999999d", "originallyAvailableAt<<=%2B99999999w"]
    paths = [every, "/hubs/search", "/library/all", f"/library/sections/{section}/search", "/library/search", "/hubs", "/playQueues"]
    wrong = []
    for query in queries:
        for path in paths[:5]:
            method = "GET"
            prefix = "query=" if "search" in path else ""
            answer = raw(server, head_of(server, f"{path}?{prefix}{query}"), timeout=15)
            if not 0 < status_of(answer) < 500:
                wrong.append((path, query[:30], status_of(answer)))
    check("strange query text answers sensibly", not wrong, wrong[:6])
    for name, path in {"64 KB path": "/library/" + "a" * 65536, "deep path": "/library" * 5000, "dots": "/web/../../../etc/passwd",
                       "coded dots": "/web/%2e%2e/%2e%2e/%2e%2e/etc/passwd", "NUL path": "/library/metadata/1%00/thumb",
                       "slashes": "/web/..%2f..%2f..%2fetc%2fpasswd", "resource": "/:/resources/..%2f..%2f..%2fetc%2fpasswd",
                       "bad UTF-8 path": "/library/%ff%fe", "huge number": "/library/metadata/99999999999999999999999"}.items():
        answer = raw(server, head_of(server, path), timeout=15)
        check(f"{name}: refused without a fuss", 0 < status_of(answer) < 500 and b"root:" not in answer, status_of(answer))
    for name, payload in {"huge header": head_of(server, "/identity", "X-Big: " + "a" * 200000 + "\r\n"),
                          "many headers": head_of(server, "/identity", "".join(f"X-{n}: 1\r\n" for n in range(5000))),
                          "no request line": b"\r\n\r\n\r\n", "binary rubbish": random.Random(media.SEED).randbytes(5000),
                          "TLS rubbish": b"\x16\x03\x01\xff\xff" + bytes(2000), "bad length": b"POST /log HTTP/1.1\r\nContent-Length: -5\r\n\r\n",
                          "two lengths": b"POST /log HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab"}.items():
        raw(server, payload, timeout=3)
        check(f"{name}: the server carries on", server.call("/identity", timeout=2).status == 200)

    bodies = [b"", b"{", b"[" * 100000, b'{"a":' * 50000, b"<a>" * 50000, b"\xff\xfe\x00", b"null", b"123", b'{"name":{"$ne":1},"password":[]}',
              b'{"name":"' + b"x" * 1_000_000 + b'"}', b"\x89PNG\r\n\x1a\n" + bytes(20), media.png(20000, 20000), b"\xff\xd8\xff"]
    targets = [("/symplex/users", "POST"), ("/symplex/sign-in", "POST"), ("/symplex/setup", "POST"), ("/log", "POST"),
               (f"/library/metadata/{key}/posters", "POST"), (f"/library/metadata/{key}/subtitles", "POST"), ("/playlists/upload", "POST"),
               (f"/library/metadata/{key}", "PUT"), ("/:/prefs", "PUT"), ("/livetv/dvrs", "POST"), ("/playQueues", "POST"), ("/library/sections", "POST")]
    wrong = []
    for path, method in targets:
        for number, body in enumerate(bodies):
            kind = ["application/json", "text/xml", "image/png", "multipart/form-data; boundary="][number % 4]
            reply = server.call(path, method=method, body=body, headers={"Content-Type": kind}, timeout=30)
            if not 0 < reply.status < 500:
                wrong.append((method, path, body[:12], reply.status, reply.took))
    check("broken request bodies are refused sensibly", not wrong, wrong[:6])
    reply = server.call(f"/library/metadata/{key}/posters", method="POST", body=bytes(50_000_000), timeout=30)
    check("a 50 MB upload is refused or accepted without harm", 0 <= reply.status < 500 and server.call("/identity", timeout=2).status == 200, reply.status)
    for name, payload in {"chunked body cut off": b"POST /log HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n1000\r\nhalf",
                          "length far beyond the body": b"POST /log HTTP/1.1\r\nHost: a\r\nContent-Length: 999999999999\r\n\r\nhalf",
                          "chunk size nonsense": b"POST /log HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffffff\r\n"}.items():
        raw(server, payload, timeout=3)
        check(f"{name}: the server carries on", server.call("/identity", timeout=2).status == 200)


def part_clients(args):
    wanted = lambda name: not args.only or args.only in name
    with Part("clients", args) as part:
        films, section = films_library(part, ["first", "second"], seconds=120)
        key = films["first"][1]
        if wanted("ranges"):
            ranges(part, key, films["first"][0].read_bytes())
        if wanted("dropped"):
            dropped_connections(part, key)
        if wanted("slow"):
            slow_readers(part, key)
        if wanted("segments"):
            segments(part, films)
        if wanted("playback"):
            odd_playback(part, key)
        if wanted("crowd"):
            crowd(part, key)
        if wanted("requests"):
            odd_requests(part, key, section)


class Channels:
    """A fake broadcaster: every channel is broken in its own way, and the guide can be swapped."""

    NAMES = ["good", "closes", "stalls", "garbage", "halves", "changes", "busy", "page", "empty", "drips", "drops",
             "hls-missing", "hls-redirect", "hls-frozen", "hls-junk", "hls-deep"]

    def __init__(self, work):
        self.plain = media.ts(work / "channel.ts", seconds=12).read_bytes()
        media.ffmpeg("-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=8", "-f", "lavfi", "-i", "sine=duration=8", "-c:v", "mpeg2video",
                     "-c:a", "ac3", "-ac", "6", "-f", "mpegts", out=work / "other.ts")
        self.other, self.clip = (work / "other.ts").read_bytes(), work / "channel.ts"
        self.guide, self.open, self.down, self.closing = b"", 0, False, threading.Event()
        tuner = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def send(self, body, kind="application/octet-stream", code=200, headers=()):
                self.send_response(code)
                self.send_header("Content-Type", kind)
                self.send_header("Content-Length", str(len(body)))
                for name, value in headers:
                    self.send_header(name, value)
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self):
                with contextlib.suppress(OSError):
                    tuner.answer(self, urllib.parse.urlparse(self.path).path)

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.base = f"http://127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def answer(self, handler, path):
        name = path.strip("/").removesuffix(".m3u8")
        rng = random.Random(media.SEED)
        if path == "/guide.xml":
            return handler.send(self.guide, "text/xml")
        if path == "/hls-redirect.m3u8":
            return handler.send(b"", code=302, headers=[("Location", path)])
        if path == "/hls-missing.m3u8":
            lines = "".join(f"#EXTINF:2,\nnothing{n}.ts\n" for n in range(5))
            return handler.send(f"#EXTM3U\n#EXT-X-TARGETDURATION:2\n{lines}".encode(), "application/vnd.apple.mpegurl")
        if path == "/hls-frozen.m3u8":
            return handler.send(b"#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:2,\nfrozen.ts\n", "application/vnd.apple.mpegurl")
        if path == "/frozen.ts":
            return handler.send(self.plain[:188 * 2000], "video/mp2t")
        if path == "/hls-junk.m3u8":
            return handler.send(b"#EXTM3U\n" + rng.randbytes(4000), "application/vnd.apple.mpegurl")
        if path == "/hls-deep.m3u8":
            return handler.send(b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nhls-deep.m3u8\n", "application/vnd.apple.mpegurl")
        if name == "busy":
            return handler.send(b"", code=503)
        if name == "page":
            return handler.send(b"<html><body>Sign in to continue</body></html>", "text/html")
        if name == "empty":
            return handler.send(b"", "video/mp2t")
        if name not in self.NAMES or self.down and name == "drops":
            return handler.send(b"", code=404)
        handler.send_response(200)
        handler.send_header("Content-Type", "video/mpeg")
        handler.end_headers()
        self.open += 1
        try:
            self.broadcast(handler, name, rng)
        finally:
            self.open -= 1

    def broadcast(self, handler, name, rng):
        if name in ("good", "drops"):
            feed = subprocess.Popen(["ffmpeg", "-nostdin", "-v", "error", "-re", "-stream_loop", "-1", "-i", str(self.clip), "-c", "copy",
                                     "-f", "mpegts", "pipe:1"], stdout=subprocess.PIPE)
            try:
                while (chunk := feed.stdout.read1(1 << 16)) and not self.closing.is_set() and not (self.down and name == "drops"):
                    handler.wfile.write(chunk)
            finally:
                feed.kill()
                feed.wait()
        elif name == "closes":
            handler.wfile.write(self.plain[:len(self.plain) // 3])
        elif name == "stalls":
            handler.wfile.write(self.plain[:len(self.plain) // 3])
            while not (self.closing.wait(0.2) or hung_up(handler.connection)):
                pass
        elif name == "garbage":
            while not self.closing.wait(0.05):
                handler.wfile.write(rng.randbytes(20000))
        elif name == "drips":
            for byte in self.plain:
                if self.closing.wait(1):
                    return
                handler.wfile.write(bytes([byte]))
        else:
            source = self.plain if name == "halves" else self.plain + self.other + self.plain
            at = 0
            while not self.closing.is_set():
                step = rng.randrange(1, 20000)
                chunk = source[at % len(source):at % len(source) + step]
                handler.wfile.write(chunk[:-100] if name == "halves" and rng.random() < 0.2 else chunk)
                at += step
                time.sleep(step / (len(self.plain) / 10))

    def finish(self):
        self.closing.set()
        self.server.shutdown()


def hung_up(link):
    return bool(select.select([link], [], [], 0)[0]) and link.recv(1, socket.MSG_PEEK) == b""


def xmltv(programmes, channels=Channels.NAMES, category="Series"):
    def stamp(t):
        return t if isinstance(t, str) else time.strftime("%Y%m%d%H%M%S +0000", time.gmtime(t))

    out = ['<?xml version="1.0" encoding="UTF-8"?>', "<tv>"]
    out += [f'<channel id="{name}"><display-name>{name}</display-name><lcn>{n}</lcn></channel>' for n, name in enumerate(channels, 1)]
    out += [f'<programme start="{stamp(a)}" stop="{stamp(b)}" channel="{c}"><title>{t}</title><desc>made up</desc><category>{category}</category></programme>' for c, t, a, b in programmes]
    return "\n".join(out + ["</tv>"]).encode()


def broken_guides(now):
    good = xmltv([("good", "Now", now - 600, now + 3600)])
    laughs = "".join(f'<!ENTITY l{n} "{("&l" + str(n - 1) + ";") * 10 if n else "ha"}">' for n in range(12))
    text = lambda size: gzip.compress(b'<tv><channel id="good"><display-name>good</display-name></channel><programme start="20270101000000" '
                                      b'stop="20270101010000" channel="good"><title>' + b"a" * size + b"</title></programme></tv>", 1)
    return {
        "cut off": good[:len(good) // 2],
        "not XML": random.Random(media.SEED).randbytes(100_000),
        "a web page": b"<html><body>Not found</body></html>",
        "empty": b"",
        "entities that multiply": f'<?xml version="1.0"?><!DOCTYPE tv [{laughs}]><tv><channel id="&l11;"><display-name>&l11;</display-name></channel></tv>'.encode(),
        "nonsense dates": xmltv([("good", "a", "99999999999999", "0"), ("good", "b", "garbage", "-1 +9999"), ("good", "c", "20270230256161 +9900", ""),
                                 ("good", "d", "00000101000000", "99991231235959"), ("good", "e", "2027", "2027")]),
        "deeply nested": b"<tv>" + b"<a>" * 500_000,
        "two million empty channels": gzip.compress(b"<tv>" + b'<channel id="x"/>' * 2_000_000 + b"</tv>", 1),
        "a 400 MB title, packed": text(400_000_000),
        "a cut gzip": gzip.compress(good)[:40],
    }


def tune_channel(part, dvr, number, name, client):
    return part.server.call(f"/livetv/dvrs/{dvr}/channels/{number}/tune", method="POST", headers={"X-Plex-Client-Identifier": client}, timeout=REQUEST_LIMIT)


def live_base(reply):
    return reply.container["Metadata"][0]["Media"][0]["Part"][0]["key"].rsplit("/", 1)[0]


def leave(server, base, client):
    session = base.split("/livetv/sessions/")[1].split("/")[0]
    server.call("/:/timeline", {"key": f"/livetv/sessions/{session}", "state": "stopped"}, headers={"X-Plex-Client-Identifier": client})


def channel_numbers(server, dvr):
    channels = server.call(f"/tv.plex.providers.epg.xmltv:{dvr}/lineups/dvr/channels").container.get("Channel", [])
    return {c.get("title", c.get("callSign")): c["vcn"] for c in channels}


def watch_broken(part, tuner, dvr, only):
    server = part.server

    def one(numbered):
        number, name = numbered
        client = f"tv-{name}"
        reply = tune_channel(part, dvr, number, name, client)
        if name in ("good", "halves", "changes"):
            if not check(f"channel {name}: tunes", reply.status == 200, f"{reply.status} in {reply.took:.1f}s"):
                return
        else:
            check(f"channel {name}: the tune answers in time", reply.status != 0, f"{reply.status} in {reply.took:.1f}s")
        if reply.status != 200 or not reply.container.get("Metadata"):
            return
        base = live_base(reply)
        time.sleep(6)
        listing = server.call(base + "/index.m3u8", timeout=REQUEST_LIMIT)
        names = playlist_lines(listing.body) if listing.status == 200 else []
        good = honest(listing)
        if names:
            segment = server.call(f"{base}/{names[-1].split('?')[0]}", timeout=REQUEST_LIMIT)
            kinds = probe_kinds(segment.body, part.work, name) if segment.status == 200 else set()
            good = good and honest(segment) and (segment.status != 200 or bool(kinds))
        check(f"channel {name}: what it serves is truthful", good, f"{listing.status}, {len(names)} segments")
        if name in ("good", "halves", "changes"):
            check(f"channel {name}: it plays", bool(names), len(names))
        leave(server, base, client)

    wanted = [(n, name) for n, name in enumerate(tuner.NAMES, 1) if name != "drops" and (not only or only in name)]
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        list(pool.map(one, wanted))
    check("every channel let go: the broadcaster is left alone", wait_for(lambda: tuner.open == 0, 45), tuner.open)
    check("every channel let go: no ffmpeg stays", wait_for(lambda: not server.children(), 45), len(server.children()))


def guides(part, tuner, dvr):
    server = part.server
    grid = f"/tv.plex.providers.epg.xmltv:{dvr}/grid"
    now = int(time.time())

    def listed():
        found = server.call(grid, {"beginsAt<": now + 86400, "endsAt>": now}, timeout=10)
        return [m.get("grandparentTitle", m.get("title")) for m in found.container.get("Metadata", [])]

    for name, body in broken_guides(now).items():
        tuner.guide = body
        reply = server.call(f"/livetv/dvrs/{dvr}/reloadGuide", method="POST")
        time.sleep(1)
        check(f"guide {name}: the reload ends", reply.status == 200 and server.idle(60), reply.status)
        check(f"guide {name}: the grid still answers", server.call(grid, timeout=10).status == 200)
    tuner.guide = xmltv([("good", "Back Again", now - 600, now + 3600)])
    server.call(f"/livetv/dvrs/{dvr}/reloadGuide", method="POST")
    check("a good guide after the broken ones is read", wait_for(lambda: "Back Again" in listed(), 30), listed()[:3])


def record_through_a_drop(part, tuner, dvr, number, section_root):
    server = part.server
    start = int(time.time()) + 8
    tuner.guide = xmltv([("drops", "Dropped Film", start, start + 40)], category="Movie")
    server.call(f"/livetv/dvrs/{dvr}/reloadGuide", method="POST")
    grid = f"/tv.plex.providers.epg.xmltv:{dvr}/grid"
    film = wait_for(lambda: next((m for m in server.call(grid, {"beginsAt<": start + 100, "endsAt>": start - 100, "type": 1}).container.get("Metadata", [])
                                  if m.get("title") == "Dropped Film"), None), 20)
    if not check("recording: the programme is in the guide", film is not None):
        return
    offers = server.call("/media/subscriptions/template", {"guid": film["guid"]}).container.get("SubscriptionTemplate", [{}])[0].get("MediaSubscription", [])
    offer = next((o for o in offers if o["type"] == 1), None)
    if not check("recording: the film can be recorded", offer is not None):
        return
    query = f"{offer['parameters']}&type=1&targetLibrarySectionID={offer['targetLibrarySectionID']}&targetSectionLocationID={offer['targetSectionLocationID']}"
    reply = server.call(f"/media/subscriptions?{query}", method="POST")
    check("recording: subscribed", reply.status == 200, reply.status)
    working = lambda: list(section_root.rglob("*.ts"))
    grown = lambda: sum(p.stat().st_size for p in working() if p.exists())
    check("recording: it starts", wait_for(lambda: grown() > 100_000, 30), grown())
    tuner.down = True
    time.sleep(8)
    held = grown()
    check("recording while the tuner is gone: the server carries on", server.call("/identity", timeout=2).status == 200)
    tuner.down = False
    check("recording: it goes on when the tuner returns", wait_for(lambda: grown() > held + 100_000, 20), f"{held} -> {grown()}")
    finished = wait_for(lambda: [p for p in section_root.rglob("*.ts") if ".grab" not in p.parts], 60, 1)
    if check("recording: the file reaches the library", bool(finished)):
        out = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0", str(finished[0])], capture_output=True, timeout=60)
        check("recording: the file is readable", b"video" in out.stdout, out.stderr[:200])


def part_tv(args):
    wanted = lambda name: not args.only or args.only in name
    with Part("tv", args) as part:
        server = part.server
        tuner = Channels(part.work)
        try:
            now = int(time.time())
            tuner.guide = xmltv([(name, f"Show on {name}", now - 600, now + 3600) for name in tuner.NAMES])
            recordings = part.work / "recordings"
            recordings.mkdir()
            server.add_library("Recordings", "movie", recordings)
            playlist = part.work / "list.m3u"
            address = lambda n: f"{tuner.base}/{n}.m3u8" if n.startswith("hls-") else f"{tuner.base}/{n}"
            playlist.write_text("#EXTM3U\n" + "".join(f'#EXTINF:-1 tvg-id="{name}" tvg-chno="{n}",{name}\n{address(name)}\n' for n, name in enumerate(tuner.NAMES, 1)))
            device = server.call("/media/grabbers/devices", {"uri": str(playlist)}, "POST").container["Device"][0]
            lineup = "lineup://tv.plex.providers.epg.xmltv/" + urllib.parse.quote(tuner.base + "/guide.xml", safe="") + "#Torture Guide"
            dvr = server.call("/livetv/dvrs", {"lineup": lineup, "device": device["uuid"], "language": "eng"}, "POST").container["Dvr"][0]["key"]
            check("tv: the guide is read", server.idle(60))
            if wanted("watch") or args.only in tuner.NAMES:
                watch_broken(part, tuner, dvr, args.only if args.only in tuner.NAMES else None)
            if wanted("record"):
                record_through_a_drop(part, tuner, dvr, tuner.NAMES.index("drops") + 1, recordings)
            if wanted("guide"):
                guides(part, tuner, dvr)
            server.call(f"/livetv/dvrs/{dvr}", method="DELETE")
        finally:
            tuner.finish()


PREFS_DAMAGE = {
    "empty": lambda data: b"",
    "cut": lambda data: data[:len(data) // 2],
    "random": lambda data: random.Random(media.SEED).randbytes(len(data)),
    "not UTF-8": lambda data: data.replace(b"torture", b"tort\xff\xfeure"),
    "another file": lambda data: b"<html></html>",
}
PREFS_ODD = {
    "control characters in a value": lambda data: data.replace(b"torture", b"tor\x01\x00ture"),
    "unknown entity": lambda data: data.replace(b"torture", b"&nothing;"),
    "the same setting twice": lambda data: data.replace(b"<Preferences", b'<Preferences FriendlyName="first"'),
    "a megabyte value": lambda data: data.replace(b"torture", b"t" * 1_000_000),
    "nonsense numbers": lambda data: data.replace(b"<Preferences", b'<Preferences TranscoderThrottleBuffer="abc" TranscodeCountLimit="-9" '
                                                  b'TranscoderQuality="999999999999999999999" ButlerStartHour="77"'),
}
DB_DAMAGE = {
    "cut in half": lambda data: data[:len(data) // 2],
    "cut inside the header": lambda data: data[:50],
    "random bytes": lambda data: random.Random(media.SEED).randbytes(len(data)),
    "random bytes after the header": lambda data: data[:100] + random.Random(media.SEED).randbytes(len(data) - 100),
    "a text file": lambda data: b"this is not a database\n" * 100,
    **{f"scattered damage {n}": lambda data, n=n: media.flips(media.SEED + n, 40, start=0.01)(bytearray(data)) for n in range(6)},
}


def started_or_said_why(server, name):
    """A server facing damaged data either serves or stops with a message. Returns True when it serves."""
    size = server.log.stat().st_size if server.log.exists() else 0
    up = server.start(expect=False)
    said = server.log.read_text(errors="replace")[size:]
    if not up:
        code = server.process.returncode
        check(f"{name}: a refusal is quick and says why", code not in (None, 0, -9) and ("Error" in said or "ERROR" in said), f"exit {code}: {said[-200:]!r}")
    check(f"{name}: no panic", "panicked" not in said, [line for line in said.splitlines() if "panicked" in line][:2])
    return up


def snapshot(server, section):
    return sorted(server.by_file(section))


def fresh_data(part, master, name):
    work = part.work / re.sub(r"\W+", "-", name)
    work.mkdir()
    shutil.copytree(master, work / "data")
    return Server(part.args.bin, work, PORTS["data"])


def damaged_data(part, master, section, wanted_items):
    for name, change in {**PREFS_DAMAGE, **PREFS_ODD}.items():
        server = fresh_data(part, master, f"prefs {name}")
        prefs = server.data / "Preferences.xml"
        broken = change(prefs.read_bytes())
        prefs.write_bytes(broken)
        up = started_or_said_why(server, f"prefs {name}")
        if name in PREFS_DAMAGE:
            check(f"prefs {name}: the damaged file is not replaced by a fresh one", prefs.read_bytes() == broken, prefs.read_bytes()[:80])
        elif check(f"prefs {name}: the server starts", up):
            check(f"prefs {name}: it serves the library", snapshot(server, section) == wanted_items)
            reply = server.call("/:/prefs", {"FriendlyName": "after"}, "PUT")
            check(f"prefs {name}: settings can still be changed", reply.status == 200 and server.call("/").container.get("friendlyName") == "after", reply.status)
        server.stop()

    for name, change in DB_DAMAGE.items():
        server = fresh_data(part, master, f"db {name}")
        database = server.data / "symplex.db"
        broken = bytes(change(database.read_bytes()))
        database.write_bytes(broken)
        if started_or_said_why(server, f"db {name}"):
            odd = []
            for path in ("/library/sections", f"/library/sections/{section}/all", "/hubs", "/hubs/search?query=a", "/library/recentlyAdded"):
                reply = server.call(path, timeout=15)
                if not honest(reply):
                    odd.append((path, reply.status))
            check(f"db {name}: every answer is truthful", not odd and server.alive(), odd)
            check(f"db {name}: no panic while serving", not server.panics(), server.panics()[:2])
        else:
            check(f"db {name}: the damaged file is left as it was", database.read_bytes() == broken)
        server.stop()

    server = fresh_data(part, master, "db read only")
    database = server.data / "symplex.db"
    for path in (database, server.data):
        path.chmod(0o500 if path.is_dir() else 0o400)
    try:
        if started_or_said_why(server, "db read-only"):
            check("db read-only: reading works", snapshot(server, section) == wanted_items)
            reply = server.call("/:/scrobble", {"key": "1", "identifier": "com.plexapp.plugins.library"})
            check("db read-only: a write answers an error or succeeds, never silence", reply.status != 0, reply.status)
            check("db read-only: still serving afterwards", server.call("/identity", timeout=2).status == 200)
            server.stop()
    finally:
        server.data.chmod(0o700)
        database.chmod(0o600)

    server = fresh_data(part, master, "wal missing")
    server.start()
    server.call("/:/prefs", {"FriendlyName": "before the crash"}, "PUT")
    server.add_library("Second", "movie", part.work / "films")
    server.idle(60)
    server.stop(signal.SIGKILL)
    check("wal: the journal exists after a hard stop", (server.data / "symplex.db-wal").exists())
    for extra in ("symplex.db-wal", "symplex.db-shm"):
        (server.data / extra).unlink(missing_ok=True)
    # Deleting the journal loses writes by definition, so a clear refusal is as right an answer as a start.
    if started_or_said_why(server, "wal missing"):
        check("wal missing: what reached the database is served", snapshot(server, section) == wanted_items)
    server.stop()


def hard_stops(part):
    library = part.work / "many"
    master = media.clip(part.work / "tiny.mp4", seconds=2)
    for n in range(300):
        folder = library / f"Many {n:03} (2001)"
        folder.mkdir(parents=True)
        os.link(master, folder / f"Many {n:03} (2001).mp4")
    server = part.server
    for moment, delay in (("early in a scan", 0.15), ("later in a scan", 1.0)):
        section = server.add_library(f"Many {delay}", "movie", library)
        time.sleep(delay)
        server.stop(signal.SIGKILL)
        server.start()
        server.call(f"/library/sections/{section}/refresh")
        server.idle(120)
        listed = server.by_file(section)
        check(f"killed {moment}: the next scan completes the library", len(listed) == 300 and len(server.items(section)) == 300, len(server.items(section)))
        streams = [media_of(server, item)[1] for item in list(listed.values())[::25]]
        check(f"killed {moment}: every film is analysed", all(parts and parts[0].get("Stream") for parts in streams))
        server.call(f"/library/sections/{section}", method="DELETE")
    films, section = films_library(part, ["kept"], seconds=120)
    session = Hls(server, films["kept"][1], "killed-server")
    session.segment(0)
    server.stop(signal.SIGKILL)
    ours = str(part.work)
    running = lambda: [line for line in subprocess.run(["ps", "-axo", "pid,command"], capture_output=True, text=True).stdout.splitlines()
                       if "ffmpeg" in line and ours in line]
    check("server killed while converting: ffmpeg does not run on", wait_for(lambda: not running(), 20), running()[:2])
    server.start()
    check("restart: the leftover conversion folders are gone", not server.session_folders(), server.session_folders())
    good, detail = plays_now(part, films["kept"][1], "after-kill")
    check("restart: it converts again", good, detail)


def part_data(args):
    wanted = lambda name: not args.only or args.only in name
    with Part("data", args) as part:
        server = part.server
        films, section = films_library(part, ["one", "two", "three"], seconds=4)
        items = snapshot(server, section)
        if wanted("damaged"):
            server.stop()
            master = part.work / "master-data"
            shutil.copytree(server.data, master)
            part.watchdog.finish()
            damaged_data(part, master, section, items)
            server.start()
            part.watchdog = Watchdog(server)
        if wanted("stops"):
            server.call(f"/library/sections/{section}", method="DELETE")
            shutil.rmtree(part.work / "films")
            part.watchdog.finish()
            hard_stops(part)
            part.watchdog = Watchdog(server)


PARTS = {"files": part_files, "library": part_library, "moments": part_moments, "clients": part_clients, "tv": part_tv, "data": part_data}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--bin", required=True, type=pathlib.Path)
    parser.add_argument("--work", type=pathlib.Path, default=pathlib.Path(tempfile.gettempdir()) / "symplex-torture")
    parser.add_argument("--part", action="append", choices=list(PARTS))
    parser.add_argument("--only", help="only cases whose name has this in it")
    parser.add_argument("--keep", action="store_true", help="keep the work folder")
    args = parser.parse_args()
    args.bin, args.work = args.bin.resolve(), args.work.resolve()
    args.work.mkdir(parents=True, exist_ok=True)
    for name in args.part or list(PARTS):
        started = time.time()
        PARTS[name](args)
        print(f"--    {name} took {time.time() - started:.0f}s", flush=True)
        if not args.keep and not any(f.startswith(name) for f in failures):
            remove(args.work / name)
    print(f"\n{len(failures)} failed" if failures else "\nall passed")
    raise SystemExit(1 if failures else 0)


if __name__ == "__main__":
    main()
